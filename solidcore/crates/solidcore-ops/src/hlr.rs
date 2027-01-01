//! Exact orthographic hidden lines for placed record bodies, and the silhouettes of their curved
//! faces: the kernel's [`solidcore::hlr`] on the record. A body is validated, copied into the
//! kernel's kinds through `solidcore-convert` (a blend face as its NURBS form, its net, with the
//! net's bound from the blend's definition, certified again as `face_surface` certifies it) and
//! prepared once; scenes of its placements are drawn from it. The drawing comes back in the
//! record's vectors and segments.
//!
//! Nothing here computes: every answer is the kernel's, its numbers copied field by field.

use serde::Serialize;
use solidcore::hlr as k;
use solidcore_convert::{record_seg2, record_vec3, vec3};
use solidcore_record::brep::{Brep, Curve, Loop, Surface};
use solidcore_record::{Seg2, Vec3};

pub use k::{
    EdgeKind, HlrError, Options, PrepareReport, Prepared, Serial, Source, Stats, Unsupported,
    Visibility, Workers, MAX_COORDINATE, MAX_ITEMS, MAX_THREADS, MAX_TRIM_SAMPLES,
};

/// How exactly a drawn curve stands for its source: the record's data type
/// ([`solidcore_record::CurveAccuracy`]).
pub use solidcore_record::CurveAccuracy;

/// The same accuracy for a curve scaled by `factor` (above 0): a deviation scales with it, and
/// an analytic curve stays analytic ([`k::CurveAccuracy::scaled`]).
#[must_use]
pub fn scaled(accuracy: CurveAccuracy, factor: f64) -> CurveAccuracy {
    self::accuracy(kernel_accuracy(accuracy).scaled(factor))
}

fn kernel_accuracy(a: CurveAccuracy) -> k::CurveAccuracy {
    match a {
        CurveAccuracy::Analytic => k::CurveAccuracy::Analytic,
        CurveAccuracy::Bounded { max_deviation_mm } => {
            k::CurveAccuracy::Bounded { max_deviation_mm }
        }
        CurveAccuracy::Sampled {
            max_sample_deviation_mm,
        } => k::CurveAccuracy::Sampled {
            max_sample_deviation_mm,
        },
    }
}

fn accuracy(a: k::CurveAccuracy) -> CurveAccuracy {
    match a {
        k::CurveAccuracy::Analytic => CurveAccuracy::Analytic,
        k::CurveAccuracy::Bounded { max_deviation_mm } => {
            CurveAccuracy::Bounded { max_deviation_mm }
        }
        k::CurveAccuracy::Sampled {
            max_sample_deviation_mm,
        } => CurveAccuracy::Sampled {
            max_sample_deviation_mm,
        },
    }
}

/// An orthographic view: `d` is the direction of sight; screen coordinates are `(p · x, p · y)`.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Screen x.
    pub x: Vec3,
    /// Screen y.
    pub y: Vec3,
    /// The direction of sight.
    pub d: Vec3,
}

impl View {
    /// The view looking along `d` with `up` up the screen ([`k::View::new`]).
    ///
    /// # Errors
    /// A direction or up of no direction, or parallel ones.
    pub fn new(d: Vec3, up: Vec3) -> Result<View, HlrError> {
        k::View::new(vec3(d), vec3(up)).map(view_back)
    }
    /// `p` on the screen ([`k::View::screen`]).
    #[must_use]
    pub fn screen(&self, p: Vec3) -> [f64; 2] {
        kernel_view(self).screen(vec3(p))
    }
}

fn kernel_view(v: &View) -> k::View {
    k::View {
        x: vec3(v.x),
        y: vec3(v.y),
        d: vec3(v.d),
    }
}

fn view_back(v: k::View) -> View {
    View {
        x: record_vec3(v.x),
        y: record_vec3(v.y),
        d: record_vec3(v.d),
    }
}

/// A coplanar strip in which a straight silhouette is suppressed.
#[derive(Clone)]
pub struct SilhouetteClip(k::SilhouetteClip);

impl SilhouetteClip {
    /// The strip spans from `start` to `end` along its base and across sorted disjoint
    /// `heights` along `up`. The two directions must be perpendicular.
    #[must_use]
    pub fn new(
        start: Vec3,
        end: Vec3,
        up: Vec3,
        heights: Vec<[f64; 2]>,
        tolerance: f64,
    ) -> Option<Self> {
        k::SilhouetteClip::new(vec3(start), vec3(end), vec3(up), heights, tolerance).map(Self)
    }

    /// Keep the parts of a line's sorted, disjoint parameter ranges that fall outside the
    /// strip. Parameters run from 0 at `a` to 1 at `b`, with all ranges inside [0, 1].
    #[must_use]
    pub fn remaining(&self, a: Vec3, b: Vec3, ranges: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
        self.0.remaining(vec3(a), vec3(b), ranges)
    }
}

/// Apply the clips before tracing and resolving coincident hidden lines.
pub fn clip_silhouettes(prepared: &mut Prepared, clips: &[SilhouetteClip]) {
    prepared.clip_silhouettes(clips.iter().map(|clip| clip.0.clone()));
}

/// One placed body: `world = rotation * local + translation`, rotation columns given.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    /// Into the prepared bodies.
    pub body: usize,
    /// The rotation's columns.
    pub rotation: [Vec3; 3],
    /// The translation.
    pub translation: Vec3,
}

fn kernel_placement(p: &Placement) -> k::Placement {
    k::Placement {
        body: p.body,
        rotation: p.rotation.map(vec3),
        translation: vec3(p.translation),
    }
}

/// A piece of a drawn line between the points where its visibility can change.
#[derive(Clone, Debug, Serialize)]
pub struct Piece {
    /// Parameter range on the source curve.
    pub t: [f64; 2],
    /// Whether it is seen.
    pub visibility: Visibility,
    /// Drawn by another piece: a hidden or uncertain piece lying on a visible one (hidden lines
    /// never show through visible ones), or a duplicate of a visible or hidden piece.
    pub covered: bool,
    /// The piece on screen (millimetres): lines and conic arcs where the projection is exact,
    /// chords otherwise.
    pub geometry: Vec<Seg2>,
    /// How exactly `geometry` stands for the projected curve.
    pub accuracy: CurveAccuracy,
}

/// One drawn curve: an edge or a silhouette of one placement, in pieces.
#[derive(Clone, Debug, Serialize)]
pub struct Line {
    /// Index into the scene's placements.
    pub placement: usize,
    /// What it draws.
    pub source: Source,
    /// Its pieces, in order along it.
    pub pieces: Vec<Piece>,
}

/// A scene's hidden-line drawing.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Drawing {
    /// The lines.
    pub lines: Vec<Line>,
    /// Faces outside the supported subset: their silhouettes are missing and what they could
    /// hide is uncertain.
    pub unsupported: Vec<Unsupported>,
    /// What the drawing took.
    pub stats: Stats,
}

/// One curved face's silhouette on screen, as [`silhouettes`] gives it.
#[derive(Clone, Debug)]
pub struct Silhouette {
    /// The first face of the faces on its surface, as [`Source::Silhouette`] names it.
    pub face: usize,
    /// Lines and conic arcs where the curve is exact, chords between `points` otherwise.
    pub geometry: Vec<Seg2>,
    /// How exactly `geometry` stands for the silhouette.
    pub accuracy: CurveAccuracy,
    /// Points along it, from its start to its end: on the curve itself where `accuracy` is
    /// analytic, on its sampled approximation (within `accuracy`) otherwise.
    pub points: Vec<[f64; 2]>,
    /// The silhouette as the exact curve it is, where it is a spline (a revolution's profile
    /// turned onto its outline, seen square to the axis): in space, placed, with the
    /// parameters of its ends and the ends themselves. `None` otherwise.
    pub exact: Option<(Curve, [f64; 2], [Vec3; 2])>,
}

/// How far face `face` of `b` may be drawn from what it is: a blend's net certified again
/// against its rebuilt definition, its bound ε ([`crate::face_surface::Exact::Blend`]); 0 for an
/// exact round, whose net is its definition, for a face that is its surface, and for a
/// screw-swept wall, which is drawn from its net as before (its definition is not given back to
/// the kernel yet, as `face_surface` does not).
///
/// # Errors
/// A net its definition does not certify, or a definition the kernel does not rebuild, as
/// [`HlrError::Invalid`] (loading the record into the kernel refuses both); a cancel; an
/// internal failure of the session.
fn face_bound(b: &Brep, face: usize) -> Result<f64, HlrError> {
    let Some(f) = b.faces.get(face) else {
        return Err(HlrError::Invalid("face"));
    };
    if !matches!(f.surface, Surface::Blend { .. }) {
        return Ok(0.);
    }
    match crate::face_surface::FaceSurface::of(b, face) {
        Ok(s) => Ok(match s.exact() {
            crate::face_surface::Exact::Blend { bound } => *bound,
            _ => 0.,
        }),
        Err(crate::Error::DefinitionNotCertified { .. }) => Err(HlrError::Invalid(
            "a blend face whose net its definition does not certify",
        )),
        Err(crate::Error::Cancelled) => Err(HlrError::Cancelled),
        Err(crate::Error::Reentered | crate::Error::Internal(_)) => {
            Err(HlrError::Internal("a blend face's definition"))
        }
        Err(_) => Err(HlrError::Invalid(
            "a blend face whose definition the kernel does not rebuild",
        )),
    }
}

/// The body `b` in the kernel's kinds, polling `cancel` before each face. A blend face is its
/// NURBS form, with its certified bound from its definition ([`face_bound`]).
fn kernel_body(b: &Brep, cancel: &dyn Fn() -> bool) -> Result<k::body::Brep, HlrError> {
    let curve = |c| solidcore_convert::curve(c).map_err(|_| HlrError::Unsupported("edge curve"));
    let surface = |s: &Surface| match s {
        Surface::Blend { .. } => Err(HlrError::Unsupported(
            "a blend's label (draw its NURBS form)",
        )),
        Surface::Sweep { .. } => Err(HlrError::Unsupported(
            "a sweep's label (draw its NURBS form)",
        )),
        s => solidcore_convert::surface(s).map_err(|_| HlrError::Unsupported("face surface")),
    };
    let edges = b
        .edges
        .iter()
        .map(|e| {
            Ok(k::body::Edge {
                curve: curve(&e.curve)?,
                nurbs: e.nurbs.as_deref().map(curve).transpose()?,
                interval: e.interval,
                tolerance: e.tolerance,
            })
        })
        .collect::<Result<_, HlrError>>()?;
    let faces = b
        .faces
        .iter()
        .enumerate()
        .map(|(fi, f)| {
            // Rebuilding a blend's definition is the longest step between the kernel's polls.
            if cancel() {
                return Err(HlrError::Cancelled);
            }
            // A blend's label has no surface of its own: its face is drawn as its NURBS form.
            let (label, form) = match (&f.surface, f.nurbs.as_deref()) {
                (Surface::Blend { .. } | Surface::Sweep { .. }, Some(net)) => (net, None),
                (label, form) => (label, form),
            };
            Ok(k::body::Face {
                surface: surface(label)?,
                nurbs: form.map(surface).transpose()?,
                domain: f.domain,
                loops: f
                    .loops
                    .iter()
                    .map(|l| match l {
                        Loop::Edges { edges } => k::body::Loop::Edges {
                            edges: edges
                                .iter()
                                .map(|u| k::body::OrientedEdge {
                                    edge: u.edge,
                                    forward: u.forward,
                                })
                                .collect(),
                        },
                        Loop::Vertex { vertex } => k::body::Loop::Vertex { vertex: *vertex },
                    })
                    .collect(),
                bound: face_bound(b, fi)?,
            })
        })
        .collect::<Result<_, HlrError>>()?;
    let vertices = b
        .vertices
        .iter()
        .map(|v| k::body::Vertex { point: v.point })
        .collect();
    Ok(k::body::Brep {
        vertices,
        edges,
        faces,
    })
}

/// The body `b` prepared for drawing ([`prepare_cancellable`], never cancelled).
///
/// # Errors
/// See [`prepare_cancellable`].
pub fn prepare(b: &Brep, opts: &Options) -> Result<Prepared, HlrError> {
    prepare_cancellable(b, opts, &|| false)
}

/// The body `b` validated, copied into the kernel's kinds and prepared for drawing
/// ([`k::prepare_cancellable`]), polling `cancel`.
///
/// # Errors
/// An invalid record, a curve or surface the kernel's kinds don't hold, or the kernel's refusal.
pub fn prepare_cancellable(
    b: &Brep,
    opts: &Options,
    cancel: &dyn Fn() -> bool,
) -> Result<Prepared, HlrError> {
    crate::record_check::validate(b).map_err(|_| HlrError::Invalid("portable B-rep"))?;
    k::prepare_cancellable(&kernel_body(b, cancel)?, opts, cancel)
}

/// The body `b` prepared for the silhouettes of `face` alone ([`k::prepare_face`]). `prior` is
/// what was prepared of the same body with the same options before.
///
/// # Errors
/// As [`prepare`], or a `face` the body does not have.
pub fn prepare_face(
    b: &Brep,
    face: usize,
    prior: Option<&Prepared>,
    opts: &Options,
) -> Result<Prepared, HlrError> {
    crate::record_check::validate(b).map_err(|_| HlrError::Invalid("portable B-rep"))?;
    k::prepare_face(&kernel_body(b, &|| false)?, face, prior, opts)
}

/// [`prepare_cancellable`], or `None` for a freeform face `opts` leaves out
/// ([`k::prepare_unless_freeform`]).
///
/// # Errors
/// As [`prepare_cancellable`].
pub fn prepare_unless_freeform(
    b: &Brep,
    opts: &Options,
    cancel: &dyn Fn() -> bool,
) -> Result<Option<Prepared>, HlrError> {
    crate::record_check::validate(b).map_err(|_| HlrError::Invalid("portable B-rep"))?;
    k::prepare_unless_freeform(&kernel_body(b, cancel)?, opts, cancel)
}

/// The hidden-line drawing of the scene `scene` of the bodies `defs` in `view`, on the calling
/// thread ([`k::hidden_lines`]).
///
/// # Errors
/// The kernel's refusal: an invalid placement or view, a budget exceeded, cancelled.
pub fn hidden_lines(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Drawing, HlrError> {
    hidden_lines_on(defs, scene, view, opts, cancel, &Serial)
}

/// [`hidden_lines`] on the threads `workers` runs ([`k::hidden_lines_on`]).
///
/// # Errors
/// As [`hidden_lines`].
pub fn hidden_lines_on(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
    workers: &dyn Workers,
) -> Result<Drawing, HlrError> {
    hidden_lines_of_on(defs, scene, &[], view, opts, cancel, workers)
}

/// [`hidden_lines_on`] drawing the lines of only the placements `lines_of` marks, the others
/// only hiding what lies behind them ([`k::hidden_lines_of_on`]).
///
/// # Errors
/// As [`hidden_lines`], and a `lines_of` that is neither empty nor one flag per placement.
pub fn hidden_lines_of_on(
    defs: &[Prepared],
    scene: &[Placement],
    lines_of: &[bool],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
    workers: &dyn Workers,
) -> Result<Drawing, HlrError> {
    let scene: Vec<k::Placement> = scene.iter().map(kernel_placement).collect();
    let d = k::hidden_lines_of_on(
        defs,
        &scene,
        lines_of,
        &kernel_view(view),
        opts,
        cancel,
        workers,
    )?;
    Ok(Drawing {
        lines: d
            .lines
            .into_iter()
            .map(|l| Line {
                placement: l.placement,
                source: l.source,
                pieces: l
                    .pieces
                    .into_iter()
                    .map(|p| Piece {
                        t: p.t,
                        visibility: p.visibility,
                        covered: p.covered,
                        geometry: p.geometry.iter().map(record_seg2).collect(),
                        accuracy: accuracy(p.accuracy),
                    })
                    .collect(),
            })
            .collect(),
        unsupported: d.unsupported,
        stats: d.stats,
    })
}

/// The silhouettes of `def`'s curved faces placed by `p` and seen in `view`, on the calling
/// thread ([`k::silhouettes`]).
///
/// # Errors
/// The kernel's refusal: an invalid placement or view, a budget exceeded.
pub fn silhouettes(
    def: &Prepared,
    p: &Placement,
    view: &View,
    opts: &Options,
) -> Result<Vec<Silhouette>, HlrError> {
    silhouettes_on(def, p, view, opts, &Serial)
}

/// [`silhouettes`] on the threads `workers` runs ([`k::silhouettes_on`]).
///
/// # Errors
/// As [`silhouettes`].
pub fn silhouettes_on(
    def: &Prepared,
    p: &Placement,
    view: &View,
    opts: &Options,
    workers: &dyn Workers,
) -> Result<Vec<Silhouette>, HlrError> {
    k::silhouettes_on(def, &kernel_placement(p), &kernel_view(view), opts, workers).map(recorded)
}

/// [`silhouettes_on`] for face `face` alone, with the faces on its surface
/// ([`k::face_silhouettes_on`]).
///
/// # Errors
/// As [`silhouettes`].
pub fn face_silhouettes_on(
    def: &Prepared,
    face: usize,
    p: &Placement,
    view: &View,
    opts: &Options,
    workers: &dyn Workers,
) -> Result<Vec<Silhouette>, HlrError> {
    k::face_silhouettes_on(
        def,
        face,
        &kernel_placement(p),
        &kernel_view(view),
        opts,
        workers,
    )
    .map(recorded)
}

/// The kernel's silhouettes in the record's curves and segments.
fn recorded(silhouettes: Vec<k::Silhouette>) -> Vec<Silhouette> {
    silhouettes
        .into_iter()
        .map(|s| Silhouette {
            face: s.face,
            geometry: s.geometry.iter().map(record_seg2).collect(),
            accuracy: accuracy(s.accuracy),
            points: s.points,
            exact: s.spline.map(|sp| {
                let polynomial = sp.homogeneous.iter().all(|h| h[3] == 1.);
                let curve = if polynomial {
                    Curve::Spline {
                        knots: sp.knots,
                        points: sp.homogeneous.iter().map(|h| [h[0], h[1], h[2]]).collect(),
                    }
                } else {
                    Curve::RationalSpline {
                        knots: sp.knots,
                        homogeneous: sp.homogeneous,
                    }
                };
                (curve, sp.range, sp.ends.map(Vec3::from))
            }),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::math::det;
    use solidcore_record::brep::Curve;

    #[test]
    fn procedural_and_placed_records_are_not_supported_yet() {
        let o = Options::default();
        // A cylinder side stored as a placed revolution of its seam line, under a placement
        // that is not rigid.
        let (mut placed, _) = crate::body::make_cylinder([0.; 3], 4., 10.)
            .unwrap()
            .to_record()
            .unwrap();
        let side = placed
            .faces
            .iter_mut()
            .find(|f| matches!(f.surface, Surface::Cylinder { .. }))
            .unwrap();
        let profile = Box::new(Curve::Line {
            start: [2., 0., 0.],
            end: [2., 0., 10.],
        });
        let matrix = [
            [2., 0., 0., 0.],
            [0., 2., 0., 0.],
            [0., 0., 1., 0.],
            [0., 0., 0., 1.],
        ];
        side.surface = Surface::PlacedRevolution {
            profile,
            origin: [0.; 3],
            axis: [0., 0., 1.],
            matrix,
            forward: true,
        };
        assert!(matches!(
            prepare(&placed, &o),
            Err(HlrError::Unsupported("placed revolution surface"))
        ));
        // A box edge stored as the meeting of the planes y = 0 and z = 0, traced from a leader.
        let (mut traced, _) = crate::body::make_box([0.; 3], [1.; 3])
            .unwrap()
            .to_record()
            .unwrap();
        let on_x = |p: &[f64; 3]| p[1] == 0. && p[2] == 0.;
        let edge = traced
            .edges
            .iter_mut()
            .find(|e| matches!(&e.curve, Curve::Line { start, end } if on_x(start) && on_x(end)))
            .unwrap();
        let y0 = Box::new(Surface::Plane {
            origin: [0.; 3],
            u_axis: [1., 0., 0.],
            v_axis: [0., 0., 1.],
        });
        let z0 = Box::new(Surface::Plane {
            origin: [0.; 3],
            u_axis: [1., 0., 0.],
            v_axis: [0., 1., 0.],
        });
        let leader = Box::new(Curve::Polyline {
            points: vec![[0.; 3], [1., 0., 0.]],
        });
        edge.curve = Curve::SurfaceIntersection {
            surfaces: [y0, z0],
            leader,
            tolerance: 1e-6,
        };
        // No NURBS form to follow: a traced edge is drawn from its leader.
        edge.nurbs = None;
        assert!(matches!(
            prepare(&traced, &o),
            Err(HlrError::Unsupported("surface intersection curve"))
        ));
    }

    /// A box of edge `size` with all twelve edges rounded at `r`, drawn along (-1, -2, -3) with
    /// tangent edges off, against its outline in closed form.
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn rounded_box_outline(size: f64, r: f64) {
        use crate::blend::{blend, Blend, Corners};
        use solidcore_record::Vec2;
        use std::f64::consts::PI;

        // 6 planes, 12 rounds and 8 ball corners, each corner a patch on the sphere of radius r
        // about a corner of the inner box, of edge size - 2r.
        let b = crate::body::make_box([0.; 3], [size; 3]).unwrap();
        let all: Vec<usize> = (0..12).collect();
        blend(&b, Blend::Round, &all, &[r; 12], &[], Corners::Filled).unwrap();
        let (rec, _) = b.to_record().unwrap();
        let balls = rec
            .faces
            .iter()
            .filter(|f| matches!(f.surface, Surface::BallPatch { .. }))
            .count();
        assert_eq!((rec.faces.len(), rec.edges.len(), balls), (26, 48, 8));

        let opts = Options {
            tangent_edges: false,
            ..Options::default()
        };
        let def = prepare(&rec, &opts).unwrap();
        let surfaces: Vec<(&str, usize)> = def
            .report
            .surfaces
            .iter()
            .map(|(k, n)| (k.as_str(), *n))
            .collect();
        assert_eq!(surfaces, [("cylinder", 12), ("plane", 6), ("sphere", 8)]);
        assert!(def.report.freeform_faces.is_empty());
        assert_eq!(def.report.tangent_edges, 48);
        // Boundaries are trimmed in chords: 256 to each quarter circle of radius r, which sag
        // about 5e-6 r.
        let chord = def.report.max_trim_chord;
        assert!(chord > 0. && chord <= 5e-5 * r, "trim chord {chord}");

        // Seen along d = (-1, -2, -3) the convex body's outline is the inner box's outline, a
        // hexagon whose sides are its edges seen along d, each edge e of length s = size - 2r
        // drawn s sqrt(1 - (e . d)^2) long, twice each, grown by the circle of radius r: the
        // hexagon's six sides as lines from the rounds, at r from them, and the circle's whole
        // turn as arcs of radius r about its six corners from the ball corners. With tangent
        // edges off nothing else is drawn, and nothing is hidden.
        let view = View::new(Vec3::new(-1., -2., -3.), Vec3::new(0., 0., 1.)).unwrap();
        let scene = [Placement {
            body: 0,
            rotation: [
                Vec3::new(1., 0., 0.),
                Vec3::new(0., 1., 0.),
                Vec3::new(0., 0., 1.),
            ],
            translation: Vec3::new(0., 0., 0.),
        }];
        let d = hidden_lines(&[def], &scene, &view, &opts, &|| false).unwrap();
        assert!(d.unsupported.is_empty());
        let s = size - 2. * r;
        let corners: Vec<Vec2> = (0..8)
            .map(|i| {
                let at = |bit: usize| if i & bit == 0 { r } else { r + s };
                let [x, y] = view.screen(Vec3::new(at(1), at(2), at(4)));
                Vec2 { x, y }
            })
            .collect();
        // The corners lie on their labels' spheres and the rounds on theirs: a radius, a
        // position or a length is off by rounding only, far within a micrometre.
        let near = |x: f64, y: f64| (x - y).abs() <= 1e-6;
        let dist = |p: Vec2, q: Vec2| det::hypot(q.x - p.x, q.y - p.y);
        // Distance from p to the segment from a to b.
        let to_segment = |p: Vec2, a: Vec2, b: Vec2| {
            let (ux, uy) = (b.x - a.x, b.y - a.y);
            let t = (((p.x - a.x) * ux + (p.y - a.y) * uy) / (ux * ux + uy * uy)).clamp(0., 1.);
            dist(
                p,
                Vec2 {
                    x: a.x + t * ux,
                    y: a.y + t * uy,
                },
            )
        };
        let on_a_side = |p: Vec2, q: Vec2| {
            corners.iter().any(|a| {
                corners.iter().any(|b| {
                    dist(*a, *b) > 0.
                        && near(to_segment(p, *a, *b), r)
                        && near(to_segment(q, *a, *b), r)
                })
            })
        };
        let mut centres: Vec<usize> = Vec::new();
        let mut centre = |o: Vec2| {
            let at = corners.iter().position(|c| near(dist(*c, o), 0.));
            assert!(at.is_some(), "arc about {o:?}, no corner of the inner box");
            centres.extend(at);
        };
        let (mut lines, mut arcs) = (0., 0.);
        // The outline lines' length with the undecided pieces at their ends (covered, below).
        let mut whole_lines = 0.;
        for l in &d.lines {
            assert!(
                matches!(l.source, Source::Silhouette { .. }),
                "{:?}",
                l.source
            );
            for p in &l.pieces {
                for seg in &p.geometry {
                    if let Seg2::Line { a, b } = *seg {
                        whole_lines += dist(a, b);
                    }
                }
            }
            for p in l.pieces.iter().filter(|p| !p.covered) {
                assert_eq!(p.visibility, Visibility::Visible);
                assert_eq!(p.accuracy, CurveAccuracy::Analytic);
                for seg in &p.geometry {
                    match *seg {
                        Seg2::Line { a, b } => {
                            assert!(on_a_side(a, b), "{seg:?} on no side of the hexagon");
                            lines += dist(a, b);
                        }
                        Seg2::Arc {
                            center,
                            radius,
                            sweep,
                            ..
                        } => {
                            assert!(near(radius, r), "arc radius {radius}");
                            centre(center);
                            arcs += radius * sweep.abs();
                        }
                        // A circular arc as a rational quadratic: its legs to the apex are equal,
                        // its weight is the cosine of half its sweep, a leg is r tan(sweep/2),
                        // and its centre lies past the chord's middle from the apex, as far from
                        // the apex as sqrt(r^2 + leg^2).
                        Seg2::Conic { a, apex, b, w } => {
                            let leg = dist(a, apex);
                            assert!(near(leg, dist(b, apex)), "{seg:?}");
                            // A piece that is a point (where the outline crosses a tangent
                            // edge) has no sweep and draws nothing.
                            if near(leg, 0.) {
                                continue;
                            }
                            let half = det::acos(w);
                            let radius = leg / det::tan(half);
                            assert!(near(dist(a, b), 2. * radius * det::sin(half)), "{seg:?}");
                            assert!(near(radius, r), "conic radius {radius}");
                            let m = Vec2 {
                                x: 0.5 * (a.x + b.x),
                                y: 0.5 * (a.y + b.y),
                            };
                            let k = det::hypot(radius, leg) / dist(m, apex);
                            centre(Vec2 {
                                x: apex.x + k * (m.x - apex.x),
                                y: apex.y + k * (m.y - apex.y),
                            });
                            arcs += 2. * half * radius;
                        }
                        ref other => panic!("outline piece {other:?}"),
                    }
                }
            }
        }
        // The arcs turn about the hexagon's six corners, the projections of the inner box's
        // corners off the axis of sight.
        centres.sort_unstable();
        centres.dedup();
        assert_eq!(centres.len(), 6, "arcs about corners {centres:?}");
        let sines = [13f64 / 14., 10. / 14., 5. / 14.].map(f64::sqrt);
        let hexagon = 2. * s * sines.iter().sum::<f64>();
        // The rounds' outline lines run the hexagon's sides whole: with the pieces at their ends
        // (MEASURED at size 1000: 1.1e-11 short with rounds built in closed form, exact
        // cylinders; 4.1e-8 short with the fillet sessions' rounds).
        assert!(
            near(whole_lines, hexagon),
            "lines {whole_lines} with their ends, hexagon {hexagon}"
        );
        // Each of the six lines ends on a ball corner tangent to its round, and where a ray
        // along the view from the line hits that corner's face within its boundary band (twice
        // its trims' sag plus 1e-7 of its box's diagonal, r sqrt 3: `hlr`'s classify) the
        // piece is undecided and drawn covered. Near a tangent junction that holds up to about
        // the band's width along the line (ARGUED: the ray grazes both faces there), so each of
        // the 12 ends may leave out up to that much (MEASURED: 7e-8 to 3e-7 per end at size
        // 1000, r 1).
        let ends = 12. * (2. * chord + 1e-7 * 3f64.sqrt() * r);
        assert!(
            lines <= hexagon + 1e-6 && lines >= hexagon - ends - 1e-6,
            "lines {lines}, hexagon {hexagon}, ends up to {ends}"
        );
        // A face is closed to its trim's chords: a silhouette runs on to within twice their sag
        // (plus 1e-9 of the face's size, at most 4r) of them, and they lie within one sag of the
        // boundary. The rounds' outlines end exactly, at the ends of their charts; a corner's
        // runs on along its sphere, past the boundary to the round along axis i, a great circle
        // square to i, which it crosses at the angle between the planes square to d and to i,
        // whose sine is sqrt(1 - d_i^2). Each axis's two outline lines end at four such
        // crossings.
        let slack = 3. * chord + 1e-9 * (1. + 4. * r);
        let past = 4. * slack * sines.iter().map(|s| 1. / s).sum::<f64>();
        let circle = 2. * PI * r;
        assert!(
            arcs >= circle - 1e-6 && arcs <= circle + past + 1e-6,
            "arcs {arcs}, circle {circle}, past it at most {past}"
        );
    }

    #[test]
    fn a_box_with_rounded_corners_is_drawn_with_its_ball_corners_as_spheres() {
        rounded_box_outline(10., 2.);
        // A small round on a large body: the corners lie on their labels' spheres, which a fit
        // to samples of patches this far from the body's centre would not find.
        rounded_box_outline(1000., 1.);
    }

    /// The index of the edge of `b` through `p` and of its vertex at `q`, in the lists the blend
    /// operations read.
    #[allow(clippy::disallowed_methods)] // test helper finding its inputs, not ops geometry
    fn edge_and_vertex(b: &crate::Body, p: [f64; 3], q: [f64; 3]) -> (usize, usize) {
        use solidcore::geom::vector3d::Point3;
        use solidcore::query::api_queries::{edge_closest_point, vertex_get_point};

        let k = solidcore::kernel::Kernel::default();
        let body = b.lock();
        let (p, q) = (Point3::new(p[0], p[1], p[2]), Point3::new(q[0], q[1], q[2]));
        let edge = body
            .edge_list()
            .iter()
            .position(|&e| {
                edge_closest_point(&k, &body, e, p).is_ok_and(|c| c.closest.distance < 1e-9)
            })
            .unwrap();
        let vertex = body
            .vertex_list()
            .iter()
            .position(|&v| vertex_get_point(&body, v).is_ok_and(|x| x.distance(q) < 1e-9))
            .unwrap_or(usize::MAX);
        (edge, vertex)
    }

    /// `b`'s record and its one blend face.
    fn one_blend(b: &crate::Body) -> (Brep, usize) {
        let (rec, _) = b.to_record().unwrap();
        let faces: Vec<usize> = (0..rec.faces.len())
            .filter(|&i| matches!(rec.faces[i].surface, Surface::Blend { .. }))
            .collect();
        assert_eq!(faces.len(), 1, "one round");
        (rec, faces[0])
    }

    /// The 10 x 20 x 30 block at the origin with its edge x = 10, z = 30 rounded from radius 2 at
    /// y = 0 to 5 at y = 20 (`tests/blend.rs`): a procedural blend.
    fn variable_round() -> (Brep, usize) {
        crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
            .unwrap();
        let b = crate::body::make_box([0.; 3], [10., 20., 30.]).unwrap();
        let (edge, start) = edge_and_vertex(&b, [10., 10., 30.], [10., 0., 30.]);
        crate::blend::fillet_variable(&b, edge, start, 1, &[0., 0., 1., 1.], &[2., 5.]).unwrap();
        one_blend(&b)
    }

    /// The certified bound of face `face`'s net from its definition, as `face_surface` rebuilds
    /// and certifies it; it is the bound the record states.
    fn certified_bound(rec: &Brep, face: usize) -> f64 {
        use solidcore_record::brep::blend::BlendDefinition;
        let crate::face_surface::Exact::Blend { bound } =
            *crate::face_surface::FaceSurface::of(rec, face)
                .unwrap()
                .exact()
        else {
            panic!("face {face} is not a procedural blend");
        };
        let Surface::Blend { definition } = &rec.faces[face].surface else {
            panic!("face {face} is not a blend");
        };
        let BlendDefinition::Procedural(d) = definition.as_ref() else {
            panic!("face {face} is not a procedural blend");
        };
        assert_eq!(
            bound, d.bound,
            "the bound certified again is the one stated"
        );
        bound
    }

    /// A variable round between two planes at right angles has a cone for its net (its radius
    /// grows linearly along a straight edge), which hidden lines recognise and draw as that cone.
    /// The round itself is its definition, within the net's certified bound ε of it (3e-6
    /// here): seen across the round, its outline stands for the round within ε, bounded, not
    /// analytic, alone and in a drawing.
    #[test]
    fn a_variable_rounds_outline_is_bounded_by_its_nets_certified_distance() {
        let (rec, face) = variable_round();
        let eps = certified_bound(&rec, face);
        assert!(eps > 0. && eps.is_finite(), "ε {eps}");
        let opts = Options::default();
        let def = prepare(&rec, &opts).unwrap();
        assert_eq!(def.report.surfaces.get("cone"), Some(&1));
        let view = View::new(Vec3::new(1., 0.2, -1.), Vec3::new(0., 0., 1.)).unwrap();
        let p = Placement {
            body: 0,
            rotation: [
                Vec3::new(1., 0., 0.),
                Vec3::new(0., 1., 0.),
                Vec3::new(0., 0., 1.),
            ],
            translation: Vec3::new(0., 0., 0.),
        };
        let bounded = CurveAccuracy::Bounded {
            max_deviation_mm: eps,
        };
        let alone: Vec<CurveAccuracy> = silhouettes(&def, &p, &view, &opts)
            .unwrap()
            .into_iter()
            .filter(|s| s.face == face)
            .map(|s| s.accuracy)
            .collect();
        assert!(!alone.is_empty(), "the round has an outline in this view");
        assert!(alone.iter().all(|a| *a == bounded), "{alone:?}");
        let d = hidden_lines(&[def], &[p], &view, &opts, &|| false).unwrap();
        let drawn: Vec<CurveAccuracy> = d
            .lines
            .iter()
            .filter(|l| l.source == Source::Silhouette { face })
            .flat_map(|l| l.pieces.iter().map(|p| p.accuracy))
            .collect();
        assert!(!drawn.is_empty(), "the round's outline is drawn");
        assert!(drawn.iter().all(|a| *a == bounded), "{drawn:?}");
    }

    /// A variable round's record with its net damaged, a middle control point moved 0.5 along
    /// x: its definition no longer certifies the net, so loading the record refuses the face
    /// (`face_surface`'s `DefinitionNotCertified`, as the kernel's own load), and hidden lines
    /// refuse it as an invalid record instead of drawing the damaged net as the round.
    #[test]
    fn a_blend_face_whose_net_its_definition_does_not_certify_is_refused() {
        let (mut rec, face) = variable_round();
        match rec.faces[face].nurbs.as_deref_mut().unwrap() {
            Surface::Spline { points, .. } => {
                let row = points.len() / 2;
                let col = points[row].len() / 2;
                points[row][col][0] += 0.5;
            }
            Surface::RationalSpline { homogeneous, .. } => {
                let row = homogeneous.len() / 2;
                let col = homogeneous[row].len() / 2;
                let h = &mut homogeneous[row][col];
                h[0] += 0.5 * h[3];
            }
            other => panic!("a blend's net is a NURBS surface: {other:?}"),
        }
        assert!(matches!(
            crate::face_surface::FaceSurface::of(&rec, face),
            Err(crate::Error::DefinitionNotCertified { .. })
        ));
        assert!(matches!(
            prepare(&rec, &Options::default()),
            Err(HlrError::Invalid(
                "a blend face whose net its definition does not certify"
            ))
        ));
    }

    /// A blend whose definition names a support side of 0.5, which the record's structure
    /// passes and the kernel's definition refuses (a side is +1 or -1): refused as an invalid
    /// record, naming why, as loading it into the kernel refuses it.
    #[test]
    fn a_blend_face_whose_definition_does_not_rebuild_is_refused() {
        use solidcore_record::brep::blend::BlendDefinition;
        let (mut rec, face) = variable_round();
        let Surface::Blend { definition } = &mut rec.faces[face].surface else {
            panic!("face {face} is a blend");
        };
        let BlendDefinition::Procedural(d) = definition.as_mut() else {
            panic!("face {face} is a procedural blend");
        };
        d.sides[0] = 0.5;
        crate::record_check::validate(&rec).unwrap();
        assert!(crate::face_surface::FaceSurface::of(&rec, face).is_err());
        assert!(matches!(
            prepare(&rec, &Options::default()),
            Err(HlrError::Invalid(
                "a blend face whose definition the kernel does not rebuild"
            ))
        ));
    }

    /// Preparing polls the caller's cancel before it rebuilds any blend's definition.
    #[test]
    fn preparing_a_blend_is_cancelled_before_its_definition_is_rebuilt() {
        let (rec, _) = variable_round();
        let calls = std::cell::Cell::new(0);
        let cancel = || {
            calls.set(calls.get() + 1);
            true
        };
        assert!(matches!(
            prepare_cancellable(&rec, &Options::default(), &cancel),
            Err(HlrError::Cancelled)
        ));
        assert_eq!(calls.get(), 1);
    }

    /// What a face is reaches the kernel: a procedural blend's face with its certified bound
    /// ([`certified_bound`]), the round of a bore's rim (an exact round, its torus) and every
    /// other face with 0.
    #[test]
    fn blend_faces_reach_the_kernel_with_their_certified_bound() {
        let (rec, face) = variable_round();
        let eps = certified_bound(&rec, face);
        let body = kernel_body(&rec, &|| false).unwrap();
        for (i, f) in body.faces.iter().enumerate() {
            assert_eq!(f.bound, if i == face { eps } else { 0. }, "face {i}");
        }

        let plate = crate::body::make_box([0.; 3], [30., 30., 10.]).unwrap();
        let bore = crate::body::make_cylinder([15., 15., 0.], 5., 10.).unwrap();
        let b = crate::boolean::boolean(plate, bore, crate::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let (rim, _) = edge_and_vertex(&b, [20., 15., 10.], [0.; 3]);
        crate::blend::blend(
            &b,
            crate::blend::Blend::Round,
            &[rim],
            &[0.3],
            &[],
            crate::blend::Corners::Filled,
        )
        .unwrap();
        let (rec, face) = one_blend(&b);
        assert!(matches!(
            crate::face_surface::FaceSurface::of(&rec, face)
                .unwrap()
                .exact(),
            crate::face_surface::Exact::Torus { .. }
        ));
        let body = kernel_body(&rec, &|| false).unwrap();
        assert!(body.faces.iter().all(|f| f.bound == 0.));
    }

    /// The lengths drawn seen, hidden and undecided of `b` along `d`, freeform faces included,
    /// pieces another line covers left out.
    #[allow(clippy::disallowed_methods)] // measures the drawing, not ops geometry
    fn drawn_along(b: &Brep, d: Vec3, up: Vec3) -> [f64; 3] {
        let options = Options {
            freeform: true,
            threads: 1,
            ..Options::default()
        };
        let scene = [Placement {
            body: 0,
            rotation: [Vec3::X, Vec3::Y, Vec3::Z],
            translation: Vec3::ZERO,
        }];
        let view = View::new(d, up).unwrap();
        let defs = [prepare(b, &options).unwrap()];
        let drawing = hidden_lines(&defs, &scene, &view, &options, &|| false).unwrap();
        let mut sum = [0.; 3];
        for p in drawing.lines.iter().flat_map(|l| &l.pieces) {
            let length: f64 = p
                .geometry
                .iter()
                .map(|s| {
                    let n = if matches!(s, Seg2::Line { .. }) {
                        1
                    } else {
                        512
                    };
                    let at = |i: u32| crate::prism::segment_point(s, f64::from(i) / f64::from(n));
                    (0..n)
                        .map(|i| (at(i), at(i + 1)))
                        .map(|(a, b)| det::hypot(b.x - a.x, b.y - a.y))
                        .sum::<f64>()
                })
                .sum();
            if !p.covered {
                sum[match p.visibility {
                    Visibility::Visible => 0,
                    Visibility::Hidden => 1,
                    Visibility::Uncertain => 2,
                }] += length;
            }
        }
        sum
    }

    /// An imported edge is a spline fitted to where its two faces meet, and lies up to its
    /// tolerance inside one of them. Seen from that face's side, the ray toward the viewer leaves
    /// the face's own surface that little further on, which hides nothing. A cone frustum with a
    /// flat, the hyperbola between them fitted by a cubic of 4 spans, 6.4e-3 mm inside the cone
    /// at most, seen from above and from behind the flat.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn an_edge_within_its_tolerance_inside_its_own_face_is_seen() {
        use crate::boolean::{boolean, BooleanOp};
        use std::f64::consts::PI;
        let (base, top, tall, flat) = (25.5106, 8.0086, 15.263, 15.1315);
        let cone = crate::body::make_cone([0.; 3], base, top, tall).unwrap();
        let size = [4. * base, 2. * base, 2. * tall];
        let beyond = crate::body::make_box([-2. * base, flat, -0.5 * tall], size).unwrap();
        let body = boolean(cone, beyond, BooleanOp::Subtract).unwrap().unwrap();
        let exact = body.to_record().unwrap().0;
        // The hyperbola's height over the flat's x, and its slope.
        let half = (base * base - flat * flat).sqrt();
        let fall = tall / (base - top);
        let height = |x: f64| (base - det::hypot(x, flat)) * fall;
        let slope = |x: f64| -x / det::hypot(x, flat) * fall;
        let on_flat = |v: &u32| {
            let p = exact.vertices[*v as usize].point;
            (p[1] - flat).abs() < 1e-6 && p[2].abs() < 1e-6
        };
        let edge = exact
            .edges
            .iter()
            .position(|e| !matches!(e.curve, Curve::Line { .. }) && e.vertices.iter().all(on_flat))
            .unwrap();
        let mut fitted = exact.clone();
        let e = &mut fitted.edges[edge];
        let from = half * exact.vertices[e.vertices[0] as usize].point[0].signum();
        let [t0, t1] = e.interval;
        let (mut points, mut knots) = (vec![[from, flat, height(from)]], vec![t0; 4]);
        for i in 0..4 {
            let x = |i: i32| from * (1. - 0.5 * f64::from(i));
            let (a, b, h) = (x(i), x(i + 1), -0.5 * from);
            points.push([a + h / 3., flat, height(a) + slope(a) * h / 3.]);
            points.push([b - h / 3., flat, height(b) - slope(b) * h / 3.]);
            points.push([b, flat, height(b)]);
            let end = t0 + (t1 - t0) * 0.25 * f64::from(i + 1);
            knots.extend(vec![end; if i == 3 { 4 } else { 3 }]);
        }
        e.curve = Curve::Spline { knots, points };
        e.nurbs = None;
        e.tolerance = 9.7e-3;
        // From above: the base's arc and the flat's chord (the hyperbola lies on it), and the top.
        let arc = base * (2. * PI - 2. * det::atan2(half, flat));
        let above = arc + 2. * half + 2. * PI * top;
        // From behind the flat: the frustum's outline, the hyperbola behind it hidden.
        let sides = 2. * det::hypot(base - top, tall);
        let front = 2. * base + 2. * top + sides;
        for body in [&exact, &fitted] {
            let [seen, hidden, unsure] = drawn_along(body, -Vec3::Z, Vec3::Y);
            assert!((seen - above).abs() < 1e-3, "{seen} of {above} seen");
            assert!(
                hidden + unsure < 1e-6,
                "{hidden} hidden, {unsure} undecided"
            );
            let [seen, hidden, unsure] = drawn_along(body, Vec3::Y, Vec3::Z);
            assert!((seen - front).abs() < 1e-3, "{seen} of {front} seen");
            assert!(hidden > 2. * half, "{hidden} hidden");
            assert!(unsure < 1e-6, "{unsure} undecided");
        }
    }

    /// The own face of an edge can wave: rise in front of it and come back down past the sight line
    /// at a small slope, all within the reach of the edge's tolerance. The edge is then hidden. The
    /// wall is z = x (1 - x) (p + q (1 - x)^2), 0.18 mm high in front of the edge at x = 0 and back
    /// at its height at x = 1, where its slope is p.
    #[test]
    #[allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
    fn an_edge_behind_a_wave_of_its_own_face_is_hidden() {
        use crate::sweep::{extrude, Curve as Side, DraftCorner};
        let (long, deep, wide): (f64, _, _) = (1.2952, 4.4584, 10.094);
        let (p, q) = (0.0163, 1.6885);
        // z = a[1] x + a[2] x^2 + a[3] x^3 + a[4] x^4 as a Bezier curve over 0..long.
        let a = [0., p + q, -(p + 3. * q), 3. * q, -q];
        let choose =
            |n: i32, k: i32| (0..k).fold(1., |c, i| c * f64::from(n - i) / f64::from(i + 1));
        let points: Vec<[f64; 4]> = (0..=4)
            .map(|j| {
                let z = (0_i32..)
                    .zip(a)
                    .take_while(|(i, _)| *i <= j)
                    .map(|(i, a)| choose(j, i) / choose(4, i) * a * det::powi(long, i))
                    .sum();
                [long * f64::from(j) / 4., 0., z, 1.]
            })
            .collect();
        let end = [long, 0., points[4][2]];
        let line = |start, end| Side::Line { start, end };
        let profile = [
            Side::Nurbs {
                degree: 4,
                points,
                knots: [[0.; 5], [1.; 5]].concat(),
            },
            line(end, [long, 0., -deep]),
            line([long, 0., -deep], [0., 0., -deep]),
            line([0., 0., -deep], [0.; 3]),
        ];
        let body = extrude(
            &profile,
            [0., 1., 0.],
            wide,
            0.,
            DraftCorner::default(),
            true,
        );
        let mut body = body.unwrap().to_record().unwrap().0;
        let at_edge = |v: &u32| {
            let p = body.vertices[*v as usize].point;
            p[0].abs() < 1e-9 && p[2].abs() < 1e-9
        };
        let edge = body
            .edges
            .iter()
            .position(|e| e.vertices.iter().all(at_edge));
        body.edges[edge.unwrap()].tolerance = 0.0176;
        let [_, hidden, unsure] = drawn_along(&body, -Vec3::X, Vec3::Z);
        assert!((hidden - wide).abs() < 1e-3, "{hidden} of {wide} hidden");
        assert!(unsure < 1e-6, "{unsure} undecided");
    }

    /// A deviation scales with the curve; an analytic curve stays analytic and a sampled zero
    /// stays sampled.
    #[test]
    fn accuracy_scales_with_the_curve() {
        assert_eq!(
            scaled(CurveAccuracy::Analytic, 0.5),
            CurveAccuracy::Analytic
        );
        assert_eq!(
            scaled(
                CurveAccuracy::Sampled {
                    max_sample_deviation_mm: 0.01
                },
                3.0
            ),
            CurveAccuracy::Sampled {
                max_sample_deviation_mm: 0.03
            }
        );
        assert_eq!(
            scaled(
                CurveAccuracy::Bounded {
                    max_deviation_mm: 0.01
                },
                2.0
            ),
            CurveAccuracy::Bounded {
                max_deviation_mm: 0.02
            }
        );
        assert_eq!(
            scaled(
                CurveAccuracy::Sampled {
                    max_sample_deviation_mm: 0.0
                },
                5.0
            ),
            CurveAccuracy::Sampled {
                max_sample_deviation_mm: 0.0
            }
        );
    }
}
