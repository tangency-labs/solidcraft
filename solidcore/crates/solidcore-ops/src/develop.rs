//! Developable faces laid flat: a face's surface mapped onto the plane by a map that keeps lengths,
//! its loops' edges carried into the flat, and the typed refusal a development gives. The flat
//! region folds back onto the surface (a one-face sheet, and the sheets of several pieces sewn). The
//! plane or the cylinder tangent to a piece along a ruling is laid edge to edge with it. A curve a
//! caller maps itself is followed by cubic pieces each proved within a tolerance ([`smooth_pieces`]).
//! The kernel computes every number ([`solidcore::develop`]); ops reads the record, converts it,
//! and calls the kernel. No type here names a use of the development.
//!
//! Upstream: none. SMLib has no development of a face.
//!
//! Deviations: no upstream counterpart. No call recurses.

use solidcore::develop::chart::Chart;
use solidcore::develop::face as kf;
use solidcore::develop::flat as kflat;
use solidcore::develop::fold as kfold;
use solidcore::develop::hermite as kh;
use solidcore::develop::onto as konto;
use solidcore::develop::rigid::{Rigid2, Uncertainty};
use solidcore::develop::tangent as ktan;
pub use solidcore::develop::tangent::AxisSide;
use solidcore::develop::trace as ktrace;
pub use solidcore::develop::DevelopFailure;
use solidcore::eval::form;
use solidcore::math::Vec2;
use solidcore_record::brep::{
    Brep, Curve2, Edge, EdgeUseRef, Face, Loop, OrientedEdge, OrientedFace, Region, Shell, Surface,
    Vertex, VERSION,
};
use solidcore_record::{Region2, Seg2};

use crate::label::edge_curve_interval;
use crate::pcurve::{self, EdgeUse};
use crate::session::{run, Answer};
use crate::stitch::Sewn;
use crate::{Body, Error, Result};

/// Why a development refuses: the kernel's reason, and the record face it read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DevelopRefusal {
    /// The record face, where a record call read one.
    pub face: Option<usize>,
    /// The kernel's reason.
    pub why: DevelopFailure,
}

impl std::fmt::Display for DevelopRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.face {
            Some(face) => write!(f, "face {face}: {}", self.why),
            None => write!(f, "{}", self.why),
        }
    }
}

/// A rigid motion of the flat: a turn about the origin, then a shift. It never reflects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement(Rigid2);

impl Placement {
    /// The motion that leaves the flat where it is.
    pub const IDENTITY: Placement = Placement(Rigid2::IDENTITY);

    /// A turn of `angle` radians about the origin.
    #[must_use]
    pub fn turn(angle: f64) -> Placement {
        Placement(Rigid2::turn(angle))
    }

    /// A shift by `by`.
    #[must_use]
    pub fn shifted(by: [f64; 2]) -> Placement {
        let [x, y] = by;
        Placement(Rigid2::shifted(Vec2::new(x, y)))
    }

    /// This motion, then `next`.
    #[must_use]
    pub fn then(&self, next: &Placement) -> Placement {
        Placement(self.0.then(&next.0))
    }

    /// The motion that undoes this one.
    #[must_use]
    pub fn inverse(&self) -> Placement {
        Placement(self.0.inverse())
    }

    /// The turn's angle in radians.
    #[must_use]
    pub fn angle(&self) -> f64 {
        self.0.angle()
    }

    /// The cosine of the turn.
    #[must_use]
    pub fn cos(&self) -> f64 {
        self.0.cos()
    }

    /// The sine of the turn.
    #[must_use]
    pub fn sin(&self) -> f64 {
        self.0.sin()
    }

    /// The shift, after the turn.
    #[must_use]
    pub fn shift(&self) -> [f64; 2] {
        let s = self.0.shift();
        [s.x, s.y]
    }

    /// The image of the flat point `p`.
    #[must_use]
    pub fn point(&self, p: [f64; 2]) -> [f64; 2] {
        let [x, y] = p;
        let q = self.0.point(Vec2::new(x, y));
        [q.x, q.y]
    }

    /// The kernel's motion this placement is.
    pub(crate) fn kernel(&self) -> &Rigid2 {
        &self.0
    }
}

/// A development: the surface, the depth along its natural normal at which it is laid flat (the
/// neutral surface), where its chart lies in the flat, and whether the flat is the chart's mirror image.
#[derive(Clone, Debug, PartialEq)]
pub struct Development {
    /// The surface laid flat.
    pub surface: Surface,
    /// The depth along the natural normal of the neutral surface.
    pub depth: f64,
    /// Where the chart lies in the flat.
    pub placement: Placement,
    /// Whether the flat is the chart's mirror image.
    pub mirrored: bool,
}

/// One span of a certified flat edge: the cubic over `t`, within `bound` of the developed edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatSpan {
    /// The parameter range `[start, end]` of the span.
    pub t: [f64; 2],
    /// The span as a cubic Bézier in the flat.
    pub seg: Seg2,
    /// The largest distance of the span from the developed curve over `t`.
    pub bound: f64,
}

/// A developed edge: exact (a line or arc, or a pcurve's image by a linear chart, each end within its
/// `ends` bound of rounding), or certified spans each within its bound, `bound` the largest.
#[derive(Clone, Debug, PartialEq)]
pub enum FlatEdge {
    /// A line or an arc, exact to the bound of each end's rounding.
    Seg {
        /// The segment in the flat.
        seg: Seg2,
        /// The rounding bound of each end, `[start, end]`.
        ends: [f64; 2],
    },
    /// A pcurve's image by a linear chart, exact to the bound of each end's rounding.
    Curve {
        /// The image curve in the flat.
        curve: Curve2,
        /// The rounding bound of each end, `[start, end]`.
        ends: [f64; 2],
    },
    /// A certified edge as spans, each within its own bound.
    Spans {
        /// The spans in order along the edge.
        spans: Vec<FlatSpan>,
        /// The largest span bound.
        bound: f64,
    },
}

/// A face laid flat: its development, its loops' edges in the face's order and direction (seen from
/// the surface's natural normal: outer counter-clockwise), and the largest bound of any edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Flat {
    /// The development the flat is of.
    pub development: Development,
    /// The loops' edges, in the face's order.
    pub loops: Vec<Vec<FlatEdge>>,
    /// The largest bound of any edge.
    pub bound: f64,
}

impl Answer for Flat {}

/// Tags a development refusal with the record face it read; any other error passes unchanged.
fn at_face(e: Error, face: usize) -> Error {
    match e {
        Error::Develop(r) => Error::Develop(DevelopRefusal {
            face: Some(face),
            ..r
        }),
        other => other,
    }
}

/// A kernel edge as a record edge of the flat.
fn flat_edge(e: &kf::FlatEdge) -> FlatEdge {
    match e {
        kf::FlatEdge::Seg { seg, ends } => FlatEdge::Seg {
            seg: solidcore_convert::record_seg2(seg),
            ends: *ends,
        },
        kf::FlatEdge::Curve { curve, ends, .. } => FlatEdge::Curve {
            curve: solidcore_convert::record_curve2(curve.clone()),
            ends: *ends,
        },
        kf::FlatEdge::Spans { spans, bound } => FlatEdge::Spans {
            spans: spans
                .iter()
                .map(|s| FlatSpan {
                    t: s.t,
                    seg: solidcore_convert::record_seg2(&s.seg()),
                    bound: s.bound,
                })
                .collect(),
            bound: *bound,
        },
    }
}

/// A kernel's flat face as the record's flat, with its development.
pub(crate) fn flat(face: &kf::FlatFace, development: Development) -> Flat {
    Flat {
        development,
        loops: face
            .loops
            .iter()
            .map(|l| l.iter().map(flat_edge).collect())
            .collect(),
        bound: face.bound(),
    }
}

/// Face `face` of `record` laid flat at `depth` along the natural normal of its surface
/// (`∂S/∂u × ∂S/∂v` of [`Face::surface`](solidcore_record::brep::Face::surface)), in its chart's
/// own frame ([`Placement::IDENTITY`]); `target` bounds a certified edge. A plane, cylinder or
/// cone lies flat by its chart; a B-spline surface certified flat over the face's domain by a walk
/// of its loops, the first loop's first edge from the origin along `+x`.
///
/// # Errors
/// [`Error::Argument`] for a number not finite, a target not above 0 or an index past the record;
/// [`Error::Develop`] with the face for the kernel's refusal (`NotDevelopable` for a sphere or torus,
/// `NotExactClass` for a surface neither of the exact class nor a B-spline, `CurvatureNotZero` or
/// `Crease` for a B-spline face not certified flat over its domain, `NoExactImage` for an edge with
/// no pcurve on the surface, `LoopOpen` for a band round a cylinder or cone); [`Error::Record`] for
/// a record the conversion refuses; [`Error::Unsupported`] for a vertex loop.
pub fn flatten(record: &Brep, face: usize, depth: f64, target: f64) -> Result<Flat> {
    let made = flat_face(record, face, depth, target)?;
    let f = record.faces.get(face).ok_or(Error::Argument)?;
    Ok(flat(
        &made,
        Development {
            surface: f.surface.clone(),
            depth,
            placement: Placement::IDENTITY,
            mirrored: false,
        },
    ))
}

/// The plane a face is laid flat onto, and how it lies there ([`flatten_onto`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Onto {
    /// The plane's point at (0, 0) of the flat.
    pub origin: [f64; 3],
    /// The unit axis of the flat's x.
    pub x: [f64; 3],
    /// The unit axis of the flat's y, square to `x`.
    pub y: [f64; 3],
    /// The point of the face that is followed: its image is the plane's point nearest it.
    pub at: [f64; 3],
    /// The direction at that point whose image takes the flat's +x; `None` keeps the plane's own
    /// x axis where it is (its y axis, where x stands within 30° of the surface's normal).
    pub along: Option<[f64; 3]>,
    /// Lay the face seen from inside the body instead of from outside.
    pub inside: bool,
}

/// Face `face` of `record` laid flat ([`flatten`], at its own depth) in the plane `onto`, seen from
/// the side its sheet faces (a solid's outside), or from the other where [`Onto::inside`].
///
/// # Errors
/// As [`flatten`]; [`Error::Unsupported`] for a face whose form's turn is not certified;
/// [`Error::Develop`] for a direction square to the face (`NoUnitDirection`), a cone's apex
/// (`AtApex`), or a point the certified surface is not proved flat on the way to.
pub fn flatten_onto(record: &Brep, face: usize, onto: &Onto, target: f64) -> Result<Flat> {
    let (laid, development) = laid_onto(record, face, onto, target)?;
    Ok(flat(&laid, development))
}

/// [`flatten_onto`] as the kernel's flat face, with its development.
fn laid_onto(
    record: &Brep,
    face: usize,
    onto: &Onto,
    target: f64,
) -> Result<(kf::FlatFace, Development)> {
    let numbers = [onto.origin, onto.x, onto.y, onto.at];
    if !numbers
        .iter()
        .chain(onto.along.iter())
        .flatten()
        .all(|n| n.is_finite())
    {
        return Err(Error::Argument);
    }
    let mirrored = side(record, face)? == onto.inside;
    let read = read_face(record, face, 0.0, target, true)?;
    let made = read.developed(face)?;
    let vec = |v: [f64; 3]| solidcore::math::Vec3::from_array(v);
    let board = konto::Board {
        origin: vec(onto.origin),
        x: vec(onto.x),
        y: vec(onto.y),
    };
    let placement = run("develop::flatten_onto", |k| {
        let chart;
        let by = if let Some(flat) = &read.certified {
            konto::By::Walk(flat, read.depth, target)
        } else {
            chart = Chart::of(&read.surface, read.depth)?;
            konto::By::Chart(&chart)
        };
        let (stand, (to, heading)) = konto::stand(
            k,
            &read.surface,
            by,
            &read.loops,
            vec(onto.at),
            |p, normal| {
                let (along, heading) = board.heading(normal, onto.along.map(vec))?;
                Ok((along, (board.foot(p), heading)))
            },
        )?;
        Ok(Some(stand.laid_at(mirrored, to, heading)))
    })
    .map_err(|e| at_face(e, face))?
    .ok_or(Error::Exception)?;
    let made = if mirrored { made.mirrored() } else { made };
    let laid = run("develop::flatten_onto", |_| {
        made.moved(&placement).map(Some)
    })
    .map_err(|e| at_face(e, face))?
    .ok_or(Error::Exception)?;
    let f = record.faces.get(face).ok_or(Error::Argument)?;
    Ok((
        laid,
        Development {
            surface: f.surface.clone(),
            depth: read.depth,
            placement: Placement(placement),
            mirrored,
        },
    ))
}

/// An edge of a face laid flat, as one curve.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawnEdge {
    /// A line or an arc.
    Seg(Seg2),
    /// A spline.
    Curve(Curve2),
}

/// A face laid flat as it is drawn ([`flatten_drawn`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Drawn {
    /// A plane face: the plane (a point, its x and its y axis) in which it already lies as its flat, so
    /// its edges are read there as they are.
    Plane([[f64; 3]; 3]),
    /// The loops' edges of any other face, in the face's order.
    Loops(Vec<Vec<DrawnEdge>>),
}

impl Answer for Drawn {}

/// [`flatten_onto`], each edge as one curve: a certified edge the line it is within its bound, or
/// one spline of its spans; and a plane face as the plane it is read in.
///
/// # Errors
/// As [`flatten_onto`].
pub fn flatten_drawn(record: &Brep, face: usize, onto: &Onto, target: f64) -> Result<Drawn> {
    let (laid, of) = laid_onto(record, face, onto, target)?;
    if matches!(
        of.surface,
        Surface::Plane { .. } | Surface::PlaneThrough { .. }
    ) {
        let surface = chart_of(&of)?;
        return run("develop::flatten_drawn", |_| {
            let chart = Chart::of(&surface, of.depth)?;
            let b = konto::plane_of(&chart, of.placement.kernel(), of.mirrored)?;
            Ok(Some(Drawn::Plane(
                [b.origin, b.x, b.y].map(solidcore::math::Vec3::to_array),
            )))
        })
        .map_err(|e| at_face(e, face))?
        .ok_or(Error::Exception);
    }
    laid.loops
        .iter()
        .map(|l| l.iter().map(drawn_edge).collect::<Result<Vec<_>>>())
        .collect::<Result<Vec<_>>>()
        .map(Drawn::Loops)
}

/// A kernel's flat edge as one curve.
fn drawn_edge(e: &kf::FlatEdge) -> Result<DrawnEdge> {
    Ok(match e {
        kf::FlatEdge::Seg { seg, .. } => DrawnEdge::Seg(solidcore_convert::record_seg2(seg)),
        kf::FlatEdge::Curve { curve, .. } => {
            DrawnEdge::Curve(solidcore_convert::record_curve2(curve.clone()))
        }
        kf::FlatEdge::Spans { spans, bound } => {
            match konto::joined(spans, *bound).ok_or(Error::Exception)? {
                konto::Joined::Line(seg) => DrawnEdge::Seg(solidcore_convert::record_seg2(&seg)),
                konto::Joined::Spline(c) => DrawnEdge::Curve(solidcore_convert::record_curve2(c)),
            }
        }
    })
}

/// Face `face` of `record` developed at `depth` in its chart's frame.
fn flat_face(record: &Brep, face: usize, depth: f64, target: f64) -> Result<kf::FlatFace> {
    read_face(record, face, depth, target, false)?.developed(face)
}

/// A face read for development: its surface, the certificate that a B-spline one lies flat, and its
/// loops' pcurves, each in its loop's direction.
struct ReadFace {
    surface: solidcore::eval::Surface,
    certified: Option<kflat::Flat>,
    loops: Vec<Vec<solidcore::eval::Curve2>>,
    depth: f64,
    target: f64,
    /// How far apart two edges' ends may lie where they meet.
    reach: f64,
}

impl ReadFace {
    /// The face developed, in its chart's (or its walk's) own frame.
    fn developed(&self, face: usize) -> Result<kf::FlatFace> {
        run("develop::flatten", |k| {
            if let Some(flat) = &self.certified {
                kf::develop_certified_face(k, flat, self.depth, &self.loops, self.target).map(Some)
            } else {
                let chart = Chart::of(&self.surface, self.depth)?;
                kf::develop_face_within(k, &chart, &self.loops, self.target, self.reach).map(Some)
            }
        })
        .map_err(|e| at_face(e, face))?
        .ok_or(Error::Exception)
    }
}

/// Face `face` of `record` read for its development at `depth` within `target`. With `traced`, an
/// edge with no closed form on the face is taken as made for it ([`made_pcurves`]), and a cylinder's
/// or a cone's holes on the turn of its outline; without, such an edge is refused.
fn read_face(
    record: &Brep,
    face: usize,
    depth: f64,
    target: f64,
    traced: bool,
) -> Result<ReadFace> {
    if !(depth.is_finite() && target.is_finite() && target > 0.0) {
        return Err(Error::Argument);
    }
    let f = record.faces.get(face).ok_or(Error::Argument)?;
    let surface =
        solidcore_convert::surface(&f.surface).map_err(|e| Error::Record(e.to_string()))?;
    // The class is the surface's type: a B-spline is the certified class's, any other the chart's.
    let certified = match surface {
        solidcore::eval::Surface::Spline { .. }
        | solidcore::eval::Surface::RationalSpline { .. } => Some(
            run("develop::flatten", |k| {
                kflat::certify_flat(k, &surface, f.domain).map(Some)
            })
            .map_err(|e| at_face(e, face))?
            .ok_or(Error::Exception)?,
        ),
        _ => {
            run("develop::flatten", |_| {
                Chart::of(&surface, depth).map(|_| ())
            })
            .map_err(|e| at_face(e, face))?;
            None
        }
    };

    let plane = matches!(
        f.surface,
        Surface::Plane { .. } | Surface::PlaneThrough { .. }
    );
    // Outlives the uses that read them.
    let made: Vec<Vec<(Option<Curve2>, [f64; 2])>>;
    let mut uses = Vec::new();
    for l in &f.loops {
        let edges = match l {
            Loop::Edges { edges } => edges,
            Loop::Vertex { .. } => {
                return Err(Error::Unsupported("a vertex loop on a developed face"))
            }
        };
        let mut row = Vec::new();
        for u in edges {
            let e = record
                .edges
                .get(usize::try_from(u.edge).map_err(|_| Error::Argument)?)
                .ok_or(Error::Argument)?;
            let (curve, interval) = if plane {
                (e.parameters(), e.interval)
            } else {
                (
                    &e.curve,
                    edge_curve_interval(e)
                        .ok_or(Error::Unsupported("an edge's interval on its curve"))?,
                )
            };
            row.push(EdgeUse {
                edge: u.edge,
                curve,
                interval,
                forward: u.forward,
                tolerance: e.tolerance,
                given: None,
            });
        }
        uses.push(row);
    }

    let failed = |e| match e {
        pcurve::Error::Failed(_) => Error::Develop(DevelopRefusal {
            face: Some(face),
            why: DevelopFailure::NoExactImage,
        }),
        pcurve::Error::Invalid(w) | pcurve::Error::TooLarge(w) => Error::Record(w),
        pcurve::Error::Cancelled => Error::Cancelled,
    };
    let pcs = match pcurve::pcurves_within(&f.surface, &uses, record.tolerance, None) {
        Err(pcurve::Error::Failed(_)) if traced => {
            made = made_pcurves(record, f, &uses, target).map_err(failed)?;
            for (row, made) in uses.iter_mut().zip(&made) {
                for (u, (c, interval)) in row.iter_mut().zip(made) {
                    u.given = c.as_ref();
                    u.interval = *interval;
                }
            }
            pcurve::pcurves_within(&f.surface, &uses, record.tolerance, None)
        }
        found => found,
    }
    .map_err(failed)?;
    let mut loops: Vec<Vec<solidcore::eval::Curve2>> = pcs
        .iter()
        .zip(uses.iter())
        .map(|(row, uses)| {
            row.iter()
                .zip(uses.iter())
                .map(|(c, u)| kf::along(&solidcore_convert::curve2(c), u.forward))
                .collect()
        })
        .collect();
    // Each loop comes on a turn of its own round a cylinder or a cone.
    if traced && matches!(f.surface, Surface::Cylinder { .. } | Surface::Cone { .. }) {
        loops = ktrace::on_one_turn(&loops, std::f64::consts::TAU).ok_or(Error::Unsupported(
            "a hole in a face that runs round more than once",
        ))?;
    }

    // Each edge ends within its tolerance of the corner.
    let reach = if traced {
        uses.iter()
            .flatten()
            .fold(target, |most, u| most.max(u.tolerance))
    } else {
        0.0
    };

    Ok(ReadFace {
        surface,
        certified,
        loops,
        depth,
        target,
        reach,
    })
}

/// A coedge's pcurve where one is had, and the parameters it is read between.
type MadePcurve = (Option<Curve2>, [f64; 2]);

/// The pcurves of face `f`'s `uses` where some have no closed form, each with the interval it is on:
/// the exact ones as they are; on a cylinder or a cone the others traced within `target`
/// ([`ktrace::trace`]); on a spline face the record's own, which are on the same surface.
fn made_pcurves(
    record: &Brep,
    f: &Face,
    uses: &[Vec<EdgeUse<'_>>],
    target: f64,
) -> std::result::Result<Vec<Vec<MadePcurve>>, pcurve::Error> {
    let mut made: Vec<Vec<(Option<Curve2>, [f64; 2])>> =
        pcurve::exact_pcurves(&f.surface, uses, record.tolerance, None)?
            .into_iter()
            .zip(uses)
            .map(|(row, uses)| {
                row.into_iter()
                    .zip(uses)
                    .map(|(c, u)| (c, u.interval))
                    .collect()
            })
            .collect();
    let surface = solidcore_convert::surface(&f.surface)
        .map_err(|e| pcurve::Error::Invalid(e.to_string()))?;
    let own = f.nurbs.is_none()
        && matches!(
            f.surface,
            Surface::Spline { .. } | Surface::RationalSpline { .. }
        );
    for ((row, uses), l) in made.iter_mut().zip(uses).zip(&f.loops) {
        let Loop::Edges { edges } = l else { continue };
        for (((c, interval), u), edge) in row.iter_mut().zip(uses).zip(edges) {
            if c.is_some() {
                continue;
            }
            if own {
                *c = Some((*edge.pcurve).clone());
                if let Some(e) = usize::try_from(u.edge)
                    .ok()
                    .and_then(|i| record.edges.get(i))
                {
                    *interval = e.interval;
                }
            } else {
                let curve = solidcore_convert::curve(u.curve)
                    .map_err(|e| pcurve::Error::Invalid(e.to_string()))?;
                *c = ktrace::trace(&surface, &curve, u.interval, target)
                    .map(solidcore_convert::record_curve2);
            }
        }
    }
    Ok(made)
}

/// Whether the sheet uses `face` on its label's natural-normal side: the first shell entry naming
/// it, its `forward` against the form's turn.
fn side(record: &Brep, face: usize) -> Result<bool> {
    let forward = record
        .shells
        .iter()
        .find_map(|s| match s {
            Shell::Faces { faces, .. } => faces
                .iter()
                .find(|o| usize::try_from(o.face).is_ok_and(|f| f == face))
                .map(|o| o.forward),
            _ => None,
        })
        .ok_or(Error::Argument)?;
    let turns = record
        .faces
        .get(face)
        .and_then(crate::label::form_turns)
        .ok_or(Error::Unsupported(
            "a face whose form's turn is not certified",
        ))?;
    Ok(forward != turns)
}

/// `depth` on the natural-normal side, its negative on the other.
#[allow(
    clippy::float_arithmetic,
    reason = "a sign choice, no geometric quantity"
)]
fn signed(depth: f64, on: bool) -> f64 {
    if on {
        depth
    } else {
        -depth
    }
}

/// The edge `e` of record face `face` carried by `m`; the kernel's refusal names the face.
fn moved_on(e: &kf::FlatEdge, m: &Rigid2, face: usize) -> Result<kf::FlatEdge> {
    run("develop::flatten_faces", |_| e.moved(m).map(Some))
        .map_err(|err| at_face(err, face))?
        .ok_or(Error::Exception)
}

/// The slack `Rigid2::onto` allows: the sum of the four end bounds of the two images.
#[allow(
    clippy::float_arithmetic,
    reason = "adds proved rounding bounds the kernel returned"
)]
fn total(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] + a[1] + b[0] + b[1]
}

/// The faces `faces` of `record` laid flat in one plane: `faces[0]` in its chart's frame, every
/// other face against a placed face along an edge they share. `depth` is along the sheet side's
/// normal; a face the sheet uses against its label's normal is developed at `-depth`, mirrored. One
/// flat per entry, in order, its development carrying the face's own depth, placement and mirror.
///
/// # Errors
/// [`Error::Argument`] for no face, an index past the record or given twice, or numbers as
/// [`flatten`]; [`Error::Unsupported`] for a face no placed face shares an edge with, or one whose
/// form's turn is not certified; otherwise as [`flatten`], and [`Error::Develop`] where two images
/// of an edge two of the faces share differ: in length (`EdgesDiffer`), or, every pair of images
/// compared once all are placed, each face within the uncertainty its placement carries, in where
/// they lie (`ImagesApart`; a box's corner), or as a pair no comparison proves (`NoExactImage`:
/// curves on different knots, spans on different nodes, an arc against a curve or spans).
pub fn flatten_faces(record: &Brep, faces: &[usize], depth: f64, target: f64) -> Result<Vec<Flat>> {
    if faces.is_empty() {
        return Err(Error::Argument);
    }
    for (i, f) in faces.iter().enumerate() {
        if faces.iter().take(i).any(|g| g == f) {
            return Err(Error::Argument);
        }
    }
    let mut sides = Vec::with_capacity(faces.len());
    let mut flats = Vec::with_capacity(faces.len());
    for &f in faces {
        let on = side(record, f)?;
        let made = flat_face(record, f, signed(depth, on), target)?;
        flats.push(if on { made } else { made.mirrored() });
        sides.push(on);
    }
    // Each face's motion and how far that motion may lay it from where it truly lies.
    let mut placed: Vec<Option<(Rigid2, Uncertainty)>> = vec![None; faces.len()];
    if let Some(first) = placed.first_mut() {
        *first = Some((Rigid2::IDENTITY, Uncertainty::NONE));
    }
    let mut queue = std::collections::VecDeque::from([0usize]);
    while let Some(a) = queue.pop_front() {
        let face_a = *faces.get(a).ok_or(Error::Argument)?;
        let (m_a, u_a) = placed.get(a).copied().flatten().ok_or(Error::Exception)?;
        let flat_a = flats.get(a).ok_or(Error::Argument)?;
        let loops = &record.faces.get(face_a).ok_or(Error::Argument)?.loops;
        for (li, l) in loops.iter().enumerate() {
            let Loop::Edges { edges } = l else {
                return Err(Error::Unsupported("a vertex loop on a developed face"));
            };
            for (p, u) in edges.iter().enumerate() {
                let edge = record
                    .edges
                    .get(usize::try_from(u.edge).map_err(|_| Error::Argument)?)
                    .ok_or(Error::Argument)?;
                for r in &edge.uses {
                    let face_b = usize::try_from(r.face).map_err(|_| Error::Argument)?;
                    let Some(b) = faces.iter().position(|&g| g == face_b) else {
                        continue;
                    };
                    if face_b == face_a || placed.get(b).is_some_and(Option::is_some) {
                        continue;
                    }
                    let a_img = moved_on(
                        flat_a
                            .loops
                            .get(li)
                            .and_then(|row| row.get(p))
                            .ok_or(Error::Argument)?,
                        &m_a,
                        face_a,
                    )?;
                    let b_img = flats
                        .get(b)
                        .and_then(|f| f.loops.get(usize::try_from(r.r#loop).ok()?))
                        .and_then(|row| row.get(usize::try_from(r.position).ok()?))
                        .ok_or(Error::Argument)?;
                    let laid = run("develop::flatten_faces", |_| {
                        let ([a0, a1], [ea0, ea1]) = a_img.ends()?;
                        let ([b0, b1], eb) = b_img.ends()?;
                        let slack = total([ea0, ea1], eb);
                        let opposite = sides.get(a) == sides.get(b);
                        let (to, to_bounds) = if opposite {
                            ([a1, a0], [ea1, ea0])
                        } else {
                            ([a0, a1], [ea0, ea1])
                        };
                        let m = Rigid2::onto([b0, b1], to, slack)?;
                        Ok(Some((m, u_a.laid([b0, b1], eb, to, to_bounds)?)))
                    })
                    .map_err(|e| at_face(e, face_b))?
                    .ok_or(Error::Exception)?;
                    if let Some(slot) = placed.get_mut(b) {
                        *slot = Some(laid);
                    }
                    queue.push_back(b);
                }
            }
        }
    }
    let motions: Vec<(Rigid2, Uncertainty)> = placed
        .iter()
        .map(|m| {
            m.ok_or(Error::Unsupported(
                "a face no placed face shares an edge with",
            ))
        })
        .collect::<Result<_>>()?;
    for (a, &face_a) in faces.iter().enumerate() {
        let loops = &record.faces.get(face_a).ok_or(Error::Argument)?.loops;
        for (li, l) in loops.iter().enumerate() {
            let Loop::Edges { edges } = l else {
                return Err(Error::Unsupported("a vertex loop on a developed face"));
            };
            for (p, u) in edges.iter().enumerate() {
                let edge = record
                    .edges
                    .get(usize::try_from(u.edge).map_err(|_| Error::Argument)?)
                    .ok_or(Error::Argument)?;
                for r in &edge.uses {
                    let face_b = usize::try_from(r.face).map_err(|_| Error::Argument)?;
                    let Some(b) = faces.iter().position(|&g| g == face_b) else {
                        continue;
                    };
                    if b <= a {
                        continue;
                    }
                    let image = |i: usize, li: usize, p: usize| {
                        let (m, u) = motions.get(i).ok_or(Error::Exception)?;
                        let e = flats
                            .get(i)
                            .and_then(|f| f.loops.get(li))
                            .and_then(|row| row.get(p))
                            .ok_or(Error::Argument)?;
                        let face = *faces.get(i).ok_or(Error::Argument)?;
                        Ok::<_, Error>((moved_on(e, m, face)?, *u))
                    };
                    let (a_img, u_a) = image(a, li, p)?;
                    let (b_img, u_b) = image(
                        b,
                        usize::try_from(r.r#loop).map_err(|_| Error::Argument)?,
                        usize::try_from(r.position).map_err(|_| Error::Argument)?,
                    )?;
                    let reversed = sides.get(a) == sides.get(b);
                    run("develop::flatten_faces", |_| {
                        kf::same_image(&a_img, &u_a, &b_img, &u_b, reversed).map(Some)
                    })
                    .map_err(|e| at_face(e, face_b))?
                    .ok_or(Error::Exception)?;
                }
            }
        }
    }
    let mut out = Vec::with_capacity(faces.len());
    for (i, &f) in faces.iter().enumerate() {
        let (m, _) = *motions.get(i).ok_or(Error::Exception)?;
        let on = *sides.get(i).ok_or(Error::Argument)?;
        let made = run("develop::flatten_faces", |_| {
            flats.get(i).map(|fl| fl.moved(&m)).transpose()
        })
        .map_err(|e| at_face(e, f))?
        .ok_or(Error::Argument)?;
        let record_face = record.faces.get(f).ok_or(Error::Argument)?;
        out.push(flat(
            &made,
            Development {
                surface: record_face.surface.clone(),
                depth: signed(depth, on),
                placement: Placement(m),
                mirrored: !on,
            },
        ));
    }
    Ok(out)
}

/// A flat line's two ends as the kernel's points, refused unless finite.
fn flat_line(line: [[f64; 2]; 2]) -> Result<[Vec2; 2]> {
    if !line.iter().flatten().all(|c| c.is_finite()) {
        return Err(Error::Argument);
    }
    Ok(line.map(|[x, y]| Vec2::new(x, y)))
}

/// A kernel surface laid in the flat as the record's development.
fn laid(l: ktan::Laid) -> Result<Development> {
    Ok(Development {
        surface: solidcore_convert::record_surface(l.surface).map_err(invalid)?,
        depth: l.depth,
        placement: Placement(l.placement),
        mirrored: l.mirrored,
    })
}

/// The plane tangent to `development`'s surface along the ruling the flat line `line` (its two
/// ends) folds to, laid edge to edge with it: the flat runs on across the line without a turn.
/// `slack` is the most `line[1]` may lie off the ruling through `line[0]` (0 for exact ends).
///
/// # Errors
/// [`Error::Argument`] for a number not finite or a slack below 0; [`Error::Develop`] with the
/// kernel's refusal (`NotRuling` for a line that is no ruling of a cylinder or a cone,
/// `EdgeNoLength` for a line of no length, `AtApex`, the chart's refusals); [`Error::Record`] for a
/// surface the conversion refuses.
pub fn tangent_plane(
    development: &Development,
    line: [[f64; 2]; 2],
    slack: f64,
) -> Result<Development> {
    let ends = flat_line(line)?;
    if !(slack.is_finite() && slack >= 0.0) {
        return Err(Error::Argument);
    }
    let made = chart_at(
        "develop::tangent_plane",
        &development.surface,
        development.depth,
        |_, chart| {
            ktan::tangent_plane(
                chart,
                development.placement.kernel(),
                development.mirrored,
                ends,
                slack,
            )
        },
    )?;
    laid(made)
}

/// The cylinder of `radius` touching `development`'s surface along the ruling the flat line `line`
/// folds to, its axis on `side` of the flat (`Plus` the side the sheet's positive depth runs to),
/// laid edge to edge with it. Its depth is the piece's neutral surface's along the cylinder's
/// outward normal, and it is mirrored where its axis lies on the `Plus` side. `slack` as
/// [`tangent_plane`].
///
/// # Errors
/// As [`tangent_plane`]; [`Error::Develop`] with `Radius` for a radius not above 0 and
/// `NeutralRadius` where the depth reaches the axis.
pub fn tangent_cylinder(
    development: &Development,
    line: [[f64; 2]; 2],
    slack: f64,
    radius: f64,
    side: AxisSide,
) -> Result<Development> {
    let ends = flat_line(line)?;
    if !(slack.is_finite() && slack >= 0.0 && radius.is_finite()) {
        return Err(Error::Argument);
    }
    let made = chart_at(
        "develop::tangent_cylinder",
        &development.surface,
        development.depth,
        |_, chart| {
            ktan::tangent_cylinder(
                chart,
                development.placement.kernel(),
                development.mirrored,
                ends,
                slack,
                radius,
                side,
            )
        },
    )?;
    laid(made)
}

/// Refuses a number not finite.
fn finite(xs: &[f64]) -> Result<()> {
    if xs.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        Err(Error::Argument)
    }
}

/// The chart of a record surface at `depth`, refused as the kernel refuses it.
fn chart_at<T>(
    op: &'static str,
    surface: &Surface,
    depth: f64,
    then: impl FnOnce(&solidcore::Kernel, &Chart) -> solidcore::Result<T>,
) -> Result<T> {
    if !depth.is_finite() {
        return Err(Error::Argument);
    }
    let s = solidcore_convert::surface(surface).map_err(invalid)?;
    run(op, |k| {
        let chart = Chart::of(&s, depth)?;
        Ok(Some(then(k, &chart)?))
    })?
    .ok_or(Error::Exception)
}

/// The flat point of `surface`'s parameters `uv`, laid at `depth` along its natural normal.
///
/// # Errors
/// [`Error::Argument`] for a number not finite; [`Error::Develop`] with the chart's refusal;
/// [`Error::Record`] for a surface the conversion refuses.
pub fn chart_point(surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[f64; 2]> {
    finite(&uv)?;
    chart_at("develop::chart_point", surface, depth, |_, c| {
        c.point(uv).map(Vec2::to_array)
    })
}

/// The parameters of the flat point `p` of `surface` laid at `depth`; on a cone the angle in the
/// turn nearest `near_u`.
///
/// # Errors
/// As [`chart_point`].
pub fn chart_param(surface: &Surface, depth: f64, p: [f64; 2], near_u: f64) -> Result<[f64; 2]> {
    finite(&[p[0], p[1], near_u])?;
    chart_at("develop::chart_param", surface, depth, |_, c| {
        c.param(Vec2::from_array(p), near_u)
    })
}

/// The chart's partial derivatives at `uv`, `[∂/∂u, ∂/∂v]`, of `surface` laid at `depth`.
///
/// # Errors
/// As [`chart_point`].
pub fn chart_jacobian(surface: &Surface, depth: f64, uv: [f64; 2]) -> Result<[[f64; 2]; 2]> {
    finite(&uv)?;
    chart_at("develop::chart_jacobian", surface, depth, |_, c| {
        c.jacobian(uv)
            .map(|[du, dv]| [du.to_array(), dv.to_array()])
    })
}

/// Each curve of `surface`'s parameters laid flat at `depth`, in order: a line or arc where the
/// chart keeps it, a curve's exact image on a plane or a cylinder, spans within `target` on a cone.
/// The curves need not meet end to end.
///
/// # Errors
/// [`Error::Argument`] for a depth or target not finite or a target not above 0; [`Error::Develop`]
/// with the kernel's refusal; [`Error::Record`] for a surface the conversion refuses.
pub fn flatten_curves(
    surface: &Surface,
    depth: f64,
    curves: &[Curve2],
    target: f64,
) -> Result<Vec<FlatEdge>> {
    if !(target.is_finite() && target > 0.0) {
        return Err(Error::Argument);
    }
    let cs: Vec<solidcore::eval::Curve2> = curves.iter().map(solidcore_convert::curve2).collect();
    let made = chart_at("develop::flatten_curves", surface, depth, |k, c| {
        cs.iter()
            .map(|curve| kf::flat_edge(k, c, curve, target))
            .collect::<solidcore::Result<Vec<_>>>()
    })?;
    Ok(made.iter().map(flat_edge).collect())
}

/// The kernel surface of a development's record surface.
fn chart_of(development: &Development) -> Result<solidcore::eval::Surface> {
    solidcore_convert::surface(&development.surface).map_err(invalid)
}

/// A record conversion's refusal as the record error it is.
fn invalid(e: impl std::fmt::Display) -> Error {
    Error::Record(e.to_string())
}

/// The record index of a loop or a position.
fn index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| Error::Exception)
}

/// The trim of a use until its pcurve is fitted on the folded face.
fn placeholder() -> Curve2 {
    Curve2::Spline {
        knots: vec![0.0, 0.0, 1.0, 1.0],
        points: vec![[0.0, 0.0], [1.0, 1.0]],
    }
}

/// The point of space a flat point `p` folds to, `at` along the surface's natural normal from it.
///
/// # Errors
/// [`Error::Argument`] unless `p` and `at` are finite; [`Error::Develop`] with the kernel's refusal.
pub fn fold_point(development: &Development, p: [f64; 2], at: f64) -> Result<[f64; 3]> {
    let [x, y] = p;
    if !(x.is_finite() && y.is_finite() && at.is_finite()) {
        return Err(Error::Argument);
    }
    let surface = chart_of(development)?;
    run("develop::fold_point", |_| {
        let chart = Chart::of(&surface, development.depth)?;
        let q = kfold::fold_point(
            &chart,
            development.placement.kernel(),
            development.mirrored,
            Vec2::new(x, y),
            at,
        )?;
        Ok(Some([q.x, q.y, q.z]))
    })?
    .ok_or(Error::Exception)
}

/// The flat `region` (in the flat frame: outer loop counter-clockwise, holes clockwise) as a one-face
/// sheet on the development's surface, `at` along its natural normal from it, the sheet's side the
/// flat's `+z` (against the surface's normal for a mirrored development). `tolerance` is the
/// sheet's record tolerance: an edge is a line or a circle only where the fold is proved within half of it.
///
/// # Errors
/// [`Error::Argument`] unless `at` is finite, `tolerance` finite and above 0, and the outer loop
/// is not empty; [`Error::Develop`] with the face of the kernel's refusal; [`Error::Record`] for a
/// record the conversion or the trims refuse.
pub fn fold(development: &Development, region: &Region2, at: f64, tolerance: f64) -> Result<Body> {
    if !(at.is_finite() && tolerance.is_finite() && tolerance > 0.0) || region.outer.segs.is_empty()
    {
        return Err(Error::Argument);
    }
    let surface = chart_of(development)?;
    let placement = &development.placement;
    let mirrored = development.mirrored;
    match &development.surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => {
            let frame = run("develop::fold", |_| {
                let chart = Chart::of(&surface, development.depth)?;
                Ok(Some(kfold::flat_frame(
                    &chart,
                    placement.kernel(),
                    mirrored,
                    at,
                )?))
            })?
            .ok_or(Error::Exception)?;
            let plane = solidcore_convert::record_plane(&frame);
            let mut curves = Vec::new();
            for l in region.loops() {
                for seg in &l.segs {
                    curves
                        .push(crate::sweep::Curve::from_seg2(seg, &plane).ok_or(Error::Argument)?);
                }
            }
            crate::sweep::planar_faces(&curves)
        }
        _ => {
            let loops: Vec<Vec<solidcore::prism::profile::Seg2>> = region
                .loops()
                .map(|l| l.segs.iter().map(solidcore_convert::seg2).collect())
                .collect();
            let folded = run("develop::fold", |_| {
                let chart = Chart::of(&surface, development.depth)?;
                Ok(Some(kfold::fold_face(
                    &chart,
                    placement.kernel(),
                    mirrored,
                    &loops,
                    at,
                    tolerance,
                )?))
            })?
            .ok_or(Error::Exception)?;
            let rec = sheet_record(folded, tolerance)?;
            Body::from_record(&rec, false).map(|(body, _)| body)
        }
    }
}

/// The record of a folded face: one face of one shell (used against its surface's normal where
/// the fold says), its edges and their uses, its NURBS forms, and its trims fitted over its domain.
fn sheet_record(folded: kfold::FoldedFace, tolerance: f64) -> Result<Brep> {
    let forward = folded.forward;
    let folded = canonical(folded)?;
    let vertices = folded
        .vertices
        .iter()
        .map(|&point| Vertex { point, tolerance })
        .collect();
    let forwards: Vec<bool> = folded.edges.iter().map(|e| e.forward).collect();
    let mut edges: Vec<Edge> = Vec::new();
    for e in folded.edges {
        edges.push(Edge {
            curve: solidcore_convert::record_curve(e.curve).map_err(invalid)?,
            nurbs: None,
            interval: e.interval,
            vertices: e.vertices,
            tolerance,
            uses: Vec::new(),
        });
    }
    let mut face_loops = Vec::new();
    for (li, lp) in folded.loops.iter().enumerate() {
        let mut oes = Vec::new();
        for (p, &edge) in lp.iter().enumerate() {
            let i = usize::try_from(edge).map_err(|_| Error::Exception)?;
            let forward = *forwards.get(i).ok_or(Error::Exception)?;
            let at = EdgeUseRef {
                face: 0,
                r#loop: index(li)?,
                position: index(p)?,
                upper: !forward,
            };
            edges.get_mut(i).ok_or(Error::Exception)?.uses.push(at);
            oes.push(OrientedEdge {
                edge,
                forward,
                pcurve: placeholder().into(),
            });
        }
        face_loops.push(Loop::Edges { edges: oes });
    }
    let mut face = Face {
        surface: solidcore_convert::record_surface(folded.surface).map_err(invalid)?,
        nurbs: None,
        domain: folded.domain,
        loops: face_loops,
    };

    let ks = solidcore_convert::surface(&face.surface).map_err(invalid)?;
    let frames: Vec<solidcore::eval::Frame> = form::frame_of(&ks).into_iter().collect();
    let (n, d) = form::surface(&ks, face.domain)
        .ok_or(Error::Unsupported("no NURBS form over the folded face"))?;
    face.nurbs = Some(
        solidcore_convert::record_surface(n)
            .map_err(invalid)?
            .into(),
    );
    face.domain = d;
    for e in &mut edges {
        let curve = solidcore_convert::curve(&e.curve).map_err(invalid)?;
        if let Some((label, _, Some((n, iv)))) = form::edge(&curve, e.interval, &frames, tolerance)
        {
            e.curve = solidcore_convert::record_curve(label).map_err(invalid)?;
            e.nurbs = Some(solidcore_convert::record_curve(n).map_err(invalid)?.into());
            e.interval = iv;
        }
    }

    let mut uses: Vec<Vec<EdgeUse<'_>>> = Vec::new();
    for l in &face.loops {
        let mut row = Vec::new();
        if let Loop::Edges { edges: oes } = l {
            for u in oes {
                let e = edges
                    .get(usize::try_from(u.edge).map_err(|_| Error::Exception)?)
                    .ok_or(Error::Exception)?;
                row.push(EdgeUse {
                    edge: u.edge,
                    curve: e.parameters(),
                    interval: e.interval,
                    forward: u.forward,
                    tolerance: e.tolerance,
                    given: None,
                });
            }
        }
        uses.push(row);
    }
    let fitted = pcurve::pcurves_within(face.parameters(), &uses, tolerance, Some(face.domain))
        .map_err(invalid)?;
    for (l, row) in face.loops.iter_mut().zip(fitted) {
        if let Loop::Edges { edges: oes } = l {
            for (u, pc) in oes.iter_mut().zip(row) {
                u.pcurve = pc.into();
            }
        }
    }

    Ok(Brep {
        version: VERSION,
        tolerance,
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace { face: 0, forward }],
            wires: vec![],
        }],
        faces: vec![face],
        edges,
        vertices,
    })
}

/// The folded face with its edges and vertices numbered as the record's canonical walk meets them:
/// each loop in order, backwards for a face used against its normal; vertices by their edges.
fn canonical(mut folded: kfold::FoldedFace) -> Result<kfold::FoldedFace> {
    let mut walk: Vec<usize> = Vec::new();
    for l in &folded.loops {
        let mut order = l.clone();
        if !folded.forward {
            order.reverse();
        }
        for e in order {
            walk.push(usize::try_from(e).map_err(|_| Error::Exception)?);
        }
    }
    let mut edge_at = vec![None; folded.edges.len()];
    for (new, &old) in walk.iter().enumerate() {
        let slot = edge_at.get_mut(old).ok_or(Error::Exception)?;
        // A folded face lists each edge once; a repeat would be written twice.
        if slot.is_some() {
            return Err(Error::Exception);
        }
        *slot = Some(index(new)?);
    }
    let mut edges = Vec::new();
    let mut vertex_at: Vec<Option<u32>> = vec![None; folded.vertices.len()];
    let mut vertices = Vec::new();
    for &old in &walk {
        let mut e = folded.edges.get(old).ok_or(Error::Exception)?.clone();
        for v in &mut e.vertices {
            let i = usize::try_from(*v).map_err(|_| Error::Exception)?;
            let slot = vertex_at.get_mut(i).ok_or(Error::Exception)?;
            if let Some(at) = *slot {
                *v = at;
            } else {
                let at = index(vertices.len())?;
                vertices.push(*folded.vertices.get(i).ok_or(Error::Exception)?);
                *slot = Some(at);
                *v = at;
            }
        }
        edges.push(e);
    }
    for l in &mut folded.loops {
        for e in l.iter_mut() {
            let i = usize::try_from(*e).map_err(|_| Error::Exception)?;
            *e = edge_at.get(i).copied().flatten().ok_or(Error::Exception)?;
        }
    }
    folded.edges = edges;
    folded.vertices = vertices;
    Ok(folded)
}

/// The pieces, each folded (`fold`), sewn into one sheet at `tolerance`. A piece's refusal names
/// the piece: its [`DevelopRefusal::face`] is the piece's index here.
///
/// # Errors
/// [`Error::Argument`] for no piece; otherwise as [`fold`] for a piece (its index named), and the
/// sewing's refusal ([`crate::stitch::sew`]).
pub fn fold_sew(pieces: &[(Development, Region2)], at: f64, tolerance: f64) -> Result<Sewn> {
    if pieces.is_empty() {
        return Err(Error::Argument);
    }
    let bodies = pieces
        .iter()
        .enumerate()
        .map(|(i, (development, region))| {
            fold(development, region, at, tolerance).map_err(|e| at_face(e, i))
        })
        .collect::<Result<Vec<Body>>>()?;
    let refs: Vec<&Body> = bodies.iter().collect();
    crate::stitch::sew(&refs, tolerance)
}

// Cubic pieces that follow a curve carried into the flat, each proved within a tolerance of it
// (`solidcore::develop::hermite`), for a caller that maps the curve itself.

/// The relative rounding a cubic piece's control points carry ([`cubic`]).
pub const ROUNDING: f64 = kh::ROUNDING;

/// A piece of a curve's parameter over which the curve is smooth ([`smooth_pieces`]), kept in
/// the kernel's form.
#[derive(Clone, Debug, PartialEq)]
pub struct Smooth(kh::Smooth);

impl Smooth {
    /// The piece of the parameter.
    #[must_use]
    pub fn span(&self) -> [f64; 2] {
        self.0.span()
    }

    /// At least the length of each of the curve's first four derivatives anywhere on the piece.
    #[must_use]
    pub fn rates(&self) -> [f64; 4] {
        self.0.rates()
    }

    /// At most how far a point of the piece, as [`Smooth::at`] reads it, lies from the curve the
    /// record holds at the same parameter.
    #[must_use]
    pub fn slack(&self) -> f64 {
        self.0.slack()
    }

    /// The curve's point and first derivative at `t`, from the piece's own form: at an end of
    /// the piece, the rate from its side.
    #[must_use]
    pub fn at(&self, t: f64) -> Option<(solidcore_record::Vec3, solidcore_record::Vec3)> {
        self.0.at(t).map(|(p, d)| {
            (
                solidcore_convert::record_vec3(p),
                solidcore_convert::record_vec3(d),
            )
        })
    }
}

/// The pieces of `curve` from parameter `a` to `b` over which it is smooth, in order, each with
/// bounds on its first four derivatives. `None` for a traced intersection, a spline whose pieces
/// cannot be had, a parameter range the curve does not cover, and a curve the conversion refuses.
#[must_use]
pub fn smooth_pieces(curve: &solidcore_record::brep::Curve, span: [f64; 2]) -> Option<Vec<Smooth>> {
    let curve = solidcore_convert::curve(curve).ok()?;
    kh::smooth_pieces(&curve, span).map(|pieces| pieces.into_iter().map(Smooth).collect())
}

/// A bound on the length of the fourth derivative of a map of a curve, from bounds on the
/// curve's first four derivatives and the map's.
#[must_use]
pub fn fourth(c: [f64; 4], g: [f64; 4]) -> f64 {
    kh::fourth(c, g)
}

/// How far a cubic piece over a step `h` lies at most from the carried curve it follows, where
/// the curve's fourth derivative is at most `fourth` long over the step.
#[must_use]
pub fn remainder(h: f64, fourth: f64) -> f64 {
    kh::remainder(h, fourth)
}

/// The parameters from `a` to `b`, in order, between which cubic pieces stand proved within
/// `tol` of the curve they follow, `off(t0, t1)` bounding how far the piece from `t0` to `t1`
/// lies from it.
pub fn nodes(off: impl Fn(f64, f64) -> Option<f64>, span: [f64; 2], tol: f64) -> Option<Vec<f64>> {
    kh::nodes(off, span, tol)
}

/// The cubic from `p0`, leaving it at the rate `d0`, to `p3`, reaching it at the rate `d3`, over
/// a step `h` of the parameter.
#[must_use]
pub fn cubic(
    p0: solidcore_record::Vec2,
    d0: solidcore_record::Vec2,
    p3: solidcore_record::Vec2,
    d3: solidcore_record::Vec2,
    h: f64,
) -> Seg2 {
    solidcore_convert::record_seg2(&kh::cubic(
        solidcore_convert::vec2(p0),
        solidcore_convert::vec2(d0),
        solidcore_convert::vec2(p3),
        solidcore_convert::vec2(d3),
        h,
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use solidcore::eval::{Curve, Surface as KSurface};

    /// A folded face that lists an edge twice is refused, not written with the edge twice.
    #[test]
    fn a_folded_face_listing_an_edge_twice_is_refused() {
        let edge = |a: u32, b: u32| kfold::FoldedEdge {
            curve: Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [1.0, 0.0, 0.0],
            },
            interval: [0.0, 1.0],
            vertices: [a, b],
            forward: true,
            bound: 0.0,
        };
        let face = |loops: Vec<Vec<u32>>| kfold::FoldedFace {
            surface: KSurface::Plane {
                origin: [0.0, 0.0, 0.0],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            domain: [[0.0, 1.0], [0.0, 1.0]],
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            edges: vec![edge(0, 1), edge(1, 0)],
            loops,
            forward: true,
        };
        assert_eq!(canonical(face(vec![vec![0, 1]])).unwrap().edges.len(), 2);
        assert_eq!(
            canonical(face(vec![vec![0, 1, 0]])).unwrap_err(),
            Error::Exception
        );
    }
}
