//! A sheet of one face on a given B-spline surface ([`sheet_from_surface`], solidcraft#13619) or
//! control net ([`sheet_from_net`], `surface.from_net`, solidcraft#32924), over the surface's
//! whole natural box: its sides are its edges, a side collapsed to a point (a pole) has none, and
//! a closed direction has one seam edge used twice (the kernel's `face_on`).
//!
//! A net becomes the record's spline by the one conversion STEP import makes
//! (`solidcore_nurbs::net::tensor_net`: its checks, the products `x·w`, clamping by knot insertion), so a
//! polynomial net's points and knots are the face's bit for bit. The sheet must pass the body
//! check, kinks allowed (`solidcore::topology::brep::validity_allowing_kinks`, the rule a
//! control-net edit's result meets): a net with a crease is a legitimate surface, and every
//! other finding is a typed refusal ([`NetSheetRefusal`]).
//!
//! Ops sequences the calls and compares: the kernel builds and checks, and the arithmetic is
//! `solidcore-nurbs`' and the kernel's.

use solidcore::geom::assert_array::labels::{DEGENERATE_FACES, INTERNAL_POLES};
use solidcore::kernel::Kernel;
use solidcore::math::{EFF_ZERO_DEG, EFF_ZERO_PARAM};
use solidcore::nurbs::b_spline_surface::BSplineSurface;
use solidcore::nurbs::knots::clamped_uniform;
use solidcore::nurbs::nurbs_crv::knots_fixup_would_move;
use solidcore::surface::surface::p1::DEGENERATE_TOL_3D;
use solidcore::surface::surface::Surface as KernelSurface;
use solidcore::topology::brep::{Finding, KinkedValidity};
use solidcore::topology::Brep;
use solidcore_nurbs::net::{record_spline, split_knots, tensor_net, NetFault, SpacingFault};
use solidcore_record::brep::{Brep as Record, Curve2, Loop, Surface};

use crate::body::Body;
use crate::session::run;
use crate::surface::sheet_starting;
use crate::surface_cvs::{kernel_surface, untrimmed, RecordNet};
use crate::sweep::coord_ok;
use crate::Error;

/// The most control points a given net has in all: the most a face's net is read back with
/// (`model.control_net`), so every sheet made reads back.
pub const MAX_NET_POINTS: usize = 1 << 16;

/// The most control points a given net has along one direction: the kernel's spline ray-pick
/// bound (`solidcore_nurbs::clamped::MAX_CONTROLS`), so every face made can be picked.
pub const MAX_LINE_POINTS: usize = solidcore_nurbs::clamped::MAX_CONTROLS;

/// A side of a face's parameter box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    /// `u = u_min`.
    UMin,
    /// `u = u_max`.
    UMax,
    /// `v = v_min`.
    VMin,
    /// `v = v_max`.
    VMax,
}

impl Side {
    /// The side's stable code, for a reply a client reads.
    pub const fn code(self) -> &'static str {
        match self {
            Side::UMin => "u_min",
            Side::UMax => "u_max",
            Side::VMin => "v_min",
            Side::VMax => "v_max",
        }
    }
}

/// An interior knot of the face's surface repeated `degree` times or more along `direction`
/// (0: u, 1: v): the surface may be only position-continuous across it there (a crease).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crease {
    /// 0: u, 1: v.
    pub direction: usize,
    /// The knot's value.
    pub value: f64,
    /// How many times it is repeated.
    pub multiplicity: usize,
}

/// What a sheet made on a surface is, read back from what was built.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetFacts {
    /// The face's degrees, control-point counts and knots along u and v, read from the built
    /// record.
    pub degree: [usize; 2],
    /// Its control points along u and along v.
    pub count: [usize; 2],
    /// Its knot vectors along u and v.
    pub knots: [Vec<f64>; 2],
    /// Whether the face closes on itself along u and along v: a seam edge whose two uses run
    /// along opposite sides of its box.
    pub closed: [bool; 2],
    /// The sides of its box collapsed to a point (poles): no edge runs along them.
    pub poles: Vec<Side>,
    /// Its interior knots repeated `degree` times or more ([`Crease`]).
    pub creases: Vec<Crease>,
    /// How many of the body check's findings are kinks (allowed).
    pub kink_findings: usize,
    /// Its edges.
    pub edges: usize,
    /// Its vertices.
    pub vertices: usize,
}

/// What a sheet made on a given net is.
#[derive(Clone, Debug, PartialEq)]
pub struct NetSheet {
    /// Whether its surface is rational (weights were given).
    pub rational: bool,
    /// Its degrees along u and v, as the face has them.
    pub degree: [usize; 2],
    /// Its control points along u and v, as the face has them (after clamping).
    pub count: [usize; 2],
    /// Its knots along u and v, read from the built face (after clamping).
    pub knots: [Vec<f64>; 2],
    /// Whether the knots given (or made: clamped uniform) along u and v were clamped to the
    /// domain's ends, so the face's net there is the clamped net of the same surface.
    pub clamped_input: [bool; 2],
    /// What the sheet is ([`SheetFacts`]).
    pub facts: SheetFacts,
}

/// Why a sheet is not made on a given surface or net. Nothing is made when one is refused.
#[derive(Clone, Debug, PartialEq)]
pub enum NetSheetRefusal {
    /// More control points than [`MAX_NET_POINTS`] in all, or [`MAX_LINE_POINTS`] along a
    /// direction.
    TooManyPoints {
        /// The control points along u and v (the first row's length along v).
        count: [usize; 2],
        /// The control points in all.
        total: usize,
    },
    /// Along `direction` (0: u, 1: v), fewer than 2 or `degree + 1` control points.
    Count {
        /// 0: u, 1: v.
        direction: usize,
        /// The control points along it.
        count: usize,
        /// The degree along it.
        degree: usize,
    },
    /// A control-point coordinate not finite or past `crate::sweep::MAX_COORD`.
    Point,
    /// The net is not a record spline: its own reason (`solidcore_nurbs::net::NetFault`).
    Net(NetFault),
    /// The (clamped) knots cannot bound one face as given: knots the kernel's constructors would
    /// merge or spread apart, or an interior knot that splits the surface.
    Spacing {
        /// 0: u, 1: v.
        direction: usize,
        /// Which.
        why: SpacingFault,
    },
    /// The surface is not a B-spline surface of the record.
    NotSpline,
    /// The surface spans no area: its net is one point or lies on one curve.
    Degenerate,
    /// The surface's net collapses to a point or a line inside its box (an internal pole).
    InternalPole,
    /// The body check fails the sheet with these findings, none of them a kink.
    Invalid(Vec<Finding>),
    /// The kernel failed.
    Failed(Error),
}

impl NetSheetRefusal {
    /// The refusal's stable code, for a reply a client reads.
    pub fn code(&self) -> &'static str {
        match self {
            NetSheetRefusal::TooManyPoints { .. } => "too_many_points",
            NetSheetRefusal::Count { .. } => "count",
            NetSheetRefusal::Point => "point",
            NetSheetRefusal::Net(fault) => match fault {
                NetFault::Degree(_) => "degree",
                NetFault::Count(_) => "count",
                NetFault::KnotCount { .. } => "knot_count",
                NetFault::Knots | NetFault::Clamp { .. } | NetFault::Unclamped => "knots",
                NetFault::EmptyDomain => "empty_domain",
                NetFault::Point | NetFault::TooFar { .. } => "point",
                NetFault::Weight | NetFault::NotFinite => "weight",
                NetFault::Ragged | NetFault::WeightLayout { .. } => "ragged",
            },
            NetSheetRefusal::Spacing {
                why: SpacingFault::TooClose { .. },
                ..
            } => "knots_too_close",
            NetSheetRefusal::Spacing {
                why: SpacingFault::Split { .. },
                ..
            } => "split_knot",
            NetSheetRefusal::NotSpline => "not_spline",
            NetSheetRefusal::Degenerate => "degenerate",
            NetSheetRefusal::InternalPole => "internal_pole",
            NetSheetRefusal::Invalid(_) => "invalid_sheet",
            NetSheetRefusal::Failed(_) => "failed",
        }
    }
}

impl std::fmt::Display for NetSheetRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let way = |d: &usize| if *d == 0 { "u" } else { "v" };
        match self {
            NetSheetRefusal::TooManyPoints { count: [u, v], total } => write!(
                f,
                "a net of {u} × {v} control points ({total} in all): at most {MAX_NET_POINTS} in all and {MAX_LINE_POINTS} along u or v"
            ),
            NetSheetRefusal::Count { direction, count, degree } => write!(
                f,
                "{count} control points along {} for degree {degree}: at least 2 and degree + 1 are needed",
                way(direction)
            ),
            NetSheetRefusal::Point => write!(
                f,
                "a control point coordinate that is not a finite number within {} mm",
                crate::sweep::MAX_COORD
            ),
            NetSheetRefusal::Net(fault) => write!(f, "{fault}"),
            NetSheetRefusal::Spacing { direction, why } => write!(f, "along {}: {why}", way(direction)),
            NetSheetRefusal::NotSpline => write!(f, "not a B-spline surface"),
            NetSheetRefusal::Degenerate => {
                write!(f, "the surface spans no area: its control points lie on one point or one curve")
            }
            NetSheetRefusal::InternalPole => write!(
                f,
                "the control net collapses to a point inside the surface (an internal pole)"
            ),
            NetSheetRefusal::Invalid(findings) => {
                let names: Vec<&str> = findings.iter().map(|x| x.name).collect();
                write!(f, "the sheet fails the body check: {}", names.join(", "))
            }
            NetSheetRefusal::Failed(e) => write!(f, "the kernel failed: {e}"),
        }
    }
}

/// What the kernel built: the sheet, or a surface of no area.
enum Built {
    Degenerate,
    Sheet(Box<Brep>),
}

/// A sheet of one face on the record's B-spline surface `surface` (polynomial or rational), over
/// its whole natural box, on its knots and points exactly as they are. The face faces the
/// surface's natural normal, ∂S/∂u × ∂S/∂v. With the record, what the sheet is, read back from
/// what was built.
///
/// Every surface is checked before anything is made of it, so a caller holding a record surface
/// from anywhere (a net, a file, another operation) gets a typed refusal, never another face:
/// sizes ([`MAX_NET_POINTS`], [`MAX_LINE_POINTS`]), the record's own rules
/// (`solidcore_nurbs::net::record_spline`: degrees, finite clamped knots, finite points within
/// `crate::sweep::MAX_COORD`, positive weights), knots the kernel's constructors would merge or
/// spread apart (the kernel's own rule, `knots_fixup_would_move`, so the face is on the knots
/// given bit for bit) and an interior knot that splits the surface. A surface on unclamped
/// knots is refused ([`NetSheetRefusal::Net`]); [`sheet_from_net`] clamps a net's first.
///
/// # Errors
/// [`NetSheetRefusal::NotSpline`] for another surface; [`NetSheetRefusal::TooManyPoints`],
/// [`NetSheetRefusal::Net`] and [`NetSheetRefusal::Spacing`] for one the checks above refuse;
/// [`NetSheetRefusal::Degenerate`], [`NetSheetRefusal::InternalPole`] and
/// [`NetSheetRefusal::Invalid`] for a sheet the body check fails other than by kinks;
/// [`NetSheetRefusal::Failed`] when the kernel fails.
pub fn sheet_from_surface(surface: &Surface) -> Result<(Record, SheetFacts), NetSheetRefusal> {
    let (u, v, net) = match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (u_knots, v_knots, RecordNet::Plain(points)),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (u_knots, v_knots, RecordNet::Rational(homogeneous)),
        _ => return Err(NetSheetRefusal::NotSpline),
    };
    let rows: Vec<usize> = match net {
        RecordNet::Plain(n) => n.iter().map(Vec::len).collect(),
        RecordNet::Rational(n) => n.iter().map(Vec::len).collect(),
    };
    too_many(&rows)?;
    let degree = record_spline(surface, crate::sweep::MAX_COORD)
        .map_err(NetSheetRefusal::Net)?
        .ok_or(NetSheetRefusal::NotSpline)?;
    for (direction, (k, d)) in [u, v].into_iter().zip(degree).enumerate() {
        if let Some(values) = knots_fixup_would_move(k, EFF_ZERO_PARAM) {
            return Err(NetSheetRefusal::Spacing {
                direction,
                why: SpacingFault::TooClose { values },
            });
        }
        split_knots(k, d).map_err(|why| NetSheetRefusal::Spacing { direction, why })?;
    }
    let nurb = kernel_surface(u, v, net).map_err(NetSheetRefusal::Failed)?;
    let built = run("net_sheet::sheet_from_surface", |k: &mut Kernel| {
        let s = KernelSurface::from(BSplineSurface::from_gw_nurb(&nurb));
        if s.is_degenerate_point(k, DEGENERATE_TOL_3D, None)?
            || s.is_degenerate_curve(k, EFF_ZERO_DEG, None, DEGENERATE_TOL_3D)?
        {
            return Ok(Ok(Built::Degenerate));
        }
        Ok(
            sheet_starting(k, BSplineSurface::from_gw_nurb(&nurb), None)?
                .map(|b| Built::Sheet(Box::new(b))),
        )
    })
    .map_err(NetSheetRefusal::Failed)?
    .map_err(NetSheetRefusal::Failed)?;
    let Built::Sheet(brep) = built else {
        return Err(NetSheetRefusal::Degenerate);
    };
    let body = Body::new(*brep);
    let kinks = match body
        .validity_allowing_kinks()
        .map_err(NetSheetRefusal::Failed)?
    {
        KinkedValidity::Valid(kinks) => kinks.len(),
        KinkedValidity::PointersInvalid => return Err(NetSheetRefusal::Invalid(Vec::new())),
        KinkedValidity::Invalid(findings) => return Err(refusal_of(findings)),
    };
    let (record, _) = body.to_record().map_err(NetSheetRefusal::Failed)?;
    // What the face is, read from the built record: its knots and its net's counts (an
    // untrimmed face, as `model.control_net` reads it).
    let ((bu, bv), built_net) = untrimmed(&record).map_err(NetSheetRefusal::Failed)?;
    let knots = [bu.to_vec(), bv.to_vec()];
    let sides = record
        .faces
        .first()
        .map(|face| record_sides(face, &knots))
        .unwrap_or_default();
    let count = [built_net.rows(), built_net.cols()];
    let degree = [
        bu.len().saturating_sub(count[0].saturating_add(1)),
        bv.len().saturating_sub(count[1].saturating_add(1)),
    ];
    let facts = SheetFacts {
        closed: closed(&sides),
        poles: poles(&sides),
        creases: creases(&knots, degree),
        kink_findings: kinks,
        edges: record.edges.len(),
        vertices: record.vertices.len(),
        degree,
        count,
        knots,
    };
    Ok((record, facts))
}

/// [`NetSheetRefusal::TooManyPoints`] for rows of these lengths past [`MAX_NET_POINTS`] in all
/// or [`MAX_LINE_POINTS`] along either way (along v: the longest row).
fn too_many(rows: &[usize]) -> Result<(), NetSheetRefusal> {
    let nu = rows.len();
    let nv = rows.iter().copied().max().unwrap_or(0);
    let total = rows.iter().fold(0usize, |n, r| n.saturating_add(*r));
    if total > MAX_NET_POINTS || nu > MAX_LINE_POINTS || nv > MAX_LINE_POINTS {
        return Err(NetSheetRefusal::TooManyPoints {
            count: [nu, nv],
            total,
        });
    }
    Ok(())
}

/// The body check's findings as the refusal they name: a face of no area, an internal pole, or
/// any other finding by its names.
fn refusal_of(findings: Vec<Finding>) -> NetSheetRefusal {
    if findings.iter().any(|f| DEGENERATE_FACES.contains(&f.code)) {
        return NetSheetRefusal::Degenerate;
    }
    if findings.iter().any(|f| INTERNAL_POLES.contains(&f.code)) {
        return NetSheetRefusal::InternalPole;
    }
    NetSheetRefusal::Invalid(findings)
}

/// The side of the face's box each edge use of its record's loop runs along, with its edge: a
/// use whose pcurve's control points all lie on one side (`model.control_net`'s untrimmed test).
/// Read from the record's pcurves, so a seam's two uses are told apart and a use that ends at a
/// pole keeps its side (the box's corners are not projected back from the vertex).
fn record_sides(face: &solidcore_record::brep::Face, knots: &[Vec<f64>; 2]) -> Vec<(u32, Side)> {
    let [u, v] = knots;
    let ends = |k: &[f64]| -> Option<[f64; 2]> {
        let first = *k.first()?;
        let last = *k.last()?;
        Some([first, last])
    };
    let (Some([u0, u1]), Some([v0, v1])) = (ends(u), ends(v)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for l in &face.loops {
        let Loop::Edges { edges } = l else {
            continue;
        };
        for used in edges {
            let Curve2::Spline { points, .. } = &*used.pcurve else {
                continue;
            };
            let on = |k: usize, at: f64| points.iter().all(|p| p.get(k) == Some(&at));
            let side = if on(0, u0) {
                Side::UMin
            } else if on(0, u1) {
                Side::UMax
            } else if on(1, v0) {
                Side::VMin
            } else if on(1, v1) {
                Side::VMax
            } else {
                continue;
            };
            out.push((used.edge, side));
        }
    }
    out
}

/// Whether some edge runs along both sides of the box across u (`UMin` and `UMax`), and across
/// v: a closed direction's seam.
fn closed(sides: &[(u32, Side)]) -> [bool; 2] {
    let seam = |a: Side, b: Side| {
        sides
            .iter()
            .any(|(e, s)| *s == a && sides.iter().any(|(f, t)| f == e && *t == b))
    };
    [seam(Side::UMin, Side::UMax), seam(Side::VMin, Side::VMax)]
}

/// The sides of the box no edge runs along.
fn poles(sides: &[(u32, Side)]) -> Vec<Side> {
    [Side::UMin, Side::UMax, Side::VMin, Side::VMax]
        .into_iter()
        .filter(|side| !sides.iter().any(|(_, s)| s == side))
        .collect()
}

/// The interior knots repeated `degree` times or more, along u then v.
fn creases(knots: &[Vec<f64>; 2], degree: [usize; 2]) -> Vec<Crease> {
    let mut out = Vec::new();
    for (direction, (knots, degree)) in knots.iter().zip(degree).enumerate() {
        let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
            continue;
        };
        let mut i = 0;
        while let Some(&value) = knots.get(i) {
            let multiplicity = knots.iter().skip(i).take_while(|k| **k == value).count();
            if value != first && value != last && multiplicity >= degree {
                out.push(Crease {
                    direction,
                    value,
                    multiplicity,
                });
            }
            i += multiplicity.max(1);
        }
    }
    out
}

/// A sheet of one face on the B-spline surface a control net gives: `points[i][j]` the point of
/// u index `i` and v index `j`, of `degree` `[u, v]` on full knot vectors `knots` (each count +
/// degree + 1 long; `None`: clamped uniform, the kernel's `clamped_uniform`), rational with
/// `weights` (laid out as `points`) when given. The net becomes the record's spline as STEP
/// import makes it (`solidcore_nurbs::net::tensor_net`): a polynomial net's points and knots
/// as given, a rational one's products `x·w`, unclamped knots clamped by knot insertion (no refit). Then
/// [`sheet_from_surface`].
///
/// # Errors
/// [`NetSheetRefusal`]: sizes past [`MAX_NET_POINTS`] or [`MAX_LINE_POINTS`] (checked first,
/// before anything is made of the net), too few points for a degree, a coordinate not finite or
/// too large, the net's own faults, knots too close or splitting the surface, and those of
/// [`sheet_from_surface`].
pub fn sheet_from_net(
    degree: [usize; 2],
    knots: Option<[Vec<f64>; 2]>,
    points: &[Vec<[f64; 3]>],
    weights: Option<&[Vec<f64>]>,
) -> Result<(Record, NetSheet), NetSheetRefusal> {
    let rows: Vec<usize> = points.iter().map(Vec::len).collect();
    too_many(&rows)?;
    let nu = points.len();
    let nv = points.first().map_or(0, Vec::len);
    if rows.iter().any(|n| *n != nv) {
        return Err(NetSheetRefusal::Net(NetFault::Ragged));
    }
    for (direction, (count, d)) in [nu, nv].into_iter().zip(degree).enumerate() {
        if !(1..=solidcore_record::brep::MAX_SPLINE_DEGREE).contains(&d) {
            return Err(NetSheetRefusal::Net(NetFault::Degree(d)));
        }
        if count < 2 || count <= d {
            return Err(NetSheetRefusal::Count {
                direction,
                count,
                degree: d,
            });
        }
    }
    if !points.iter().flatten().all(|p| coord_ok(p)) {
        return Err(NetSheetRefusal::Point);
    }
    let given = if let Some(k) = knots {
        k
    } else {
        let uniform = |count: usize, d: usize| {
            clamped_uniform(count, d).map_err(|e| NetSheetRefusal::Failed(crate::error::status(e)))
        };
        let [du, dv] = degree;
        [uniform(nu, du)?, uniform(nv, dv)?]
    };
    let surface =
        tensor_net(degree, given.clone(), points, weights).map_err(NetSheetRefusal::Net)?;
    let rational = matches!(surface, Surface::RationalSpline { .. });
    let (record, facts) = sheet_from_surface(&surface)?;
    // Knots given that were not the face's: clamped by knot insertion (the face's are read from
    // the built record, and the kernel's knot rule kept them bit for bit from the conversion).
    let bits = |k: &[f64]| k.iter().map(|x| x.to_bits()).collect::<Vec<u64>>();
    let [gu, gv] = &given;
    let [fu, fv] = &facts.knots;
    let clamped_input = [bits(gu) != bits(fu), bits(gv) != bits(fv)];
    Ok((
        record,
        NetSheet {
            rational,
            degree: facts.degree,
            count: facts.count,
            knots: facts.knots.clone(),
            clamped_input,
            facts,
        },
    ))
}

#[cfg(test)]
#[path = "net_sheet_tests.rs"]
mod tests;
