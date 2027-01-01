//! Exact orthographic hidden lines for placed portable B-rep bodies (Drawing W06a, #2455;
//! plan #860). Edges and face silhouettes are projected from their exact curves, split where
//! their projections cross, and each piece is classified by rays toward the viewer against the
//! trimmed faces. Every piece is visible, hidden or explicitly uncertain; nothing is guessed.
//!
//! Supported: planes, and cylinders, cones, spheres and tori whether stored as analytic records,
//! rigidly placed revolutions of lines and circles or spline patches (recognised to 1e-9 relative
//! and then trimmed and intersected in their own chart; a ball corner is its patch on its label's
//! sphere). Other spline and rigidly placed revolution faces are freeform:
//! unless [`Options::freeform`] is set they are listed in [`Drawing::unsupported`], their
//! silhouettes are not drawn and anything they could hide is reported uncertain.
//!
//! Work is done in a frame centred on the scene, so results do not drift for parts far from the
//! origin. Output curves are `Seg2` pieces in screen millimetres with the accuracy vocabulary of
//! [`crate::section`]. See `docs/drawing-hlr.md` for the contract and its measured limits.

// Moved from SolidCraft's `crates/geom/src/hlr` as it was, so the move reads line for line against
// it: the pedantic restyling these would ask for waits for a change of its own. A comparison that
// is not true takes the refusing branch, so a NaN is refused too.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::cast_lossless,
    clippy::single_match_else,
    clippy::manual_let_else,
    clippy::semicolon_if_nothing_returned,
    clippy::type_complexity,
    clippy::match_same_arms,
    clippy::items_after_statements,
    clippy::redundant_closure_for_method_calls,
    clippy::nonminimal_bool,
    clippy::option_if_let_else,
    clippy::map_unwrap_or,
    clippy::unnecessary_wraps,
    clippy::doc_markdown
)]

pub mod body;
pub(crate) mod curve;
mod silhouette;
pub(crate) mod spline;
pub(crate) mod surface;
mod trim;
pub(crate) mod vec;

use crate::math::det;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use serde::Serialize;

use vec::V3;

use crate::math::{Vec2, Vec3};
use crate::prism::profile::Seg2;
pub use body::Brep;
use curve::{as_circle, C3};
pub use silhouette::SilhouetteClip;
use surface::{Analytic, Hit, S3};
use trim::Trim;

/// Why hidden lines could not be drawn.
#[derive(Debug, thiserror::Error)]
pub enum HlrError {
    /// A kind of geometry or record hidden lines do not handle.
    #[error("not supported yet: {0}")]
    Unsupported(&'static str),
    /// A work budget of [`Options`] was exceeded.
    #[error("hidden lines: {0} budget exceeded")]
    Budget(&'static str),
    /// The caller cancelled.
    #[error("hidden lines: cancelled")]
    Cancelled,
    /// Malformed input: a view, a placement, a body.
    #[error("hidden lines: invalid {0}")]
    Invalid(&'static str),
    /// A worker thread failed (it panicked); no partial drawing is returned.
    #[error("hidden lines: internal error in {0}")]
    Internal(&'static str),
}

/// An orthographic view: `d` is the direction of sight; screen coordinates are `(p.x, p.y)`.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// The screen's x direction.
    pub x: Vec3,
    /// The screen's y direction.
    pub y: Vec3,
    /// The direction of sight.
    pub d: Vec3,
}

impl View {
    /// The view looking along `d` with `up` up the screen.
    ///
    /// # Errors
    /// [`HlrError::Invalid`] for a direction or an up of no direction, or parallel ones.
    pub fn new(d: Vec3, up: Vec3) -> Result<View, HlrError> {
        let d = d.normalized().ok_or(HlrError::Invalid("view direction"))?;
        let x = d
            .cross(up)
            .normalized()
            .ok_or(HlrError::Invalid("view up direction"))?;
        Ok(View {
            x,
            y: x.cross(d),
            d,
        })
    }
    /// `p` on the screen.
    pub fn screen(&self, p: Vec3) -> [f64; 2] {
        [p.dot(self.x), p.dot(self.y)]
    }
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

impl Placement {
    fn apply(&self, p: Vec3) -> Vec3 {
        let [a, b, c] = self.rotation;
        a * p.x + b * p.y + c * p.z + self.translation
    }
    fn world_dir(&self, v: Vec3) -> Vec3 {
        let [a, b, c] = self.rotation;
        a * v.x + b * v.y + c * v.z
    }
    fn local_dir(&self, v: Vec3) -> Vec3 {
        let [a, b, c] = self.rotation;
        Vec3::new(a.dot(v), b.dot(v), c.dot(v))
    }
    fn local(&self, p: Vec3) -> Vec3 {
        self.local_dir(p - self.translation)
    }
    fn rigid(&self) -> bool {
        let [a, b, c] = self.rotation;
        [a, b, c]
            .iter()
            .all(|v| v.is_finite() && (v.len() - 1.).abs() < 1e-9)
            && a.dot(b).abs() < 1e-9
            && a.dot(c).abs() < 1e-9
            && b.dot(c).abs() < 1e-9
            && (a.cross(b).dot(c) - 1.).abs() < 1e-9
            && self.translation.is_finite()
    }
}

/// What an edge is between its faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    /// Between two faces that meet at an angle.
    Sharp,
    /// Between two faces that meet tangentially (or lie on one surface).
    Tangent,
    /// Used twice by one face, or between two faces of one analytic surface (a patch boundary).
    Seam,
}

struct EdgeData {
    curve: C3,
    acc: CurveAccuracy,
    faces: Vec<usize>,
    /// The record edge's [`body::Edge::tolerance`].
    tolerance: f64,
    kind: EdgeKind,
    /// The part of the curve to draw, when limited. Empty means fully omitted.
    ranges: Option<Vec<[f64; 2]>>,
}

struct FaceData {
    surface: S3,
    analytic: Analytic,
    /// Faces of this body on the same quadric or torus (patches of one surface), itself included.
    group: Vec<usize>,
    /// Shared with what was prepared of the body before ([`prepare_face`]).
    trim: Arc<Trim>,
    lo: Vec3,
    hi: Vec3,
    /// Neither a plane nor a recognised quadric or torus.
    freeform: bool,
    /// The record face's [`body::Face::bound`]: how far `surface` may lie from the face's
    /// definition.
    bound: f64,
}

/// A body prepared once and shared by all of its placements.
pub struct Prepared {
    edges: Vec<EdgeData>,
    faces: Vec<FaceData>,
    silhouette_clips: Vec<SilhouetteClip>,
    /// The body's records are kept moved by `-offset` (to its own centre), so its coordinates
    /// stay small wherever it was modelled; placements add it back.
    offset: Vec3,
    lo: Vec3,
    hi: Vec3,
    /// Every edge is used twice by the faces (a seam twice by its one face) and there is one:
    /// the faces bound a solid, so a ray that runs inside it leaves it again through them.
    closed: bool,
    /// What preparing found.
    pub report: PrepareReport,
}

impl Prepared {
    /// An estimate of the heap the prepared body holds: what keeping it costs. It counts each
    /// face's trim (its boundaries, sampled per face whatever the face's size, usually the most)
    /// and surface (a spline patch's net and sample grid), and each edge's curve (a spline's
    /// control points and pieces).
    pub fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        let faces = self
            .faces
            .iter()
            .map(|f| {
                size_of::<FaceData>()
                    + f.trim.heap_bytes()
                    + f.surface.heap_bytes()
                    + f.group.capacity() * size_of::<usize>()
            })
            .fold(0usize, usize::saturating_add);
        let edges = self
            .edges
            .iter()
            .map(|e| {
                size_of::<EdgeData>()
                    + e.curve.heap_bytes()
                    + e.faces.capacity() * size_of::<usize>()
                    + e.ranges
                        .as_ref()
                        .map_or(0, |r| r.capacity() * size_of::<[f64; 2]>())
            })
            .fold(0usize, usize::saturating_add);
        let clips = self
            .silhouette_clips
            .iter()
            .map(SilhouetteClip::heap_bytes)
            .fold(0usize, usize::saturating_add);
        faces.saturating_add(edges).saturating_add(clips)
    }

    /// Whether the trim of `face` was built: of every face after [`prepare`], of those
    /// asked for after [`prepare_face`].
    #[must_use]
    pub fn prepared_face(&self, face: usize) -> bool {
        self.faces.get(face).is_some_and(|f| !f.trim.is_left_out())
    }

    /// Leave the named record edges out of the drawing. Their surfaces still trim and occlude
    /// other lines. An omitted edge does not cover any coincident line.
    pub fn omit_edges(&mut self, edges: impl IntoIterator<Item = usize>) {
        for i in edges {
            if let Some(edge) = self.edges.get_mut(i) {
                edge.ranges = Some(Vec::new());
            }
        }
    }

    /// Omit the portions of straight silhouettes that lie in the supplied coplanar strips.
    /// These portions do not take part in projected crossings, visibility or coincidence.
    pub fn clip_silhouettes(&mut self, clips: impl IntoIterator<Item = SilhouetteClip>) {
        self.silhouette_clips
            .extend(clips.into_iter().map(|mut clip| {
                clip.origin -= self.offset;
                clip
            }));
    }

    /// Draw only the sorted, disjoint intervals of a straight edge. Each is measured from
    /// zero at the edge's start to one at its end. Other curves and invalid ranges are rejected.
    /// The omitted spans do not cover coincident lines, and the adjacent faces still occlude.
    pub fn restrict_line_edge(&mut self, index: usize, ranges: &[[f64; 2]]) -> bool {
        let Some(edge) = self.edges.get_mut(index) else {
            return false;
        };
        if !matches!(edge.curve, C3::Line { .. })
            || ranges.len() > MAX_ITEMS
            || !ranges
                .iter()
                .all(|&[lo, hi]| 0.0 <= lo && lo < hi && hi <= 1.0)
            || !ranges
                .windows(2)
                .all(|pair| matches!(pair, [[_, end], [start, _]] if end <= start))
        {
            return false;
        }
        edge.ranges = Some(ranges.to_vec());
        true
    }
}

/// What [`prepare`] found in a body.
#[derive(Clone, Debug, Default, Serialize)]
pub struct PrepareReport {
    /// Its faces.
    pub faces: usize,
    /// Its edges.
    pub edges: usize,
    /// Face counts by recognised surface: plane, cylinder, cone, sphere, torus, other.
    pub surfaces: std::collections::BTreeMap<String, usize>,
    /// Edge counts by record kind and recognition, e.g. `rational_spline/circle`.
    pub curves: std::collections::BTreeMap<String, usize>,
    /// Edges between faces that meet tangentially.
    pub tangent_edges: usize,
    /// Seam edges.
    pub seam_edges: usize,
    /// Faces whose trim could not be classified, with the reason.
    pub unsupported_trims: Vec<(usize, String)>,
    /// Largest distance between a boundary curve and the chords used for trimming (mm).
    pub max_trim_chord: f64,
    /// Faces outside the supported subset (see [`Options::freeform`]).
    pub freeform_faces: Vec<usize>,
}

/// Whether two recognised surfaces are the same quadric or torus (planes never: coplanar
/// faces of a split are real edges in the record, and are drawn).
fn same_analytic(a: &Analytic, b: &Analytic, tol: f64) -> bool {
    let close = |x: Vec3, y: Vec3, scale: f64| x.dist(y) <= tol * (1. + scale);
    let on_axis =
        |p: Vec3, q: Vec3, a: Vec3, scale: f64| (q - p).cross(a).len() <= tol * (1. + scale);
    match (a, b) {
        (Analytic::Cylinder { p, a, r }, Analytic::Cylinder { p: q, a: b, r: s }) => {
            (r - s).abs() <= tol * r && a.cross(*b).len() <= tol && on_axis(*p, *q, *a, *r)
        }
        (
            Analytic::Cone { apex, a, half },
            Analytic::Cone {
                apex: b_apex,
                a: b,
                half: h,
            },
        ) => {
            // The axes by their angle, as for cylinders and tori (a dot product would compare
            // its square).
            (half - h).abs() <= tol
                && a.cross(*b).len() <= tol
                && a.dot(*b) > 0.
                && close(*apex, *b_apex, apex.len())
        }
        (Analytic::Sphere { c, r }, Analytic::Sphere { c: d, r: s }) => {
            (r - s).abs() <= tol * r && close(*c, *d, *r)
        }
        (
            Analytic::Torus { c, a, major, minor },
            Analytic::Torus {
                c: d,
                a: b,
                major: m,
                minor: n,
            },
        ) => {
            (major - m).abs() <= tol * major
                && (minor - n).abs() <= tol * major
                && a.cross(*b).len() <= tol
                && close(*c, *d, *major)
        }
        _ => false,
    }
}

fn analytic_name(a: &Analytic) -> &'static str {
    match a {
        Analytic::Plane => "plane",
        Analytic::Cylinder { .. } => "cylinder",
        Analytic::Cone { .. } => "cone",
        Analytic::Sphere { .. } => "sphere",
        Analytic::Torus { .. } => "torus",
        Analytic::Other => "other",
    }
}

/// The body prepared for drawing ([`prepare_cancellable`], never cancelled).
///
/// # Errors
/// See [`prepare_cancellable`].
pub fn prepare(b: &Brep, opts: &Options) -> Result<Prepared, HlrError> {
    prepare_cancellable(b, opts, &|| false)
}

/// [`prepare`], polling `cancel` between edges, faces and surface comparisons; when it returns
/// true the call ends with `HlrError::Cancelled`.
pub fn prepare_cancellable(
    b: &Brep,
    opts: &Options,
    cancel: &dyn Fn() -> bool,
) -> Result<Prepared, HlrError> {
    prepare_until(b, opts, cancel, false, None)?.ok_or(HlrError::Invalid("freeform face"))
}

/// The body prepared for the silhouettes of `face` alone ([`silhouettes`]), which are those of
/// the whole body prepared ([`prepare`]), to the bit. Only the trims of the face and of the faces
/// on its surface, which share its silhouettes, are built: most of the work of preparing a body.
/// Of the other faces each edge is walked once, for their boxes. `prior` is what was prepared of
/// the same body with the same options before; the trims it holds are shared, not built again.
/// One with other faces or at another place is not used.
///
/// The other faces keep their boxes and count in [`PrepareReport::max_trim_chord`], but have no
/// silhouettes ([`Prepared::prepared_face`]). They are not in
/// [`PrepareReport::unsupported_trims`], as they were not tried. The result is not for
/// [`hidden_lines`], which would list them in [`Drawing::unsupported`] and report what they could
/// hide as uncertain.
///
/// # Errors
/// As [`prepare`], or a `face` the body does not have.
pub fn prepare_face(
    b: &Brep,
    face: usize,
    prior: Option<&Prepared>,
    opts: &Options,
) -> Result<Prepared, HlrError> {
    prepare_until(b, opts, &|| false, false, Some((face, prior)))?
        .ok_or(HlrError::Invalid("freeform face"))
}

/// [`prepare_cancellable`], or `None` when `opts` leaves freeform faces out and the body has
/// one, found before trimming any face: seconds for a thread's helical faces (#21190).
///
/// # Errors
/// See [`prepare_cancellable`].
pub fn prepare_unless_freeform(
    b: &Brep,
    opts: &Options,
    cancel: &dyn Fn() -> bool,
) -> Result<Option<Prepared>, HlrError> {
    prepare_until(b, opts, cancel, !opts.freeform, None)
}

/// Whether the face on `s` meets itself at an angle along its seam `c`: at a quarter, the
/// middle and three quarters of the seam, the point's two (u, v) on opposite ends of the chart's
/// domain, and the chart's normals there, which are one-sided at the domain's ends. The seam is
/// a crease when at one of them the normals are more than 1e-4 rad apart. Anything that does
/// not evaluate (a point not on the chart, a chart without ends there, as a plane's or a full
/// turn's) says it is not, so the seam stays one, as it was.
fn seam_is_a_crease(s: &S3, c: &C3) -> bool {
    let dom = s.domain();
    if !dom.iter().flatten().all(|x| x.is_finite()) {
        return false;
    }
    let [t0, t1] = c.domain();
    [0.25, 0.5, 0.75].iter().any(|k| {
        let m = c.at(t0 + (t1 - t0) * k);
        let Some(uv) = s.inverse(m, None) else {
            return false;
        };
        // The other end of the domain in the direction the point is at an end of.
        let other = (0..2).find_map(|i| {
            let [lo, hi] = vec::at(dom, i);
            let at = vec::at(uv, i);
            let near = 1e-6 * (hi - lo);
            let mut o = uv;
            if (at - lo).abs() <= near {
                vec::set(&mut o, i, hi);
            } else if (hi - at).abs() <= near {
                vec::set(&mut o, i, lo);
            } else {
                return None;
            }
            (vec::at(s.periods(), i).is_none()).then_some((i, o))
        });
        let Some((i, other)) = other else {
            return false;
        };
        let size = 1e-6 * (1. + m.len());
        let on = |uv: [f64; 2]| (s.point(uv) - m).len() <= size;
        // The same other coordinate, or, where the two ends are parametrised differently, the
        // point found from it on that end.
        let other = if on(other) {
            other
        } else {
            match s.inverse(m, Some(other)) {
                Some(q)
                    if (vec::at(q, i) - vec::at(other, i)).abs()
                        <= 1e-6 * (1. + vec::at(other, i).abs()) =>
                {
                    q
                }
                _ => return false,
            }
        };
        if !(on(uv) && on(other)) {
            return false;
        }
        // The chart's normals at the domain's ends are one-sided differences, which tilt by
        // about 2e-6 rad on a curved wall: a crease is an angle well past that, 1e-4 rad
        // (0.006°), which no drawing would show as a corner anyway.
        s.normal(uv)
            .zip(s.normal(other))
            .is_some_and(|(a, b)| a.cross(b).len() >= 1e-4 || a.dot(b) < 0.)
    })
}

/// The faces whose boundaries the silhouettes of `face` depend on: itself and every face on its
/// surface. Through any number of `groups`: the surfaces of one group agree only to a tolerance,
/// so a face of the group can have others in its own.
fn asked_faces(face: usize, groups: &[Vec<usize>]) -> Vec<bool> {
    let mut asked: Vec<bool> = (0..groups.len()).map(|i| i == face).collect();
    loop {
        let mut grew = false;
        for group in groups {
            if !group.iter().any(|j| asked.get(*j) == Some(&true)) {
                continue;
            }
            for j in group {
                if let Some(a) = asked.get_mut(*j) {
                    grew |= !std::mem::replace(a, true);
                }
            }
        }
        if !grew {
            return asked;
        }
    }
}

/// [`prepare_cancellable`], or `None` before the trims when `stop_at_freeform` and a face is
/// freeform. With `only`, a face and what was prepared before: [`prepare_face`].
fn prepare_until(
    b: &Brep,
    opts: &Options,
    cancel: &dyn Fn() -> bool,
    stop_at_freeform: bool,
    only: Option<(usize, Option<&Prepared>)>,
) -> Result<Option<Prepared>, HlrError> {
    if !(1..=MAX_TRIM_SAMPLES).contains(&opts.trim_samples) {
        return Err(HlrError::Invalid("trim samples"));
    }
    // A bound is a distance: a negative or non-finite one says nothing.
    if !b.faces.iter().all(|f| f.bound >= 0. && f.bound.is_finite()) {
        return Err(HlrError::Invalid("face bound"));
    }
    if !b
        .edges
        .iter()
        .all(|e| e.tolerance >= 0. && e.tolerance.is_finite())
    {
        return Err(HlrError::Invalid("edge tolerance"));
    }
    if only.is_some_and(|(face, _)| face >= b.faces.len()) {
        return Err(HlrError::Invalid("face"));
    }
    // Work on the body moved to its own centre: rounding in ray and inversion formulas grows
    // with the coordinates, and a part may be modelled far from the origin (W05a finding 7).
    let offset = anchor(b);
    let moved = shifted(b, offset);
    let b = &moved;
    let mut edges = Vec::new();
    let mut faces = Vec::new();
    let mut report = PrepareReport::default();
    let mut curves = Vec::new();
    for (ei, e) in b.edges.iter().enumerate() {
        if ei % 256 == 0 && cancel() {
            return Err(HlrError::Cancelled);
        }
        let (c, acc) = C3::of_edge(e)?;
        let record = match &e.curve {
            crate::eval::Curve::Line { .. } => "line",
            crate::eval::Curve::Circle { .. } => "circle_arc",
            crate::eval::Curve::Ellipse { .. } => "ellipse_arc",
            crate::eval::Curve::Polyline { .. } => "polyline",
            crate::eval::Curve::Spline { .. } => "spline",
            crate::eval::Curve::RationalSpline { .. } => "rational_spline",
            // Only one with a spline to follow gets here: what was an `intersection` record.
            crate::eval::Curve::SurfaceIntersection { .. } => "intersection",
        };
        let shape = if matches!(c, C3::Line { .. }) {
            "line"
        } else if as_circle(&c, 1e-9).is_some() {
            "circle"
        } else {
            "other"
        };
        *report
            .curves
            .entry(format!("{record}/{shape}"))
            .or_insert(0) += 1;
        curves.push((c, acc));
    }
    let local_curves: Vec<C3> = curves.iter().map(|(c, _)| c.clone()).collect();
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); b.edges.len()];
    let mut surfaces = Vec::new();
    // Faces and edges by their numbers in the record. Validation puts every face in a shell; its
    // loops are stored the same whichever side a shell uses, and hidden lines look at both, so the
    // shells' orientation does not come into it (a face two shells share is one face). An edge no
    // face uses (a wire) is drawn like any other.
    for (fi, f) in b.faces.iter().enumerate() {
        if cancel() {
            return Err(HlrError::Cancelled);
        }
        let mut surface = S3::of_face(f)?;
        let analytic = match surface::ball_sphere(f)? {
            Some(sphere) => sphere,
            None => {
                // A flat spline patch is a plane: trimmed and intersected as one.
                if let Some(plane) = surface.flat(1e-9) {
                    surface = plane;
                }
                surface.analytic(1e-9)
            }
        };
        // Trim and intersect recognised spline surfaces in their own analytic chart.
        if matches!(surface, S3::Nurbs(_)) {
            let axis = match analytic {
                Analytic::Cylinder { p, a, .. } => Some((p, a)),
                Analytic::Cone { apex, a, .. } => Some((apex, a)),
                _ => None,
            };
            let mut h = match analytic {
                Analytic::Torus { major, minor, .. } => surface::outer_tube(major, minor),
                _ => [0., 0.],
            };
            if let Some((p, a)) = axis {
                let along = trim::uses(f)
                    .filter_map(|u| local_curves.get(u.edge as usize))
                    .flat_map(|c| {
                        let [t0, t1] = c.domain();
                        (0..=64).map(move |i| c.at(t0 + (t1 - t0) * i as f64 / 64.))
                    });
                let (lo, hi) = along.fold((f64::MAX, f64::MIN), |(lo, hi), q| {
                    ((q - p).dot(a).min(lo), (q - p).dot(a).max(hi))
                });
                // Generous: the chart only has to contain the face; the trim bounds it exactly.
                let pad = 0.01 * (hi - lo).abs() + 1e-6;
                h = [lo - pad, hi + pad];
            }
            let toward = match analytic {
                Analytic::Sphere { c, .. } => {
                    let pts: Vec<Vec3> = trim::uses(f)
                        .filter_map(|u| local_curves.get(u.edge as usize))
                        .map(|c| c.at(0.5 * (c.domain()[0] + c.domain()[1])))
                        .collect();
                    let n = pts.len().max(1) as f64;
                    pts.iter().fold(Vec3::ZERO, |acc, p| acc + *p) / n - c
                }
                _ => Vec3::ZERO,
            };
            if let Some(chart) = S3::from_analytic(&analytic, h, toward) {
                surface = chart;
            }
        }
        // A free-form patch that is a revolution (a revolved spline) is charted as one: its
        // silhouettes are then traced along its profile, not on a grid (#27331). It stays
        // free-form: drawn only when the options ask for free-form faces.
        if matches!(analytic, Analytic::Other) {
            if let S3::Nurbs(n) = &surface {
                if let Some(rev) = n.revolution(1e-9) {
                    surface = S3::Rev(Box::new(rev));
                }
            }
        }
        *report
            .surfaces
            .entry(analytic_name(&analytic).to_string())
            .or_insert(0) += 1;
        for u in trim::uses(f) {
            if let Some(list) = users.get_mut(u.edge as usize) {
                list.push(fi);
            }
        }
        if matches!(analytic, Analytic::Other) {
            report.freeform_faces.push(fi);
        }
        surfaces.push((surface, analytic));
    }
    for (ei, (c, acc)) in curves.into_iter().enumerate() {
        let list = users.get(ei).cloned().unwrap_or_default();
        let mut distinct = list.clone();
        distinct.sort_unstable();
        distinct.dedup();
        let kind = if list.len() >= 2 && distinct.len() == 1 {
            // A face's own seam is a crease where the face's two sides meet at an angle there:
            // a closed spline wall whose profile starts at a corner (#31051). It is drawn as
            // the same corner between two faces would be.
            let creased = distinct
                .first()
                .and_then(|f| surfaces.get(*f))
                .is_some_and(|(s, _): &(S3, Analytic)| seam_is_a_crease(s, &c));
            if creased {
                EdgeKind::Sharp
            } else {
                EdgeKind::Seam
            }
        } else if let [f1, f2] = distinct.as_slice() {
            let [t0, t1] = c.domain();
            let normals_parallel = [0.25, 0.5, 0.75].iter().all(|k| {
                let m = c.at(t0 + (t1 - t0) * k);
                let n = |f: usize| {
                    surfaces.get(f).and_then(|(s, _): &(S3, Analytic)| {
                        s.inverse(m, None).and_then(|uv| s.normal(uv))
                    })
                };
                n(*f1)
                    .zip(n(*f2))
                    .is_some_and(|(a, b)| a.cross(b).len() < 1e-6)
            });
            let same_surface = match (
                surfaces.get(*f1).map(|(_, a)| *a),
                surfaces.get(*f2).map(|(_, a)| *a),
            ) {
                (Some(a), Some(b)) => same_analytic(&a, &b, 1e-9),
                _ => false,
            };
            if same_surface {
                EdgeKind::Seam
            } else if normals_parallel {
                EdgeKind::Tangent
            } else {
                EdgeKind::Sharp
            }
        } else {
            EdgeKind::Sharp
        };
        match kind {
            EdgeKind::Tangent => report.tangent_edges += 1,
            EdgeKind::Seam => report.seam_edges += 1,
            EdgeKind::Sharp => {}
        }
        edges.push(EdgeData {
            curve: c,
            acc,
            faces: list,
            tolerance: b.edges.get(ei).map_or(0., |e| e.tolerance),
            kind,
            ranges: None,
        });
    }
    // Faces on one quadric or torus. Only surfaces of one kind whose size (radius, half angle,
    // major radius) agrees to the tolerance can match, so each face is compared with the faces
    // in its window of the sorted sizes, not with every face.
    let size = |a: &Analytic| match a {
        Analytic::Cylinder { r, .. } => Some((0u8, *r)),
        Analytic::Cone { half, .. } => Some((1, *half)),
        Analytic::Sphere { r, .. } => Some((2, *r)),
        Analytic::Torus { major, .. } => Some((3, *major)),
        Analytic::Plane | Analytic::Other => None,
    };
    let analytics: Vec<Analytic> = surfaces.iter().map(|(_, a)| *a).collect();
    let mut sorted: Vec<(u8, f64, usize)> = analytics
        .iter()
        .enumerate()
        .filter_map(|(j, a)| size(a).map(|(k, v)| (k, v, j)))
        .collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut compared = 0usize;
    let mut groups = Vec::new();
    for (i, analytic) in analytics.iter().enumerate() {
        if i % 256 == 0 && cancel() {
            return Err(HlrError::Cancelled);
        }
        let mut group = vec![i];
        if let Some((kind, v)) = size(analytic) {
            // Wider than any match allows: same_analytic takes sizes within 1e-9 of the size
            // (relative for lengths, absolute for the half angle).
            let reach = 2e-9 * v.abs().max(1.);
            let first = sorted.partition_point(|c| c.0 < kind || (c.0 == kind && c.1 < v - reach));
            for (_, _, j) in sorted
                .get(first..)
                .unwrap_or_default()
                .iter()
                .take_while(|c| c.0 == kind && c.1 <= v + reach)
            {
                compared += 1;
                if compared > 50_000_000 {
                    return Err(HlrError::Budget("surface group"));
                }
                if compared % 65536 == 0 && cancel() {
                    return Err(HlrError::Cancelled);
                }
                if *j != i
                    && analytics
                        .get(*j)
                        .is_some_and(|b| same_analytic(analytic, b, 1e-9))
                {
                    group.push(*j);
                }
            }
        }
        group.sort_unstable();
        groups.push(group);
    }
    if stop_at_freeform && !report.freeform_faces.is_empty() {
        return Ok(None);
    }
    let closed = !users.is_empty() && users.iter().all(|u| u.len() == 2);
    let asked = only.map(|(face, _)| asked_faces(face, &groups));
    let prior = only
        .and_then(|(_, prior)| prior)
        .filter(|p| p.faces.len() == b.faces.len() && p.offset == offset);
    let mut spans = vec![None; local_curves.len()];
    let samples = opts.trim_samples;
    let shapes = surfaces.into_iter().zip(groups);
    for (fi, (f, ((surface, analytic), group))) in b.faces.iter().zip(shapes).enumerate() {
        if cancel() {
            return Err(HlrError::Cancelled);
        }
        let sampled = asked.as_ref().is_none_or(|a| a.get(fi) == Some(&true));
        let before = prior.and_then(|p| p.faces.get(fi)).map(|f| &f.trim);
        let trim = match before {
            Some(t) if !sampled || !t.is_left_out() => Arc::clone(t),
            _ if sampled => Arc::new(trim::build(f, &local_curves, &surface, samples)),
            _ => Arc::new(trim::left_out(f, &local_curves, &mut spans, samples)),
        };
        if let Some(why) = trim.unsupported.filter(|_| !trim.is_left_out()) {
            report.unsupported_trims.push((fi, why.to_string()));
        }
        report.max_trim_chord = report.max_trim_chord.max(trim.chord_error);
        let (mut lo, mut hi) = (trim.lo, trim.hi);
        // Curved faces can bulge past their boundary: bound them by the whole surface's
        // guaranteed box (spline hull, turned profile), clipped to nothing tighter.
        if !matches!(surface, S3::Plane { .. }) {
            if let Some((blo, bhi)) = surface.bound() {
                lo = lo.min(blo);
                hi = hi.max(bhi);
            }
        }
        // Every face is padded, planes too: a plane record and its edges may disagree by
        // rounding, and a box flat along the normal would cull the plane's own hit. Rounding
        // grows with where the body was modelled (its offset), not with the face's size.
        let pad =
            (hi - lo).len() * 1e-6 + 1e-12 * offset.x.abs().max(offset.y.abs()).max(offset.z.abs());
        lo -= Vec3::new(pad, pad, pad);
        hi += Vec3::new(pad, pad, pad);
        let freeform = matches!(analytic, Analytic::Other);
        faces.push(FaceData {
            surface,
            analytic,
            group,
            trim,
            lo,
            hi,
            freeform,
            bound: f.bound,
        });
    }
    report.faces = faces.len();
    report.edges = edges.len();
    let (lo, hi) = faces.iter().fold(
        (
            Vec3::new(f64::MAX, f64::MAX, f64::MAX),
            Vec3::new(f64::MIN, f64::MIN, f64::MIN),
        ),
        |(a, b), f| (a.min(f.lo), b.max(f.hi)),
    );
    if faces.is_empty() || !lo.is_finite() || !hi.is_finite() {
        return Err(HlrError::Invalid("empty or unbounded body"));
    }
    Ok(Some(Prepared {
        edges,
        faces,
        silhouette_clips: Vec::new(),
        offset,
        lo,
        hi,
        closed,
        report,
    }))
}

/// How exactly a drawn curve stands for its source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CurveAccuracy {
    /// An analytic representation without fitting.
    Analytic,
    /// A producer-established bound on the deviation (mm).
    Bounded {
        /// The bound.
        max_deviation_mm: f64,
    },
    /// A deviation measured at samples only (mm), with no bound between them.
    Sampled {
        /// The largest deviation measured.
        max_sample_deviation_mm: f64,
    },
}

impl CurveAccuracy {
    /// The same accuracy for the curve scaled by `factor` (above 0): a deviation scales with it,
    /// and an analytic curve stays analytic.
    #[must_use]
    pub fn scaled(self, factor: f64) -> CurveAccuracy {
        match self {
            CurveAccuracy::Analytic => CurveAccuracy::Analytic,
            CurveAccuracy::Bounded { max_deviation_mm } => CurveAccuracy::Bounded {
                max_deviation_mm: max_deviation_mm * factor,
            },
            CurveAccuracy::Sampled {
                max_sample_deviation_mm,
            } => CurveAccuracy::Sampled {
                max_sample_deviation_mm: max_sample_deviation_mm * factor,
            },
        }
    }
}

/// The centre of the body's vertices' box (a validated body has vertices: every face has an edge
/// loop, every other shell an edge or a vertex).
fn anchor(b: &Brep) -> Vec3 {
    let mut pts = b
        .vertices
        .iter()
        .map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]));
    let Some(first) = pts.next() else {
        return Vec3::ZERO;
    };
    let (lo, hi) = pts.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let c = (lo + hi) * 0.5;
    if c.is_finite() {
        c
    } else {
        Vec3::ZERO
    }
}

/// The body with every position moved by `-d` ([`Brep::moved`]); as it is where it cannot be
/// moved.
fn shifted(b: &Brep, d: Vec3) -> Brep {
    b.moved([-d.x, -d.y, -d.z]).unwrap_or_else(|| b.clone())
}

/// What hidden lines draw and how much work they may do.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Draw edges between tangent faces (seams are never drawn).
    pub tangent_edges: bool,
    /// Also handle freeform faces: contoured silhouettes and seeded ray tests, slow and
    /// ill-conditioned where a face is seen nearly edge-on (W05a finding 6). Off by default.
    pub freeform: bool,
    /// Boundary samples per curve piece when trimming faces, 1 to [`MAX_TRIM_SAMPLES`].
    pub trim_samples: usize,
    /// Most curves (drawable edges and silhouette pieces) in the whole scene.
    pub max_tracks: usize,
    /// Most visibility rays in the whole call, counted over all worker threads.
    pub max_rays: usize,
    /// Worker threads the [`Workers`] given to [`hidden_lines_on`] and [`silhouettes_on`] may
    /// run: 0 uses one per core (small views stay on the calling thread), 1 runs on the calling
    /// thread, a larger number caps the workers (at most [`MAX_THREADS`]). [`hidden_lines`] and
    /// [`silhouettes`] start no threads and run on the calling thread. The drawing is the same
    /// either way.
    pub threads: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            tangent_edges: true,
            freeform: false,
            trim_samples: 256,
            max_tracks: MAX_ITEMS,
            max_rays: 20_000_000,
            threads: 0,
        }
    }
}

/// Most placements in one scene, and the default [`Options::max_tracks`]: the aggregate item
/// limit of a planar section's items. Each body's records are bounded on their own when the
/// caller validates the body.
pub const MAX_ITEMS: usize = 100_000;
/// Largest [`Options::trim_samples`].
pub const MAX_TRIM_SAMPLES: usize = 4096;
/// Largest coordinate of a placed body in the scene, in millimetres: the bound `geom::section`
/// and `geom::brep` put on stored numbers. Beyond it the scene's size, and every tolerance
/// taken from it, would lose its meaning or overflow.
pub const MAX_COORDINATE: f64 = 1e12;
/// Most worker threads.
pub const MAX_THREADS: usize = 64;

/// Runs hidden-line work on more than one thread. The kernel starts no threads itself (library
/// code starts none, `AGENTS.md`), so a caller that may start them hands one to
/// [`hidden_lines_on`]. The drawing is the same on any number of threads.
pub trait Workers: Sync {
    /// Runs `work` on `count` threads at once (at least 2) and returns once every one has
    /// returned, catching a panic rather than passing it on: whether any ran. When none could be
    /// started the kernel does the work on the calling thread.
    fn run(&self, count: usize, work: &(dyn Fn() + Sync)) -> bool;
}

/// [`Workers`] that start no threads: the work runs on the calling thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Serial;

impl Workers for Serial {
    fn run(&self, _count: usize, _work: &(dyn Fn() + Sync)) -> bool {
        false
    }
}

/// Whether a piece is seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// Seen.
    Visible,
    /// Behind a face.
    Hidden,
    /// Not decided: it may be hidden.
    Uncertain,
}

/// What a drawn line draws.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// An edge of the body.
    Edge {
        /// Into the body's edges.
        edge: usize,
        /// It joins two faces tangentially.
        tangent: bool,
    },
    /// The silhouette of the faces on one surface; `face` is the first of them.
    Silhouette {
        /// The first of the faces.
        face: usize,
    },
}

/// A piece of a drawn line between the points where its visibility can change.
#[derive(Clone, Debug)]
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
    /// Exact points along the piece, joined by `geometry`'s chords where it is sampled.
    points: Vec<[f64; 2]>,
    /// Largest distance between the projected curve and the chords joining `points`.
    sag: f64,
}

/// One drawn curve: an edge or a silhouette of one placement, in pieces.
#[derive(Clone, Debug)]
pub struct Line {
    /// Index into the scene's placements.
    pub placement: usize,
    /// What it draws.
    pub source: Source,
    /// Its pieces, in order along it.
    pub pieces: Vec<Piece>,
}

/// A face left out of the supported subset, and why.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Unsupported {
    /// Into the scene's placements.
    pub placement: usize,
    /// Into the body's faces.
    pub face: usize,
    /// Why it is left out.
    pub reason: &'static str,
}

/// What a drawing took.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Stats {
    /// Curves drawn: edges and silhouette pieces.
    pub tracks: usize,
    /// Silhouette curves traced.
    pub silhouettes: usize,
    /// Crossings of projected curves found. Where curves that lie on each other from end to end
    /// close or stop is not among them.
    pub crossings: usize,
    /// Pairs of chords of projected curves tested for a crossing, to find them.
    pub crossing_tests: usize,
    /// Pieces drawn.
    pub pieces: usize,
    /// Pieces whose visibility is uncertain.
    pub uncertain_pieces: usize,
    /// Uncertain pieces not covered by a coincident visible piece.
    pub uncertain_uncovered: usize,
    /// Pieces drawn by another piece.
    pub covered_pieces: usize,
    /// Visibility changes found inside a piece by sampling, i.e. not at a computed crossing.
    pub unexpected_transitions: usize,
    /// Visibility rays cast.
    pub rays: usize,
    /// Faces whose box a visibility ray was tested against.
    pub face_box_tests: usize,
    /// Ray tests against the surfaces of the faces whose box the ray meets.
    pub surface_ray_tests: usize,
    /// Milliseconds per phase: curves and silhouettes, crossings, classification, coverage.
    /// Zero where the platform has no clock (`wasm32-unknown-unknown`).
    pub phase_ms: [f64; 4],
}

/// A scene's hidden-line drawing.
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    /// The lines.
    pub lines: Vec<Line>,
    /// Faces outside the supported subset: their silhouettes are missing and what they could
    /// hide is uncertain.
    pub unsupported: Vec<Unsupported>,
    /// What the drawing took.
    pub stats: Stats,
}

struct Track<'a> {
    placement: usize,
    /// A prepared edge's curve, or a silhouette traced once for every placement that shares it.
    curve: &'a C3,
    range: [f64; 2],
    source: Source,
    acc: CurveAccuracy,
    own: Vec<usize>,
    /// How far the surface a silhouette was traced on may lie from its faces' definition (the
    /// largest [`body::Face::bound`] of the set); 0 for an edge, which is its own curve.
    bound: f64,
    /// Own-face hits closer than this are the curve's own surface: a sampled silhouette's
    /// chord lies up to its deviation inside the surface, and a ray tangent there leaves it
    /// again after about sqrt(2 * radius * deviation).
    own_eps: f64,
    /// How far an edge may lie from its own faces' surfaces ([`body::Edge::tolerance`]); 0 for a
    /// silhouette.
    own_tol: f64,
    samples: Vec<(f64, [f64; 2])>,
    /// Per sample chord: the distance of the exact projected curve from it at its middle.
    sags: Vec<f64>,
    splits: Vec<f64>,
    /// Where it is hidden by its own surface too close to it for `own_eps` ([`behind_cusps`]).
    behind: Vec<[f64; 2]>,
}

impl Track<'_> {
    fn c3(&self) -> &C3 {
        self.curve
    }
}

struct Ctx<'a> {
    defs: &'a [Prepared],
    scene: &'a [Placement],
    view: View,
    eps_own: f64,
    eps_other: f64,
    scale: f64,
    /// World boxes of placements, screen min/max and depth min.
    boxes: Vec<([f64; 2], [f64; 2], f64)>,
    /// Screen-space uniform grid over `boxes` for large scenes, so visibility rays test only
    /// overlapping placements instead of linearly scanning the entire scene (#20484).
    placement_index: Option<ScreenGrid>,
    /// The faces of a body seen along the visibility rays, for a body turned one way, so a ray
    /// tests only the faces it can meet instead of every face of the body. Each is built by the
    /// first ray that reaches such a body: a call that casts no rays builds none.
    face_grids: Vec<OnceLock<FaceGrid>>,
    /// The grid of each placement: placements of one body turned alike share it.
    face_grid_of: Vec<usize>,
    /// What tells a point inside each body from one outside, built for the first point that
    /// needs it; `None` for a body that cannot tell.
    insides: Vec<OnceLock<Option<Inside>>>,
    // Totals over all workers. Each worker adds its share as it goes, so a budget holds for
    // the whole call and the sums do not depend on which thread did what.
    rays: AtomicUsize,
    face_box_tests: AtomicUsize,
    surface_tests: AtomicUsize,
    transitions: AtomicUsize,
    max_rays: usize,
    freeform: bool,
    /// Most worker threads, and whether that number was chosen automatically (`threads: 0`).
    workers: usize,
    auto_workers: bool,
    /// Set by the first worker that fails or panics: the others stop as if cancelled.
    stop: AtomicBool,
    cancel: &'a (dyn Fn() -> bool + Sync),
    /// What runs the workers.
    runner: &'a dyn Workers,
}

impl Ctx<'_> {
    /// Cancelled by the caller, or stopped because another worker failed.
    fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || (self.cancel)()
    }

    /// `f` over `items`, with the results in item order whichever threads ran them, so the
    /// output is the same serial or parallel. With an automatic thread count it starts at most
    /// one worker per `grain` items (cheap items are not worth a thread each). Cancellation is
    /// polled before every item; the first error stops the other workers and is returned.
    fn map<T: Sync, R: Send>(
        &self,
        items: &[T],
        grain: usize,
        f: impl Fn(&T) -> Result<R, HlrError> + Sync,
    ) -> Result<Vec<R>, HlrError> {
        let one = |item: &T| {
            if self.cancelled() {
                Err(HlrError::Cancelled)
            } else {
                f(item)
            }
        };
        if let Some(out) = self.map_on_threads(items, grain, &one) {
            return out;
        }
        items.iter().map(one).collect()
    }

    /// [`Ctx::map`] on the runner's workers. Every item runs on a worker while the calling
    /// thread waits, and the runner catches a worker's panic; it also stops the other workers,
    /// like a failure. `None` when one thread is enough or none could be started.
    fn map_on_threads<T: Sync, R: Send>(
        &self,
        items: &[T],
        grain: usize,
        one: &(impl Fn(&T) -> Result<R, HlrError> + Sync),
    ) -> Option<Result<Vec<R>, HlrError>> {
        // A runner that starts threads starts them per phase, at tens of microseconds each. A
        // pool kept for the whole call would pay that once, should small views ever need it.
        let workers = if self.auto_workers {
            self.workers.min(items.len() / grain.max(1))
        } else {
            self.workers.min(items.len())
        };
        if workers < 2 {
            return None;
        }
        let next = AtomicUsize::new(0);
        let first = std::sync::Mutex::new(None);
        // Each worker's results, added when it finishes: a worker that panics adds none.
        let finished = std::sync::Mutex::new(Vec::new());
        // Dropped while a worker unwinds: the call fails anyway, so the others stop too.
        struct StopOnPanic<'s>(&'s AtomicBool);
        impl Drop for StopOnPanic<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.store(true, Ordering::Relaxed);
                }
            }
        }
        let work = || {
            let _stop = StopOnPanic(&self.stop);
            let mut done = Vec::new();
            while !self.stop.load(Ordering::Relaxed) {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { break };
                match one(item) {
                    Ok(r) => done.push((i, r)),
                    Err(e) => {
                        // The first failure is the cause; the workers it stops see `Cancelled`.
                        if !self.stop.swap(true, Ordering::Relaxed) {
                            if let Ok(mut slot) = first.lock() {
                                *slot = Some(e);
                            }
                        }
                        break;
                    }
                }
            }
            finished
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(done);
        };
        if !self.runner.run(workers, &work) {
            return None;
        }
        let mut out: Vec<Option<R>> = std::iter::repeat_with(|| None).take(items.len()).collect();
        // A worker that panicked lost its items: their slots stay empty, an error below, never
        // a partial drawing.
        for done in finished
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            for (i, r) in done {
                if let Some(slot) = out.get_mut(i) {
                    *slot = Some(r);
                }
            }
        }
        if let Some(e) = first.into_inner().ok().flatten() {
            return Some(Err(e));
        }
        Some(
            out.into_iter()
                .collect::<Option<Vec<R>>>()
                .ok_or(HlrError::Internal("a worker thread")),
        )
    }
}

fn context<'a>(
    defs: &'a [Prepared],
    scene: &'a [Placement],
    view: &View,
    opts: &Options,
    cancel: &'a (dyn Fn() -> bool + Sync),
    runner: &'a dyn Workers,
) -> Result<Ctx<'a>, HlrError> {
    let mut boxes = Vec::new();
    let (mut wlo, mut whi) = (
        Vec3::new(f64::MAX, f64::MAX, f64::MAX),
        Vec3::new(f64::MIN, f64::MIN, f64::MIN),
    );
    for p in scene {
        if !p.rigid() {
            return Err(HlrError::Invalid(
                "placement (not a rotation and translation)",
            ));
        }
        let def = defs
            .get(p.body)
            .ok_or(HlrError::Invalid("placement body index"))?;
        let (mut slo, mut shi, mut dmin) = ([f64::MAX; 2], [f64::MIN; 2], f64::MAX);
        for k in 0..8 {
            let c = Vec3::new(
                if k & 1 == 0 { def.lo.x } else { def.hi.x },
                if k & 2 == 0 { def.lo.y } else { def.hi.y },
                if k & 4 == 0 { def.lo.z } else { def.hi.z },
            );
            let w = p.apply(c);
            wlo = wlo.min(w);
            whi = whi.max(w);
            let s = view.screen(w);
            slo = [slo[0].min(s[0]), slo[1].min(s[1])];
            shi = [shi[0].max(s[0]), shi[1].max(s[1])];
            dmin = dmin.min(w.dot(view.d));
        }
        boxes.push((slo, shi, dmin));
    }
    let scale = if scene.is_empty() {
        1.
    } else {
        (whi - wlo).len().max(1e-6)
    };
    let eps_other = 1e-12 * scale;
    let placement_index = ScreenGrid::new(&boxes, eps_other);
    let mut face_grid_of = Vec::new();
    let mut grid_at: std::collections::BTreeMap<(usize, [u64; 9]), usize> =
        std::collections::BTreeMap::new();
    for p in scene {
        let bits = |x: f64| if x == 0.0 { 0 } else { x.to_bits() };
        let [a, b, c] = p.rotation;
        let turn = [a.x, a.y, a.z, b.x, b.y, b.z, c.x, c.y, c.z].map(bits);
        let next = grid_at.len();
        face_grid_of.push(*grid_at.entry((p.body, turn)).or_insert(next));
    }
    let face_grids = grid_at.iter().map(|_| OnceLock::new()).collect();
    let insides = defs.iter().map(|_| OnceLock::new()).collect();
    let eps_own = 1e-6 * scale;
    Ok(Ctx {
        defs,
        scene,
        view: *view,
        eps_own,
        // Hits on other bodies closer than rounding are ignored, the rest up to eps_own are
        // uncertain: the work is done in a frame at the scene's centre, so rounding is about
        // 1e-16 of the coordinates, far below 1e-12 of the scene.
        eps_other,
        scale,
        boxes,
        placement_index,
        face_grids,
        face_grid_of,
        insides,
        rays: AtomicUsize::new(0),
        face_box_tests: AtomicUsize::new(0),
        surface_tests: AtomicUsize::new(0),
        transitions: AtomicUsize::new(0),
        max_rays: opts.max_rays,
        freeform: opts.freeform,
        workers: match opts.threads {
            #[cfg(not(target_arch = "wasm32"))]
            0 if solidcore_kernel::is_alone() => 1,
            #[cfg(not(target_arch = "wasm32"))]
            0 => std::thread::available_parallelism().map_or(1, usize::from),
            n => n,
        }
        .clamp(1, MAX_THREADS),
        auto_workers: opts.threads == 0,
        stop: AtomicBool::new(false),
        cancel,
        runner,
    })
}

/// The hidden-line drawing of the scene `scene` of the bodies `defs` in `view`: every edge and
/// silhouette split where they cross on screen, each piece classified by rays toward the viewer.
/// It runs on the calling thread ([`hidden_lines_on`] with [`Serial`]).
///
/// # Errors
/// An invalid placement or view, a budget of `opts` exceeded, or cancelled.
pub fn hidden_lines(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
) -> Result<Drawing, HlrError> {
    hidden_lines_on(defs, scene, view, opts, cancel, &Serial)
}

/// [`hidden_lines`] with its work spread over the threads `workers` runs, up to
/// [`Options::threads`]. The drawing is the same on any number of threads.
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

/// [`hidden_lines_on`] drawing the lines of only the placements `lines_of` marks (one flag per
/// placement of `scene`; empty marks every one). The others are in the scene to hide what lies
/// behind them: their lines come back with no pieces, or are left out (those of a placement whose
/// screen box is apart from every wanted one's). The lines drawn are the same as in the whole
/// drawing, in the same order: each is cut where any curve of the scene crosses it, classified by
/// rays against every face, and covered by any coincident line. What is left out is the work only
/// the other lines needed: tracing and sampling their curves whose screen boxes meet no wanted
/// placement's (silhouettes per face), their crossings with each other, their classification (but
/// for curves near enough to a drawn one to cover it), and their coverage.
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
    lines_of_within(
        defs,
        scene,
        lines_of,
        view,
        opts,
        cancel,
        workers,
        NEEDED_WORK,
    )
}

/// [`hidden_lines_of_on`] with at most `needed_work` cells walked and chord pairs tested to
/// choose the curves the drawing needs ([`needed_tracks`]).
#[allow(clippy::too_many_arguments)]
fn lines_of_within(
    defs: &[Prepared],
    scene: &[Placement],
    lines_of: &[bool],
    view: &View,
    opts: &Options,
    cancel: &(dyn Fn() -> bool + Sync),
    workers: &dyn Workers,
    needed_work: usize,
) -> Result<Drawing, HlrError> {
    if scene.len() > MAX_ITEMS {
        return Err(HlrError::Budget("placement"));
    }
    if !lines_of.is_empty() && lines_of.len() != scene.len() {
        return Err(HlrError::Invalid("lines wanted (one flag per placement)"));
    }
    // Work in a frame centred on the scene: coordinates stay small, so rounding does not grow
    // with the distance from the origin (W05a finding 7). Results are shifted back at the end.
    let origin = scene_centre(defs, scene)?;
    // Each body's own offset (see `Prepared`) joins its placement here.
    let local: Vec<Placement> = scene
        .iter()
        .map(|p| Placement {
            translation: p.apply(defs.get(p.body).map_or(Vec3::ZERO, |d| d.offset)) - origin,
            ..*p
        })
        .collect();
    let scene = local.as_slice();
    let shift = view.screen(origin);
    let ctx = context(defs, scene, view, opts, cancel, workers)?;
    let scale = ctx.scale;
    // A placement whose lines are not wanted and whose screen box is apart from every wanted
    // one's can neither cut, hide on screen nor cover a wanted line: its curves are not traced.
    // Its faces still hide what is behind them (rays test every placement).
    let wanted_boxes = WantedBoxes::new(lines_of, &ctx);
    let wanted_at = |i: usize| lines_of.get(i) != Some(&false);
    let apart: Vec<bool> = ctx
        .boxes
        .iter()
        .enumerate()
        .map(|(i, (lo, hi, _))| {
            !wanted_at(i) && wanted_boxes.as_ref().is_some_and(|w| !w.meet(*lo, *hi))
        })
        .collect();
    let mut stats = Stats::default();
    let mut unsupported = Vec::new();
    let clock = Clock::start();
    // 1. Tracks: drawable edges and trimmed silhouettes of every placement. Whether the edges
    // alone exceed the budget is known before any silhouette is traced.
    let drawable = |e: &EdgeData| {
        !(e.kind == EdgeKind::Seam || (e.kind == EdgeKind::Tangent && !opts.tangent_edges))
    };
    let edge_counts: Vec<usize> = defs
        .iter()
        .map(|d| {
            d.edges.iter().filter(|e| drawable(e)).fold(0usize, |n, e| {
                n.saturating_add(e.ranges.as_ref().map_or(1, Vec::len))
            })
        })
        .collect();
    let edge_tracks = scene.iter().fold(0usize, |n, p| {
        n.saturating_add(edge_counts.get(p.body).copied().unwrap_or(0))
    });
    if edge_tracks > opts.max_tracks {
        return Err(HlrError::Budget("curve"));
    }
    // Silhouettes depend on the body and the direction of sight in its own frame, not on where
    // it stands: placements that share both (repeated parts turned alike) share one tracing.
    let key = |p: &Placement| {
        let dl = p.local_dir(view.d);
        let bits = |x: f64| if x == 0.0 { 0 } else { x.to_bits() };
        (p.body, bits(dl.x), bits(dl.y), bits(dl.z))
    };
    // Per tracing, how many placements share it and the faces whose silhouettes are needed: all
    // of them (`None`) when one of its placements' lines are wanted, else those whose screen box
    // meets a wanted placement's under one of its placements.
    type Uses = (usize, Option<Vec<bool>>);
    let mut uses: std::collections::BTreeMap<(usize, u64, u64, u64), Uses> =
        std::collections::BTreeMap::new();
    for (pi, p) in scene.iter().enumerate() {
        if apart.get(pi) == Some(&true) {
            continue;
        }
        let entry = uses.entry(key(p)).or_insert_with(|| (0, Some(Vec::new())));
        entry.0 += 1;
        match (&wanted_boxes, &mut entry.1, defs.get(p.body)) {
            (Some(boxes), Some(faces), Some(def)) if !wanted_at(pi) => {
                faces.resize(def.faces.len(), false);
                for (slot, f) in faces.iter_mut().zip(&def.faces) {
                    if !*slot {
                        let (lo, hi) = WantedBoxes::screen(f.lo, f.hi, p, view);
                        *slot = boxes.meet(lo, hi);
                    }
                }
            }
            (_, faces, _) => *faces = None,
        }
    }
    let uses: Vec<_> = uses.into_iter().collect();
    // The curves each tracing adds, once per placement sharing it, are counted as they are
    // found, so the budget holds while the workers trace.
    let curves = AtomicUsize::new(edge_tracks);
    // Each tracing's sets of curved faces, then every set of every tracing traced on its own
    // worker: one body with hundreds of curved faces no longer traces them all on one thread while
    // the others wait. The curves come back in the order of the tracings and their sets, as before.
    let sets_of = ctx.map(&uses, 16, |((body, ..), (_, faces))| {
        defs.get(*body)
            .map(|def| silhouette_sets(def, faces.as_deref(), opts, &ctx))
            .transpose()
    })?;
    let items: Vec<(usize, &(usize, Vec<usize>))> = sets_of
        .iter()
        .enumerate()
        .flat_map(|(u, sets)| sets.iter().flatten().map(move |set| (u, set)))
        .collect();
    let curves_of = ctx.map(&items, 1, |&(u, set)| {
        let Some(((body, x, y, z), (placements, _))) = uses.get(u) else {
            return Ok(None);
        };
        let Some(def) = defs.get(*body) else {
            return Ok(None);
        };
        let dl = Vec3::new(f64::from_bits(*x), f64::from_bits(*y), f64::from_bits(*z));
        let traced = trace_silhouette_set(def, dl, set, &ctx)?;
        let n = traced
            .iter()
            .flat_map(|(_, _, _, sils)| sils)
            .fold(0usize, |n, s| n.saturating_add(s.ranges.len()))
            .saturating_mul(*placements);
        if curves.fetch_add(n, Ordering::Relaxed).saturating_add(n) > opts.max_tracks {
            return Err(HlrError::Budget("curve"));
        }
        Ok(traced)
    })?;
    let mut traced: Vec<Option<Vec<(usize, f64, f64, Vec<silhouette::Sil>)>>> = sets_of
        .iter()
        .map(|sets| sets.as_ref().map(|_| Vec::new()))
        .collect();
    for ((u, _), found) in items.iter().zip(curves_of) {
        if let (Some(Some(list)), Some(found)) = (traced.get_mut(*u), found) {
            list.push(found);
        }
    }
    let traced: std::collections::BTreeMap<_, _> =
        uses.into_iter().map(|(k, _)| k).zip(traced).collect();
    let mut tracks: Vec<Track> = Vec::new();
    for (pi, p) in scene.iter().enumerate() {
        if ctx.cancelled() {
            return Err(HlrError::Cancelled);
        }
        let Some(def) = defs.get(p.body) else {
            continue;
        };
        // A body's records were rounded where it was modelled: a plane may stand an ulp of
        // those coordinates off its edges, which matters for a part far smaller than its
        // distance from the origin.
        let far = 1e-14
            * def
                .offset
                .x
                .abs()
                .max(def.offset.y.abs())
                .max(def.offset.z.abs());
        let traced_here = !apart.get(pi).copied().unwrap_or(false);
        for (ei, e) in def
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| traced_here && drawable(e))
        {
            let domain = e.curve.domain();
            let ranges = e
                .ranges
                .as_deref()
                .unwrap_or_else(|| std::slice::from_ref(&domain));
            if ranges.is_empty() {
                continue;
            }
            // Skip the ray's own start on its faces: rounding grows with the coordinates
            // (1e-9 of the scene), the margin with the faces themselves (1e-6 of their
            // size), never with the whole scene, so small parts in large scenes keep their
            // self-occlusion.
            let size = e
                .faces
                .iter()
                .filter_map(|f| def.faces.get(*f))
                .map(|f| (f.hi - f.lo).len())
                .fold(0., f64::max);
            let base = (1e-9 * ctx.scale).max(1e-6 * size).max(far);
            let own_eps = match e.acc {
                CurveAccuracy::Bounded {
                    max_deviation_mm: tol,
                } => base.max(10. * tol),
                _ => base,
            };
            for &range in ranges {
                tracks.push(Track {
                    placement: pi,
                    curve: &e.curve,
                    range,
                    source: Source::Edge {
                        edge: ei,
                        tangent: e.kind == EdgeKind::Tangent,
                    },
                    acc: e.acc,
                    own: e.faces.clone(),
                    bound: 0.,
                    own_eps,
                    own_tol: e.tolerance,
                    samples: Vec::new(),
                    sags: Vec::new(),
                    splits: Vec::new(),
                    behind: Vec::new(),
                });
            }
        }
        for (fi, f) in def.faces.iter().enumerate() {
            if f.freeform && !opts.freeform {
                unsupported.push(Unsupported {
                    placement: pi,
                    face: fi,
                    reason: "freeform face",
                });
            } else if let Some(reason) = f.trim.unsupported {
                unsupported.push(Unsupported {
                    placement: pi,
                    face: fi,
                    reason,
                });
            }
        }
        let traced_sets = traced.get(&key(p)).filter(|_| traced_here);
        for (fi, size, bound, sils) in traced_sets.into_iter().flatten().flatten() {
            let Some(f) = def.faces.get(*fi) else {
                continue;
            };
            for s in sils {
                let own_eps = match s.acc {
                    CurveAccuracy::Sampled {
                        max_sample_deviation_mm: dev,
                    } => (1e-9 * ctx.scale)
                        .max(1e-6 * size)
                        .max(far)
                        .max(2. * (2. * size * dev).sqrt()),
                    _ => (1e-9 * ctx.scale).max(1e-6 * size).max(far),
                };
                let dl = p.local_dir(view.d);
                let group = f.group.iter().filter_map(|g| def.faces.get(*g));
                let behind = behind_cusps(s, &group.collect::<Vec<_>>(), dl, own_eps);
                for r in &s.ranges {
                    stats.silhouettes += 1;
                    tracks.push(Track {
                        placement: pi,
                        curve: &s.curve,
                        range: *r,
                        source: Source::Silhouette { face: *fi },
                        acc: s.acc,
                        own: f.group.clone(),
                        bound: *bound,
                        own_eps,
                        own_tol: 0.,
                        samples: Vec::new(),
                        sags: Vec::new(),
                        splits: s.turns.clone(),
                        behind: behind.clone(),
                    });
                }
            }
        }
        if tracks.len() > opts.max_tracks {
            return Err(HlrError::Budget("curve"));
        }
    }
    stats.tracks = tracks.len();
    // 2. Screen samples.
    // An unwanted curve whose own screen box meets no wanted placement's is left unsampled: with
    // no chords it crosses, covers and is classified against nothing.
    let sampled = ctx.map(&tracks, 16, |t| {
        if let Some(boxes) = &wanted_boxes {
            if !wanted_at(t.placement) {
                if let Some(p) = scene.get(t.placement) {
                    let (lo, hi) = screen_box(t.c3(), t.range, p, view);
                    if !boxes.meet(lo, hi) {
                        return Ok((Vec::new(), Vec::new()));
                    }
                }
            }
        }
        screen_samples(t, &ctx)
    })?;
    for (t, (samples, sags)) in tracks.iter_mut().zip(sampled) {
        t.samples = samples;
        t.sags = sags;
    }
    // The tracks whose pieces the drawing needs: those of the lines wanted, and the others near
    // enough to one of them on screen to cover it.
    let wanted: Vec<bool> = tracks
        .iter()
        .map(|t| lines_of.get(t.placement) != Some(&false))
        .collect();
    let needed = needed_tracks(&tracks, &wanted, &ctx, needed_work)?;
    stats.phase_ms[0] = clock.lap();
    // 3. Crossings between projected curves (and each curve with itself), but for those
    // between two curves whose pieces nothing needs.
    (stats.crossings, stats.crossing_tests) = crossings(&mut tracks, &ctx, &needed)?;
    // A silhouette ends on an edge of its own faces where the face turns from facing the eye to
    // facing away (a cylinder's side line on its rim): the edge's visibility can change there
    // with no crossing to cut it at, so it is cut at the silhouette's end (#2455).
    contact_splits(&mut tracks, &ctx, &needed);
    // Faces left out (freeform or with an unsupported trim) draw no silhouettes to cut at, so
    // the curves are cut where they cross each such face's screen box instead, and below a
    // piece inside a box and behind its nearest point is uncertain: it may be hidden.
    let shadows = ShadowIndex::new(shadow_boxes(defs, scene, view, &unsupported))?;
    if !shadows.list.is_empty() {
        let checks = AtomicUsize::new(0);
        let indexed: Vec<(usize, &Track)> = tracks.iter().enumerate().collect();
        let cuts = ctx.map(&indexed, 16, |&(ti, t)| {
            if needed.get(ti) == Some(&false) {
                return Ok(Vec::new());
            }
            shadow_cuts(t, &ctx, &shadows, &checks)
        })?;
        for (t, c) in tracks.iter_mut().zip(cuts) {
            t.splits.extend(c);
        }
    }
    stats.phase_ms[1] = clock.lap();
    // An arc seen edge-on turns back on screen where it passes from its near half to its far
    // half: cut it there, so each half is classified on its own (#19078).
    for (t, _) in tracks
        .iter_mut()
        .zip(&needed)
        .filter(|(_, needed)| **needed)
    {
        if let Some(p) = scene.get(t.placement) {
            let folds = fold_cuts(t.c3(), t.range, p, view);
            t.splits.extend(folds);
        }
    }
    // 4. Classify pieces between splits.
    let indexed: Vec<(usize, &Track)> = tracks.iter().enumerate().collect();
    let classified = ctx.map(&indexed, 16, |&(ti, t)| {
        if needed.get(ti) == Some(&false) {
            return Ok(Vec::new());
        }
        classify_track(t, &ctx, &shadows)
    })?;
    let mut lines = Vec::new();
    for (t, pieces) in tracks.iter().zip(classified) {
        stats.pieces += pieces.len();
        stats.uncertain_pieces += pieces
            .iter()
            .filter(|p| p.visibility == Visibility::Uncertain)
            .count();
        lines.push(Line {
            placement: t.placement,
            source: t.source,
            pieces,
        });
    }
    stats.phase_ms[2] = clock.lap();
    // Coverage is checked every 1e-4 of the scene (5 um to 0.5 mm): a gap narrower than that
    // in a coincident line is not seen.
    cover(
        &mut lines,
        &wanted,
        1e-7 + 1e-9 * scale,
        (1e-4 * scale).clamp(0.005, 0.5),
        &ctx,
    )?;
    stats.phase_ms[3] = clock.lap();
    // The pieces of lines not wanted were classified only to cover wanted ones.
    for (l, _) in lines.iter_mut().zip(&wanted).filter(|(_, w)| !**w) {
        l.pieces.clear();
    }
    for p in lines.iter().flat_map(|l| l.pieces.iter()) {
        stats.covered_pieces += usize::from(p.covered);
        stats.uncertain_uncovered +=
            usize::from(p.visibility == Visibility::Uncertain && !p.covered);
    }
    stats.rays = ctx.rays.load(Ordering::Relaxed);
    stats.face_box_tests = ctx.face_box_tests.load(Ordering::Relaxed);
    stats.surface_ray_tests = ctx.surface_tests.load(Ordering::Relaxed);
    stats.unexpected_transitions = ctx.transitions.load(Ordering::Relaxed);
    // Output geometry, back in the caller's frame.
    let shifted = |q: [f64; 2]| [q[0] + shift[0], q[1] + shift[1]];
    for (l, t) in lines.iter_mut().zip(&tracks) {
        let p = scene
            .get(t.placement)
            .ok_or(HlrError::Invalid("placement"))?;
        for piece in &mut l.pieces {
            let (geometry, accuracy) = piece_geometry(t, piece, p, view);
            let accuracy = widened(accuracy, t.bound);
            piece.geometry = geometry.into_iter().map(|g| shift_seg(g, shift)).collect();
            piece.accuracy = accuracy;
            piece.points = piece.points.iter().map(|q| shifted(*q)).collect();
        }
        // An exact circle or ellipse seen edge-on: one line on paper, drawn once (#19078).
        if t.acc == CurveAccuracy::Analytic && !matches!(t.c3(), C3::Line { .. }) {
            join_edge_on(l, 1e-7 + 1e-9 * scale);
        }
    }
    Ok(Drawing {
        lines,
        unsupported,
        stats,
    })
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
    /// The silhouette as the exact spline it is, where it is one (a revolution's profile turned
    /// onto its outline, seen square to the axis): in space, placed, `geometry` its image
    /// between the parameters `range`. `None` otherwise.
    pub spline: Option<SilhouetteSpline>,
}

/// An exact spline silhouette in space ([`Silhouette::spline`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SilhouetteSpline {
    /// Its knots (clamped; the degree is their count less the points' less one).
    pub knots: Vec<f64>,
    /// Its homogeneous control points `[x w, y w, z w, w]`.
    pub homogeneous: Vec<[f64; 4]>,
    /// The parameters of the silhouette's ends on it.
    pub range: [f64; 2],
    /// The silhouette's ends, at `range`.
    pub ends: [[f64; 3]; 2],
}

/// The silhouettes of `def`'s curved faces placed by `p` and seen in `view`, every one whole and
/// trimmed to its faces: the curves [`hidden_lines`] traces and draws, without asking which
/// parts are hidden, and not split where other curves cross them. Faces left out of the
/// supported subset ([`PrepareReport::freeform_faces`] unless [`Options::freeform`],
/// [`PrepareReport::unsupported_trims`]) have none. It runs on the calling thread
/// ([`silhouettes_on`] with [`Serial`]).
///
/// # Errors
/// An invalid placement or view, or a budget of `opts` exceeded.
pub fn silhouettes(
    def: &Prepared,
    p: &Placement,
    view: &View,
    opts: &Options,
) -> Result<Vec<Silhouette>, HlrError> {
    silhouettes_on(def, p, view, opts, &Serial)
}

/// [`silhouettes`] with its work spread over the threads `workers` runs, up to
/// [`Options::threads`]. The silhouettes are the same on any number of threads.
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
    silhouettes_needed(def, None, p, view, opts, workers)
}

/// [`silhouettes_on`] for face `face` alone: the silhouettes that call gives for the face and the
/// faces it shares them with, those on its surface. The other faces, which [`prepare_face`] keeps
/// from the calls before, are not traced and do not count against [`Options::max_tracks`].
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
    let needed: Vec<bool> = (0..def.faces.len()).map(|i| i == face).collect();
    silhouettes_needed(def, Some(&needed), p, view, opts, workers)
}

/// [`silhouettes_on`] of the sets with a face `needed` only (all when `None`).
fn silhouettes_needed(
    def: &Prepared,
    needed: Option<&[bool]>,
    p: &Placement,
    view: &View,
    opts: &Options,
    workers: &dyn Workers,
) -> Result<Vec<Silhouette>, HlrError> {
    // A view is an orthonormal frame, as View::new makes it.
    let unit = |v: Vec3| v.is_finite() && (v.len() - 1.).abs() < 1e-9;
    if !(unit(view.x)
        && unit(view.y)
        && unit(view.d)
        && view.x.dot(view.y).abs() < 1e-9
        && view.x.dot(view.d).abs() < 1e-9
        && view.y.dot(view.d).abs() < 1e-9)
    {
        return Err(HlrError::Invalid("view"));
    }
    let defs = std::slice::from_ref(def);
    let given = [Placement { body: 0, ..*p }];
    // Worked in a frame centred on the body, as hidden_lines works.
    let origin = scene_centre(defs, &given)?;
    let local = [Placement {
        body: 0,
        rotation: p.rotation,
        translation: p.apply(def.offset) - origin,
    }];
    let shift = view.screen(origin);
    let never = || false;
    let ctx = context(defs, &local, view, opts, &never, workers)?;
    let Some(placed) = local.first() else {
        return Ok(Vec::new());
    };
    let sets = body_silhouettes(def, placed.local_dir(view.d), needed, opts, &ctx, true)?;
    let mut tracks = Vec::new();
    for (face, _, bound, sils) in &sets {
        for s in sils {
            for r in &s.ranges {
                if tracks.len() >= opts.max_tracks {
                    return Err(HlrError::Budget("curve"));
                }
                tracks.push(Track {
                    placement: 0,
                    curve: &s.curve,
                    range: *r,
                    source: Source::Silhouette { face: *face },
                    acc: s.acc,
                    own: Vec::new(),
                    bound: *bound,
                    own_eps: 0.,
                    own_tol: 0.,
                    samples: Vec::new(),
                    sags: Vec::new(),
                    splits: Vec::new(),
                    behind: Vec::new(),
                });
            }
        }
    }
    let sampled = ctx.map(&tracks, 16, |t| screen_samples(t, &ctx))?;
    let mut out = Vec::new();
    for (mut track, (samples, sags)) in tracks.into_iter().zip(sampled) {
        let Source::Silhouette { face } = track.source else {
            continue;
        };
        track.samples = samples;
        track.sags = sags;
        let points: Vec<[f64; 2]> = track.samples.iter().map(|(_, q)| *q).collect();
        let sag = track.sags.iter().copied().fold(0., f64::max);
        let piece = Piece {
            t: track.range,
            visibility: Visibility::Visible,
            covered: false,
            geometry: Vec::new(),
            accuracy: track.acc,
            points,
            sag,
        };
        let (geometry, accuracy) = piece_geometry(&track, &piece, placed, view);
        let accuracy = widened(accuracy, track.bound);
        // An exact spline on an exact surface, placed in the scene: the local placement, then
        // back from the body's centre.
        let spline = match track.c3() {
            // Clamped, as `SilhouetteSpline::knots` promises; another stays the curve it is
            // traced as.
            C3::Spline { knots, points, .. }
                if track.acc == CurveAccuracy::Analytic
                    && !(track.bound > 0.)
                    && clamped(knots, points.len()) =>
            {
                points
                    .iter()
                    .map(|h| {
                        let w = h[3];
                        (w > 0.).then(|| {
                            let q = placed.apply(Vec3::new(h[0] / w, h[1] / w, h[2] / w)) + origin;
                            [q.x * w, q.y * w, q.z * w, w]
                        })
                    })
                    .collect::<Option<Vec<_>>>()
                    .map(|homogeneous| {
                        let end = |t: f64| {
                            let q = placed.apply(track.c3().at(t)) + origin;
                            [q.x, q.y, q.z]
                        };
                        SilhouetteSpline {
                            knots: knots.clone(),
                            homogeneous,
                            range: track.range,
                            ends: [end(track.range[0]), end(track.range[1])],
                        }
                    })
            }
            _ => None,
        };
        out.push(Silhouette {
            spline,
            face,
            geometry: geometry.into_iter().map(|g| shift_seg(g, shift)).collect(),
            accuracy,
            points: piece
                .points
                .iter()
                .map(|q| [q[0] + shift[0], q[1] + shift[1]])
                .collect(),
        });
    }
    Ok(out)
}

/// A body's silhouettes seen along `dl` (the direction of sight in its own frame), per set of
/// supported curved faces on one surface: the set's first face, its largest face and the
/// traced curves. Cancellation is polled every 256 faces while the sets are formed and before
/// every face a traced curve is trimmed to; tracing one surface (a few tenths of a second for
/// a torus) is the longest step between polls.
fn body_silhouettes(
    def: &Prepared,
    dl: Vec3,
    needed: Option<&[bool]>,
    opts: &Options,
    ctx: &Ctx,
    parallel: bool,
) -> Result<Vec<(usize, f64, f64, Vec<silhouette::Sil>)>, HlrError> {
    let sets = silhouette_sets(def, needed, opts, ctx)?;
    let trace_set = |set: &(usize, Vec<usize>)| trace_silhouette_set(def, dl, set, ctx);
    let traced = if parallel {
        ctx.map(&sets, 4, trace_set)?
    } else {
        sets.iter()
            .map(|s| {
                if ctx.cancelled() {
                    return Err(HlrError::Cancelled);
                }
                trace_set(s)
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    Ok(traced.into_iter().flatten().collect())
}

/// A body's supported curved faces in sets on one surface, keyed by the set's first face, the
/// sets with a face `needed` only (all when `None`): what [`body_silhouettes`] traces.
fn silhouette_sets(
    def: &Prepared,
    needed: Option<&[bool]>,
    opts: &Options,
    ctx: &Ctx,
) -> Result<Vec<(usize, Vec<usize>)>, HlrError> {
    let supported: Vec<bool> = def
        .faces
        .iter()
        .map(|f| !(f.freeform && !opts.freeform) && f.trim.unsupported.is_none())
        .collect();
    // Faces on one surface (a sphere in two halves, say) share their silhouettes, keyed by
    // the set's first face: one curve along their seams, not one per face.
    let mut sets: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for (fi, f) in def.faces.iter().enumerate() {
        if fi % 256 == 255 && ctx.cancelled() {
            return Err(HlrError::Cancelled);
        }
        if supported.get(fi) != Some(&true) || matches!(f.analytic, Analytic::Plane) {
            continue;
        }
        // The set's silhouette is traced on its first face's surface, so a face joins only
        // when its recognised surface is that one to rounding (1e-13); recognition groups
        // surfaces more loosely (1e-9), and two surfaces that close can still differ inside
        // the faces (two spherical caps through one circle).
        // The group lists faces in order, so its first supported face is the smallest.
        let first = f
            .group
            .iter()
            .copied()
            .find(|j| supported.get(*j) == Some(&true))
            .unwrap_or(fi);
        let fits = def
            .faces
            .get(first)
            .is_some_and(|l| same_analytic(&l.analytic, &f.analytic, 1e-13));
        sets.entry(if fits { first } else { fi })
            .or_default()
            .push(fi);
    }
    // A set is traced whole when any of its faces is `needed` (all are when that is `None`), so
    // its curves are the same.
    let sets: Vec<(usize, Vec<usize>)> = sets
        .into_iter()
        .filter(|(_, members)| {
            needed.is_none_or(|n| members.iter().any(|j| n.get(*j) == Some(&true)))
        })
        .collect();
    Ok(sets)
}

/// The silhouettes of one set of [`silhouette_sets`] seen along `dl`: the set's first face, its
/// largest face's size, its largest bound and the traced curves (`None` for a face index the
/// body lacks).
fn trace_silhouette_set(
    def: &Prepared,
    dl: Vec3,
    (fi, members): &(usize, Vec<usize>),
    ctx: &Ctx,
) -> Result<Option<(usize, f64, f64, Vec<silhouette::Sil>)>, HlrError> {
    let Some(f) = def.faces.get(*fi) else {
        return Ok(None);
    };
    let parts: Vec<(&S3, &Trim)> = members
        .iter()
        .filter_map(|j| def.faces.get(*j))
        .map(|m| (&m.surface, &*m.trim))
        .collect();
    let size = members
        .iter()
        .filter_map(|j| def.faces.get(*j))
        .map(|m| (m.hi - m.lo).len())
        .fold(0., f64::max);
    let bound = members
        .iter()
        .filter_map(|j| def.faces.get(*j))
        .map(|m| m.bound)
        .fold(0., f64::max);
    let mut sils = Vec::new();
    // Once cancellation is seen the tracing stops and its partial curves are dropped, even
    // if the callback would answer false later.
    let stopped = std::cell::Cell::new(false);
    let stop = || {
        if !stopped.get() && ctx.cancelled() {
            stopped.set(true);
        }
        stopped.get()
    };
    silhouette::silhouettes(&parts, f.analytic, dl, &mut sils, &stop);
    if !def.silhouette_clips.is_empty() {
        for sil in &mut sils {
            if let C3::Line { a, b } = sil.curve {
                let mut ranges = std::mem::take(&mut sil.ranges);
                for clip in &def.silhouette_clips {
                    ranges = clip.remaining(a, b, ranges);
                }
                sil.ranges = ranges;
            }
        }
    }
    if stopped.get() {
        return Err(HlrError::Cancelled);
    }
    Ok(Some((*fi, size, bound, sils)))
}

/// A track's screen samples and, per chord between them, the distance of the exact projected
/// curve from it (none when the track's placement is missing). Cancellation is polled at every
/// refinement pass.
fn screen_samples(t: &Track, ctx: &Ctx) -> Result<(Vec<(f64, [f64; 2])>, Vec<f64>), HlrError> {
    let (view, scale) = (&ctx.view, ctx.scale);
    let Some(p) = ctx.scene.get(t.placement) else {
        return Ok((Vec::new(), Vec::new()));
    };
    let c = t.c3();
    let mut ts: Vec<f64> = c
        .breaks()
        .into_iter()
        .filter(|x| *x > t.range[0] && *x < t.range[1])
        .collect();
    ts.push(t.range[0]);
    ts.push(t.range[1]);
    ts.sort_by(f64::total_cmp);
    let per = match c {
        C3::Line { .. } => 1,
        C3::Polyline(_) => 1,
        _ => 32,
    };
    let mut params = Vec::new();
    for w in ts.windows(2) {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
            continue;
        };
        for i in 0..per {
            params.push(a + (b - a) * i as f64 / per as f64);
        }
    }
    params.push(t.range[1]);
    let screen = |x: f64| view.screen(p.apply(c.at(x)));
    let mut samples: Vec<(f64, [f64; 2])> = params.into_iter().map(|x| (x, screen(x))).collect();
    // Halve chords of exact curves until their sag on screen is within the target, so
    // chords stand for the curve closely enough for coincidence and crossing tests.
    if !matches!(c, C3::Line { .. } | C3::Polyline(_)) {
        let target = 1e-7 * scale.max(1.);
        for _ in 0..12 {
            if ctx.cancelled() {
                return Err(HlrError::Cancelled);
            }
            let mut next = Vec::new();
            let mut split = false;
            for w in samples.windows(2) {
                let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
                    continue;
                };
                next.push(*a);
                let m = 0.5 * (a.0 + b.0);
                let q = screen(m);
                // A spline's piece is held by its control points' hull: a parameterisation
                // racing between samples cannot hide a swerve from the chord.
                let hull = c.hull([a.0, b.0]).map_or(0., |h| {
                    h.iter()
                        .map(|x| point_segment(view.screen(p.apply(*x)), a.1, b.1))
                        .fold(0., f64::max)
                });
                if point_segment(q, a.1, b.1).max(hull) > target && next.len() < 1 << 16 {
                    next.push((m, q));
                    split = true;
                }
            }
            if let Some(last) = samples.last() {
                next.push(*last);
            }
            samples = next;
            if !split {
                break;
            }
        }
    }
    // Chord sag on screen: exact for lines, measured at the middle for curves; a sampled
    // silhouette's chords stand for the true curve to within its measured deviation.
    // A fitted source record stands for the true curve to within its bound.
    let fitted = match t.acc {
        CurveAccuracy::Bounded {
            max_deviation_mm: tol,
        } => tol,
        _ => 0.,
    };
    if ctx.cancelled() {
        return Err(HlrError::Cancelled);
    }
    let sags = samples
        .windows(2)
        .map(|w| {
            fitted
                + match (c, w.first(), w.get(1)) {
                    (C3::Line { .. }, _, _) => 0.,
                    (C3::Polyline(_), _, _) => match t.acc {
                        CurveAccuracy::Sampled {
                            max_sample_deviation_mm: dev,
                        } => dev,
                        _ => 0.,
                    },
                    (_, Some(a), Some(b)) => {
                        let hull = c.hull([a.0, b.0]).map_or(0., |h| {
                            h.iter()
                                .map(|x| point_segment(view.screen(p.apply(*x)), a.1, b.1))
                                .fold(0., f64::max)
                        });
                        point_segment(view.screen(p.apply(c.at(0.5 * (a.0 + b.0)))), a.1, b.1)
                            .max(hull)
                    }
                    _ => 0.,
                }
        })
        .collect();
    Ok((samples, sags))
}

/// Where a track's curve crosses the sides of left-out faces' screen boxes, and the ends of the
/// chords whose curve enters a box that the chord misses. `checks` counts the candidate boxes
/// over all tracks, whichever thread looked: the shadow budget is for the whole call.
/// Cancellation is polled every 4096 chords and every 1024 boxes met.
fn shadow_cuts(
    t: &Track,
    ctx: &Ctx,
    shadows: &ShadowIndex,
    checks: &AtomicUsize,
) -> Result<Vec<f64>, HlrError> {
    let view = &ctx.view;
    let Some(pl) = ctx.scene.get(t.placement) else {
        return Ok(Vec::new());
    };
    let (mut near, mut cuts, mut met) = (Vec::new(), Vec::new(), 0usize);
    for (i, w) in t.samples.windows(2).enumerate() {
        if i % 4096 == 4095 && ctx.cancelled() {
            return Err(HlrError::Cancelled);
        }
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
            continue;
        };
        // The curve's own screen box between the two samples: it can reach past the chord,
        // across it or along it (a view along an arc's plane folds it back on itself).
        let (lo, hi) = screen_box(t.c3(), [a.0, b.0], pl, view);
        shadows.query(lo, hi, &mut near);
        if checks
            .fetch_add(near.len(), Ordering::Relaxed)
            .saturating_add(near.len())
            > 500_000_000
        {
            return Err(HlrError::Budget("shadow"));
        }
        for sh in near.iter().filter_map(|k| shadows.list.get(*k)) {
            // A chord can meet many boxes, each side found by bisection on the curve.
            met += 1;
            if met % 1024 == 0 && ctx.cancelled() {
                return Err(HlrError::Cancelled);
            }
            for (k, edge) in [
                (0usize, sh.lo[0]),
                (0, sh.hi[0]),
                (1, sh.lo[1]),
                (1, sh.hi[1]),
            ] {
                let (u, v) = (vec::at(a.1, k), vec::at(b.1, k));
                if (u - edge) * (v - edge) < 0. {
                    // Where the curve itself crosses the side, not its chord.
                    let side = |x: f64| {
                        view.screen(pl.apply(t.c3().at(x)))
                            .get(k)
                            .copied()
                            .unwrap_or(0.)
                            - edge
                    };
                    let (mut lo, mut hi) = (a.0, b.0);
                    for _ in 0..60 {
                        let mid = 0.5 * (lo + hi);
                        if (side(mid) < 0.) == (u - edge < 0.) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    cuts.push(0.5 * (lo + hi));
                }
            }
            // A curve that enters the box where its chord does not: its stretch becomes a
            // piece of its own, judged below.
            if overlaps(lo, hi, sh) && box_gap(a.1, b.1, sh.lo, sh.hi) > 0. {
                cuts.push(a.0);
                cuts.push(b.0);
            }
        }
    }
    Ok(cuts)
}

/// A track's pieces between its splits, classified, with their exact points and sag.
fn classify_track(t: &Track, ctx: &Ctx, shadows: &ShadowIndex) -> Result<Vec<Piece>, HlrError> {
    let (scene, view, scale) = (ctx.scene, &ctx.view, ctx.scale);
    let c = t.c3();
    let mut cuts = t.splits.clone();
    cuts.push(t.range[0]);
    cuts.push(t.range[1]);
    cuts.retain(|x| *x >= t.range[0] && *x <= t.range[1]);
    cuts.sort_by(f64::total_cmp);
    let span = t.range[1] - t.range[0];
    // Cuts merge when their parameters and their points are both close: nearby parameters
    // alone do not tell (a knot span narrower than 1e-10 of the range can carry most of a
    // circle), nor do equal points (a closed curve's two ends).
    cuts.dedup_by(|a, b| {
        *a == *b
            || ((*a - *b).abs() <= 1e-10 * span && c.at(*a).dist(c.at(*b)) <= 1e-9 * scale.max(1.))
    });
    let mut pieces: Vec<Piece> = Vec::new();
    for w in cuts.windows(2) {
        let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else {
            continue;
        };
        for (r, vis) in classify_range(t, a, b, ctx)? {
            let vis = if vis == Visibility::Visible && in_shadow(t, r, scene, view, shadows) {
                Visibility::Uncertain
            } else {
                vis
            };
            match pieces.last_mut() {
                Some(last)
                    if last.visibility == vis
                        && (last.t[1] - r[0]).abs() <= 1e-12 * span.max(1e-300) =>
                {
                    last.t[1] = r[1]
                }
                _ => pieces.push(Piece {
                    t: r,
                    visibility: vis,
                    covered: false,
                    geometry: Vec::new(),
                    accuracy: t.acc,
                    points: Vec::new(),
                    sag: 0.,
                }),
            }
        }
    }
    let p = scene
        .get(t.placement)
        .ok_or(HlrError::Invalid("placement"))?;
    // Two screen places closer than the coverage tolerance are already one place (`cover`).
    // A cut just short of a silhouette turn stays above the parameter and 3D merge, because
    // the screen gap is only the square of that parameter gap. Consecutive pieces that small
    // are one run. A run whose own screen box is still within the tolerance joins a neighbour
    // of the same visibility, or, when that would flip visibility, the piece before it (else the
    // piece after it) runs on over it, so the pieces still meet end to end and no end moves by
    // more than that box, not by one tolerance per piece. A
    // run that is larger than the tolerance is kept, and so is a track of only such pieces:
    // that is a short edge.
    let tol = 1e-7 + 1e-9 * scale;
    // The box includes an arc's extremes, so a fold whose ends meet is not small. A non-finite
    // box is not small.
    let screen_span = |range: [f64; 2]| {
        let (lo, hi) = screen_box(c, range, p, view);
        let d = det::hypot(hi[0] - lo[0], hi[1] - lo[1]);
        d.is_finite().then_some(d)
    };
    let tiny = |range: [f64; 2]| screen_span(range).is_some_and(|d| d <= tol);
    if !pieces.is_empty() && !pieces.iter().all(|piece| tiny(piece.t)) {
        let mut merged: Vec<Piece> = Vec::new();
        let mut pending: Option<f64> = None;
        let mut rest = pieces.into_iter().peekable();
        while let Some(mut piece) = rest.next() {
            if let Some(t0) = pending.take() {
                piece.t[0] = t0.min(piece.t[0]);
            }
            if !tiny(piece.t) {
                merged.push(piece);
                continue;
            }
            let mut run = Vec::new();
            run.push(piece);
            while rest.peek().is_some_and(|next| tiny(next.t)) {
                if let Some(next) = rest.next() {
                    run.push(next);
                }
            }
            let (Some(first), Some(last)) = (run.first(), run.last()) else {
                continue;
            };
            let span = [first.t[0], last.t[1]];
            let vis = first.visibility;
            let one_vis = run.iter().all(|item| item.visibility == vis);
            if !tiny(span) {
                merged.extend(run);
                continue;
            }
            if one_vis && merged.last().is_some_and(|prev| prev.visibility == vis) {
                if let Some(prev) = merged.last_mut() {
                    prev.t[0] = prev.t[0].min(span[0]);
                    prev.t[1] = prev.t[1].max(span[1]);
                }
            } else if one_vis && rest.peek().is_some_and(|next| next.visibility == vis) {
                pending = Some(span[0]);
            } else if let Some(prev) = merged.last_mut() {
                // Left out: the neighbour before it runs on over it, so the pieces still meet end
                // to end, with at most the run's own box (inside the tolerance) painted by it.
                prev.t[1] = prev.t[1].max(span[1]);
            } else {
                pending = Some(span[0]);
            }
        }
        pieces = merged;
    }
    let mut pieces = split_folded(pieces, c, p, view, &tiny, ctx)?;
    for piece in &mut pieces {
        let mut pts = vec![view.screen(p.apply(c.at(piece.t[0])))];
        pts.extend(
            t.samples
                .iter()
                .filter(|(x, _)| *x > piece.t[0] && *x < piece.t[1])
                .map(|(_, s)| *s),
        );
        pts.push(view.screen(p.apply(c.at(piece.t[1]))));
        piece.points = pts;
        piece.sag = t
            .samples
            .windows(2)
            .zip(&t.sags)
            .filter(|(w, _)| {
                w.get(1).is_some_and(|b| b.0 > piece.t[0])
                    && w.first().is_some_and(|a| a.0 < piece.t[1])
            })
            .map(|(_, sag)| *sag)
            .fold(0., f64::max);
    }
    Ok(pieces)
}

/// Where an arc seen edge-on turns back on screen, inside `range`: at base + k pi, where its
/// screen image `centre + U cos t + V sin t` along its line is furthest from the centre. None for
/// anything else. The rotation alone: a far translation would round the directions.
fn fold_cuts(c: &C3, range: [f64; 2], p: &Placement, view: &View) -> Vec<f64> {
    let C3::Arc { x, y, r, .. } = c else {
        return Vec::new();
    };
    let [rx, ry, rz] = p.rotation;
    let lin = |w: Vec3| view.screen(rx * w.x + ry * w.y + rz * w.z);
    let (u, v) = (lin(*x * r[0]), lin(*y * r[1]));
    let long = if det::hypot(u[0], u[1]) >= det::hypot(v[0], v[1]) {
        u
    } else {
        v
    };
    let len = det::hypot(long[0], long[1]);
    let cross = (u[0] * v[1] - u[1] * v[0]).abs();
    if !(len > 0. && cross <= 1e-12 * len * len) {
        return Vec::new();
    }
    let along = |w: [f64; 2]| (w[0] * long[0] + w[1] * long[1]) / len;
    let base = det::atan2(along(v), along(u));
    let pi = std::f64::consts::PI;
    let (lo, hi) = (range[0].min(range[1]), range[0].max(range[1]));
    if !(lo.is_finite() && hi.is_finite()) || hi - lo > 4. * pi {
        return Vec::new();
    }
    let first = ((lo - base) / pi).ceil();
    (0..6)
        .map(|k| base + (first + f64::from(k)) * pi)
        .filter(|t| *t > lo && *t < hi)
        .collect()
}

/// Cuts the hidden pieces of an arc seen edge-on where it turns back on screen and where the
/// other run has an end. Two parts of the line it folds onto are then either the same place or
/// apart, so `cover` can drop the second of a pair. Other pieces are returned as they are, and
/// a cut that would leave a part too small to see (`tiny`) is not made. The cuts are sorted
/// once and each piece takes its range of them; cancellation is polled every 4096 pieces.
fn split_folded(
    pieces: Vec<Piece>,
    c: &C3,
    p: &Placement,
    view: &View,
    tiny: &dyn Fn([f64; 2]) -> bool,
    ctx: &Ctx,
) -> Result<Vec<Piece>, HlrError> {
    let C3::Arc { x, y, r, .. } = c else {
        return Ok(pieces);
    };
    // On screen: centre + U cos t + V sin t, a straight line when U and V are parallel.
    // The rotation alone: a far translation would round the directions.
    let [rx, ry, rz] = p.rotation;
    let lin = |w: Vec3| view.screen(rx * w.x + ry * w.y + rz * w.z);
    let (u, v) = (lin(*x * r[0]), lin(*y * r[1]));
    let long = if det::hypot(u[0], u[1]) >= det::hypot(v[0], v[1]) {
        u
    } else {
        v
    };
    let len = det::hypot(long[0], long[1]);
    let cross = (u[0] * v[1] - u[1] * v[0]).abs();
    if !(len > 0. && cross <= 1e-12 * len * len) {
        return Ok(pieces);
    }
    // The turns are at base + k pi, and t and 2 base - t are one place.
    let along = |w: [f64; 2]| (w[0] * long[0] + w[1] * long[1]) / len;
    let base = det::atan2(along(v), along(u));
    let (pi, tau) = (std::f64::consts::PI, std::f64::consts::TAU);
    let hidden = |piece: &Piece| piece.visibility == Visibility::Hidden;
    let mut marks = vec![(base, pi)];
    for piece in pieces.iter().filter(|piece| hidden(piece)) {
        marks.extend(piece.t.map(|t| (2. * base - t, tau)));
    }
    // Every cut of every hidden piece, from the start of the first: an arc is at most one turn,
    // so three periods of any mark hold it.
    let lo = pieces
        .iter()
        .filter(|piece| hidden(piece))
        .map(|piece| piece.t[0])
        .fold(f64::INFINITY, f64::min);
    let mut all = Vec::new();
    for (at, period) in &marks {
        let first = ((lo - at) / period).ceil();
        all.extend((0..3).map(|k| at + (first + f64::from(k)) * period));
    }
    all.retain(|t| t.is_finite());
    all.sort_by(f64::total_cmp);
    let mut out = Vec::new();
    for (i, piece) in pieces.into_iter().enumerate() {
        if i % 4096 == 4095 && ctx.cancelled() {
            return Err(HlrError::Cancelled);
        }
        if !hidden(&piece) {
            out.push(piece);
            continue;
        }
        let [start, end] = piece.t;
        let (a, b) = (
            all.partition_point(|t| *t <= start),
            all.partition_point(|t| *t < end),
        );
        let mut from = start;
        for cut in all.get(a..b).unwrap_or_default().iter().copied() {
            if tiny([from, cut]) || tiny([cut, end]) {
                continue;
            }
            out.push(Piece {
                t: [from, cut],
                visibility: piece.visibility,
                covered: false,
                geometry: Vec::new(),
                accuracy: piece.accuracy,
                points: Vec::new(),
                sag: 0.,
            });
            from = cut;
        }
        out.push(Piece {
            t: [from, end],
            ..piece
        });
    }
    Ok(out)
}

/// The centre of the placed bodies' boxes, after checking the placements.
/// A left-out face's screen box and the depth of its nearest corner.
struct Shadow {
    lo: [f64; 2],
    hi: [f64; 2],
    near: f64,
}

fn shadow_boxes(
    defs: &[Prepared],
    scene: &[Placement],
    view: &View,
    left_out: &[Unsupported],
) -> Vec<Shadow> {
    let mut out = Vec::new();
    for u in left_out {
        let Some(p) = scene.get(u.placement) else {
            continue;
        };
        let Some(f) = defs.get(p.body).and_then(|d| d.faces.get(u.face)) else {
            continue;
        };
        let (mut lo, mut hi, mut near) = ([f64::MAX; 2], [f64::MIN; 2], f64::MAX);
        for k in 0..8 {
            let c = Vec3::new(
                if k & 1 == 0 { f.lo.x } else { f.hi.x },
                if k & 2 == 0 { f.lo.y } else { f.hi.y },
                if k & 4 == 0 { f.lo.z } else { f.hi.z },
            );
            let w = p.apply(c);
            let s = view.screen(w);
            lo = [lo[0].min(s[0]), lo[1].min(s[1])];
            hi = [hi[0].max(s[0]), hi[1].max(s[1])];
            near = near.min(w.dot(view.d));
        }
        out.push(Shadow { lo, hi, near });
    }
    out
}

/// Whether the piece `r` of a track may lie behind a left-out face, its own faces included (a
/// curled face can hide its own edge closer than the own-face margin).
fn in_shadow(
    t: &Track,
    r: [f64; 2],
    scene: &[Placement],
    view: &View,
    shadows: &ShadowIndex,
) -> bool {
    if shadows.list.is_empty() {
        return false;
    }
    let Some(p) = scene.get(t.placement) else {
        return false;
    };
    let c = t.c3();
    // The piece is cut at the boxes' sides and where its curve enters a box between samples:
    // it is in a box when its own screen box overlaps it and, for a piece holding samples, its
    // middle or one of those samples lies in it (its ends may sit on the side it was cut at).
    // Then it is in the shadow when its depth can pass the face's nearest point anywhere along
    // it: the bound comes from the curve itself (its control points' hull, an arc's reach),
    // not from samples, which a dip in depth that the screen does not show could fall between.
    let (lo, hi) = screen_box(c, r, p, view);
    let mut near = Vec::new();
    shadows.query(lo, hi, &mut near);
    if near.is_empty() {
        return false;
    }
    let inner: Vec<[f64; 2]> = t
        .samples
        .iter()
        .filter(|q| q.0 > r[0] && q.0 < r[1])
        .map(|q| q.1)
        .collect();
    let mid = view.screen(p.apply(c.at(0.5 * (r[0] + r[1]))));
    let deepest = depth_bound(c, r, p, view.d);
    near.iter().filter_map(|k| shadows.list.get(*k)).any(|sh| {
        let within = |s: &[f64; 2]| {
            s[0] >= sh.lo[0] && s[0] <= sh.hi[0] && s[1] >= sh.lo[1] && s[1] <= sh.hi[1]
        };
        deepest > sh.near
            && overlaps(lo, hi, sh)
            && (inner.is_empty() || within(&mid) || inner.iter().any(within))
    })
}

/// Whether the box `lo hi` and a shadow's box share some area.
fn overlaps(lo: [f64; 2], hi: [f64; 2], sh: &Shadow) -> bool {
    lo[0] < sh.hi[0] && hi[0] > sh.lo[0] && lo[1] < sh.hi[1] && hi[1] > sh.lo[1]
}

/// The screen box of the curve's part `r` placed by `p`: a line's ends, an arc's ends and its
/// extremes along each screen axis, the projected control points a spline's part depends on
/// (they hold it), a polyline's vertices.
fn screen_box(c: &C3, r: [f64; 2], p: &Placement, view: &View) -> ([f64; 2], [f64; 2]) {
    let s = |q: Vec3| view.screen(p.apply(q));
    let mut pts = vec![s(c.at(r[0])), s(c.at(r[1]))];
    match c {
        C3::Line { .. } => {}
        C3::Arc { x, y, r: rad, .. } => {
            // On screen: centre + U cos t + V sin t; each axis peaks where tan t = V_k / U_k.
            let lin = |w: Vec3| view.screen(p.apply(w) - p.translation);
            let (u, v) = (lin(*x * rad[0]), lin(*y * rad[1]));
            for k in 0..2 {
                let (Some(&uk), Some(&vk)) = (u.get(k), v.get(k)) else {
                    continue;
                };
                // The peaks at base + k pi from the first one past the part's start, wherever
                // its angles are counted from.
                let (base, pi) = (det::atan2(vk, uk), std::f64::consts::PI);
                let first = ((r[0] - base) / pi).ceil();
                for k in 0..8 {
                    let t = base + (first + k as f64) * pi;
                    if t >= r[1] {
                        break;
                    }
                    if t > r[0] {
                        pts.push(s(c.at(t)));
                    }
                }
            }
        }
        C3::Spline {
            degree,
            knots,
            points,
            ..
        } => match c.hull(r) {
            Some(h) => pts.extend(h.into_iter().map(s)),
            None => pts.extend(
                points
                    .iter()
                    .enumerate()
                    .filter(|(i, h)| {
                        h[3] > 0.
                            && knots
                                .get(*i)
                                .zip(knots.get(i + degree + 1))
                                .is_some_and(|(lo, hi)| *lo < r[1] && *hi > r[0])
                    })
                    .map(|(_, h)| s(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]))),
            ),
        },
        C3::Polyline(v) => pts.extend(
            v.iter()
                .enumerate()
                .filter(|(i, _)| (*i as f64) > r[0] && (*i as f64) < r[1])
                .map(|(_, q)| s(*q)),
        ),
    }
    let lo = pts
        .iter()
        .fold([f64::MAX; 2], |m, q| [m[0].min(q[0]), m[1].min(q[1])]);
    let hi = pts
        .iter()
        .fold([f64::MIN; 2], |m, q| [m[0].max(q[0]), m[1].max(q[1])]);
    (lo, hi)
}

/// Left-out faces' boxes on a uniform screen grid, so a curve meets only those near it.
struct ShadowIndex {
    list: Vec<Shadow>,
    lo: [f64; 2],
    hi: [f64; 2],
    cell: [f64; 2],
    n: usize,
    buckets: Vec<Vec<usize>>,
}

impl ShadowIndex {
    fn new(list: Vec<Shadow>) -> Result<ShadowIndex, HlrError> {
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for sh in &list {
            lo = [lo[0].min(sh.lo[0]), lo[1].min(sh.lo[1])];
            hi = [hi[0].max(sh.hi[0]), hi[1].max(sh.hi[1])];
        }
        let n = ((list.len() as f64).sqrt().ceil() as usize).clamp(1, 1024);
        let cell = [
            ((hi[0] - lo[0]) / n as f64).max(1e-12),
            ((hi[1] - lo[1]) / n as f64).max(1e-12),
        ];
        let mut index = ShadowIndex {
            list: Vec::new(),
            lo,
            hi,
            cell,
            n,
            buckets: vec![Vec::new(); n * n],
        };
        let mut entries = 0usize;
        for (k, sh) in list.iter().enumerate() {
            let (a, b) = (index.cell_of(sh.lo), index.cell_of(sh.hi));
            entries = entries.saturating_add((b[0] - a[0] + 1).saturating_mul(b[1] - a[1] + 1));
            if entries > 50_000_000 {
                return Err(HlrError::Budget("shadow grid"));
            }
            for y in a[1]..=b[1] {
                for x in a[0]..=b[0] {
                    if let Some(bucket) = index.buckets.get_mut(y * n + x) {
                        bucket.push(k);
                    }
                }
            }
        }
        index.list = list;
        Ok(index)
    }

    fn cell_of(&self, p: [f64; 2]) -> [usize; 2] {
        let f = |k: usize| {
            vec::clamp_to(
                ((vec::at(p, k) - vec::at(self.lo, k)) / vec::at(self.cell, k)).floor(),
                0.,
                (self.n - 1) as f64,
            ) as usize
        };
        [f(0), f(1)]
    }

    /// The boxes in the cells the box `lo hi` touches, each once.
    fn query(&self, lo: [f64; 2], hi: [f64; 2], out: &mut Vec<usize>) {
        out.clear();
        if self.list.is_empty()
            || hi[0] < self.lo[0]
            || hi[1] < self.lo[1]
            || lo[0] > self.hi[0]
            || lo[1] > self.hi[1]
        {
            return;
        }
        let (a, b) = (self.cell_of(lo), self.cell_of(hi));
        for y in a[1]..=b[1] {
            for x in a[0]..=b[0] {
                if let Some(bucket) = self.buckets.get(y * self.n + x) {
                    out.extend_from_slice(bucket);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
    }
}

/// An upper bound of the depth along `d` of the curve's part `r` placed by `p`: a line's ends,
/// an arc's centre plus its reach, the projected control points a spline's part depends on
/// (its weights are positive, so the part lies in their hull), a polyline's vertices.
fn depth_bound(c: &C3, r: [f64; 2], p: &Placement, d: Vec3) -> f64 {
    let depth = |q: Vec3| p.apply(q).dot(d);
    match c {
        C3::Line { .. } => depth(c.at(r[0])).max(depth(c.at(r[1]))),
        C3::Arc {
            o, x, y, r: rad, ..
        } => {
            let dl = p.local_dir(d);
            depth(*o) + det::hypot(rad[0] * x.dot(dl), rad[1] * y.dot(dl))
        }
        C3::Spline {
            degree,
            knots,
            points,
            ..
        } => match c.hull(r) {
            Some(h) => h.into_iter().map(depth).fold(f64::MIN, f64::max),
            None => points
                .iter()
                .enumerate()
                .filter(|(i, h)| {
                    h[3] > 0.
                        && knots
                            .get(*i)
                            .zip(knots.get(i + degree + 1))
                            .is_some_and(|(lo, hi)| *lo < r[1] && *hi > r[0])
                })
                .map(|(_, h)| depth(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])))
                .fold(f64::MIN, f64::max),
        }
        .max(depth(c.at(r[0])))
        .max(depth(c.at(r[1]))),
        C3::Polyline(pts) => pts
            .iter()
            .enumerate()
            .filter(|(i, _)| (*i as f64) > r[0] && (*i as f64) < r[1])
            .map(|(_, q)| depth(*q))
            .fold(depth(c.at(r[0])).max(depth(c.at(r[1]))), f64::max),
    }
}

/// Distance between the segment `a b` and the box `lo hi` (zero when they meet).
fn box_gap(a: [f64; 2], b: [f64; 2], lo: [f64; 2], hi: [f64; 2]) -> f64 {
    let inside = |p: [f64; 2]| p[0] >= lo[0] && p[0] <= hi[0] && p[1] >= lo[1] && p[1] <= hi[1];
    if inside(a) || inside(b) {
        return 0.;
    }
    let corners = [
        [lo[0], lo[1]],
        [hi[0], lo[1]],
        [hi[0], hi[1]],
        [lo[0], hi[1]],
    ];
    let crosses = (0..4).any(|k| {
        let (Some(c), Some(d)) = (corners.get(k), corners.get((k + 1) % 4)) else {
            return false;
        };
        let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
            (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
        };
        side(a, b, *c) * side(a, b, *d) <= 0. && side(*c, *d, a) * side(*c, *d, b) <= 0.
    });
    if crosses {
        return 0.;
    }
    let to_box = |p: [f64; 2]| {
        let dx = (lo[0] - p[0]).max(p[0] - hi[0]).max(0.);
        let dy = (lo[1] - p[1]).max(p[1] - hi[1]).max(0.);
        det::hypot(dx, dy)
    };
    let corner_gap = corners
        .iter()
        .map(|q| point_segment(*q, a, b))
        .fold(f64::MAX, f64::min);
    to_box(a).min(to_box(b)).min(corner_gap)
}

fn scene_centre(defs: &[Prepared], scene: &[Placement]) -> Result<Vec3, HlrError> {
    let (mut lo, mut hi) = (
        Vec3::new(f64::MAX, f64::MAX, f64::MAX),
        Vec3::new(f64::MIN, f64::MIN, f64::MIN),
    );
    for p in scene {
        if !p.rigid() {
            return Err(HlrError::Invalid(
                "placement (not a rotation and translation)",
            ));
        }
        let def = defs
            .get(p.body)
            .ok_or(HlrError::Invalid("placement body index"))?;
        for k in 0..8 {
            let c = Vec3::new(
                if k & 1 == 0 { def.lo.x } else { def.hi.x },
                if k & 2 == 0 { def.lo.y } else { def.hi.y },
                if k & 4 == 0 { def.lo.z } else { def.hi.z },
            );
            let w = p.apply(c + def.offset);
            if !(w.x.abs() <= MAX_COORDINATE
                && w.y.abs() <= MAX_COORDINATE
                && w.z.abs() <= MAX_COORDINATE)
            {
                return Err(HlrError::Invalid("scene extent"));
            }
            lo = lo.min(w);
            hi = hi.max(w);
        }
    }
    let c = if scene.is_empty() {
        Vec3::ZERO
    } else {
        (lo + hi) * 0.5
    };
    if c.is_finite() {
        Ok(c)
    } else {
        Err(HlrError::Invalid("scene extent"))
    }
}

fn shift_seg(g: Seg2, d: [f64; 2]) -> Seg2 {
    let m = |v: Vec2| Vec2::new(v.x + d[0], v.y + d[1]);
    match g {
        Seg2::Line { a, b } => Seg2::Line { a: m(a), b: m(b) },
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center: m(center),
            radius,
            start,
            sweep,
        },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
            p0: m(p0),
            p1: m(p1),
            p2: m(p2),
            p3: m(p3),
        },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic {
            a: m(a),
            apex: m(apex),
            b: m(b),
            w,
        },
        Seg2::Bezier { n, p } => Seg2::Bezier { n, p: p.map(m) },
    }
}

/// `accuracy` of a curve drawn on a surface that may lie `bound` from what its face is, widened
/// by `bound`: each point drawn is the image of a point of that surface, and the face's point at
/// the same parameters is within `bound` of it, so the curve lies within its deviation plus
/// `bound` of the face's own image. For an outline that bounds how far the line lies from the
/// face's image, not from the face's own outline, which a bound on positions alone does not
/// place. An exact curve on such a surface is bounded by `bound`; nothing changes where `bound`
/// is 0.
fn widened(accuracy: CurveAccuracy, bound: f64) -> CurveAccuracy {
    if !(bound > 0.) {
        return accuracy;
    }
    match accuracy {
        CurveAccuracy::Analytic => CurveAccuracy::Bounded {
            max_deviation_mm: bound,
        },
        CurveAccuracy::Bounded { max_deviation_mm } => CurveAccuracy::Bounded {
            max_deviation_mm: max_deviation_mm + bound,
        },
        CurveAccuracy::Sampled {
            max_sample_deviation_mm,
        } => CurveAccuracy::Sampled {
            max_sample_deviation_mm: max_sample_deviation_mm + bound,
        },
    }
}

/// A circle or ellipse seen edge-on is one straight line on paper, but its pieces come out of
/// [`classify_track`] and [`cover`] as they lie along the curve: one each side of its seam, and
/// the far half's pieces lying over the near half's (#19078). On paper a point of that line is the
/// image of two points of the curve, and it is drawn as the more visible of them. So the line's
/// uncovered pieces are laid on it as intervals, joined per visibility (Visible over Uncertain over
/// Hidden, each less the ones above it), and drawn as one piece per run. Covered pieces stay as
/// they are; a line that is not one straight line of uncovered segments is left alone.
fn join_edge_on(line: &mut Line, tol: f64) {
    type Span<'a> = (f64, f64, &'a Piece);
    // Each visibility's union, runs closer than `tol` joined, each run with the piece that lies
    // most along it (whose other fields it keeps).
    fn union<'a>(mut list: Vec<Span<'a>>, tol: f64) -> Vec<Span<'a>> {
        list.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut out: Vec<(f64, f64, &'a Piece, f64)> = Vec::new();
        for (lo, hi, piece) in list {
            match out.last_mut() {
                Some(run) if lo <= run.1 + tol => {
                    if hi - lo > run.3 {
                        run.2 = piece;
                        run.3 = hi - lo;
                    }
                    run.1 = run.1.max(hi);
                }
                _ => out.push((lo, hi, piece, hi - lo)),
            }
        }
        out.into_iter()
            .map(|(lo, hi, piece, _)| (lo, hi, piece))
            .collect()
    }
    // `runs` less every run of `above`, parts no longer than `tol` dropped.
    fn less<'a>(runs: Vec<Span<'a>>, above: &[Span<'_>], tol: f64) -> Vec<Span<'a>> {
        let mut out = Vec::new();
        for (lo, hi, piece) in runs {
            let mut rest = vec![(lo, hi)];
            for &(alo, ahi, _) in above {
                rest = rest
                    .into_iter()
                    .flat_map(|(l, h)| {
                        if ahi <= l || alo >= h {
                            vec![(l, h)]
                        } else {
                            vec![(l, alo.max(l)), (ahi.min(h), h)]
                        }
                    })
                    .filter(|(l, h)| h - l > tol)
                    .collect();
            }
            out.extend(rest.into_iter().map(|(l, h)| (l, h, piece)));
        }
        out
    }
    let segment = |piece: &Piece| match piece.geometry.as_slice() {
        [Seg2::Line { a, b }] => Some((*a, *b)),
        _ => None,
    };
    // The uncovered pieces with their segments; any other shape leaves the line as it is.
    let mut open: Vec<(&Piece, Vec2, Vec2)> = Vec::new();
    for piece in line.pieces.iter().filter(|p| !p.covered) {
        let Some((a, b)) = segment(piece) else {
            return;
        };
        open.push((piece, a, b));
    }
    if open.len() < 2 {
        return;
    }
    // The line they lie on: through the longest segment.
    let len = |a: Vec2, b: Vec2| det::hypot(b.x - a.x, b.y - a.y);
    let Some(&(_, a, b)) = open
        .iter()
        .max_by(|x, y| len(x.1, x.2).total_cmp(&len(y.1, y.2)))
    else {
        return;
    };
    let length = len(a, b);
    if !(length > tol) {
        return;
    }
    let dir = Vec2::new((b.x - a.x) / length, (b.y - a.y) / length);
    let along = |q: Vec2| (q.x - a.x) * dir.x + (q.y - a.y) * dir.y;
    let off = |q: Vec2| ((q.x - a.x) * dir.y - (q.y - a.y) * dir.x).abs();
    let (mut visible, mut uncertain, mut hidden) = (Vec::new(), Vec::new(), Vec::new());
    for &(piece, p, q) in &open {
        if off(p) > tol || off(q) > tol {
            return;
        }
        let (s0, s1) = (along(p), along(q));
        let span = (s0.min(s1), s0.max(s1), piece);
        match piece.visibility {
            Visibility::Visible => visible.push(span),
            Visibility::Uncertain => uncertain.push(span),
            Visibility::Hidden => hidden.push(span),
        }
    }
    let visible = union(visible, tol);
    let uncertain = less(union(uncertain, tol), &visible, tol);
    let mut above = visible.clone();
    above.extend(uncertain.iter().copied());
    let hidden = less(union(hidden, tol), &above, tol);
    let at = |s: f64| Vec2::new(a.x + dir.x * s, a.y + dir.y * s);
    let mut pieces: Vec<Piece> = line.pieces.iter().filter(|p| p.covered).cloned().collect();
    pieces.extend(
        visible
            .into_iter()
            .chain(uncertain)
            .chain(hidden)
            .map(|(lo, hi, piece)| {
                let (p, q) = (at(lo), at(hi));
                Piece {
                    geometry: vec![Seg2::Line { a: p, b: q }],
                    points: vec![[p.x, p.y], [q.x, q.y]],
                    sag: 0.,
                    ..piece.clone()
                }
            }),
    );
    pieces.sort_by(|x, y| x.t[0].total_cmp(&y.t[0]));
    line.pieces = pieces;
}

/// A piece's screen geometry: a line for a straight source, exact conic arcs for a circle or
/// ellipse (an orthographic projection is affine, so it maps them to ellipses exactly), chords
/// between its exact points otherwise.
fn piece_geometry(
    t: &Track,
    piece: &Piece,
    p: &Placement,
    view: &View,
) -> (Vec<Seg2>, CurveAccuracy) {
    let c = t.c3();
    let s = |q: Vec3| {
        let v = view.screen(p.apply(q));
        Vec2::new(v[0], v[1])
    };
    let chords = || {
        let segs: Vec<Seg2> = piece
            .points
            .windows(2)
            .filter_map(|w| {
                Some(Seg2::Line {
                    a: Vec2::from(*w.first()?),
                    b: Vec2::from(*w.get(1)?),
                })
            })
            .collect();
        (
            segs,
            CurveAccuracy::Sampled {
                max_sample_deviation_mm: piece.sag,
            },
        )
    };
    match c {
        C3::Line { .. } if t.acc == CurveAccuracy::Analytic => (
            vec![Seg2::Line {
                a: s(c.at(piece.t[0])),
                b: s(c.at(piece.t[1])),
            }],
            CurveAccuracy::Analytic,
        ),
        _ if t.acc == CurveAccuracy::Analytic => {
            // A circle or ellipse: o + u cos(a) + v sin(a), sampled at the piece's angles.
            let frame = match c {
                C3::Arc { o, x, y, r, .. } => Some((*o, *x * r[0], *y * r[1], true)),
                _ => as_circle(c, 1e-9).and_then(|(centre, normal, r)| {
                    let e1 = (c.at(t.range[0]) - centre).normalized()?;
                    Some((centre, e1 * r, normal.cross(e1) * r, false))
                }),
            };
            let Some((o, u, v, param_is_angle)) = frame else {
                return chords();
            };
            let angle = |x: f64| {
                if param_is_angle {
                    return x;
                }
                let w = c.at(x) - o;
                det::atan2(w.dot(v), w.dot(u))
            };
            // The angle turned from the piece's start to its end: the way it turns, certified
            // all along it (C3::turn_sign; a piece that turns back, or one that cannot be
            // certified, is drawn as chords), and its end angles fix the turn, however unevenly
            // it is parameterised. A whole closed edge turns a full circle.
            let (a0, a1) = if param_is_angle {
                (piece.t[0], piece.t[1])
            } else {
                let tau = std::f64::consts::TAU;
                let wrap =
                    |d: f64| (d + std::f64::consts::PI).rem_euclid(tau) - std::f64::consts::PI;
                let (t0, t1) = (piece.t[0], piece.t[1]);
                let span = (t.range[1] - t.range[0]).abs();
                let a0 = angle(t0);
                let ends = angle(t1) - a0;
                let dir = match c.turn_sign([t0, t1], o, u, v) {
                    Some(d) if d != 0. => d,
                    // It does not turn at all: a point-like piece, unless its ends differ.
                    Some(_) if wrap(ends).abs() <= 1e-9 => 1.,
                    _ => return chords(),
                };
                let mut turn = (dir * ends).rem_euclid(tau);
                let whole = t0 <= t.range[0] + 1e-12 * span
                    && t1 >= t.range[1] - 1e-12 * span
                    && c.at(t.range[0]).dist(c.at(t.range[1])) <= 1e-9 * u.len();
                if whole && (turn < 1e-9 || turn > tau - 1e-9) {
                    turn = tau;
                }
                (a0, a0 + dir * turn)
            };
            // A circle or ellipse seen edge-on projects to an exact straight line on the
            // orthographic screen (`u2` and `v2` collinear). Emit the exact interval `[s_min, s_max]`
            // covered along that line (bounded by `a0`, `a1`, and any interior extrema `phi + kπ`)
            // as one analytic segment instead of folded overlapping pieces or degenerate collinear
            // conics (which downstream would chord and downgrade from `CurveAccuracy::Analytic`).
            let o2 = s(o);
            let u2 = Vec2::from(view.screen(p.world_dir(u)));
            let v2 = Vec2::from(view.screen(p.world_dir(v)));
            let u2_len2 = u2.x * u2.x + u2.y * u2.y;
            let v2_len2 = v2.x * v2.x + v2.y * v2.y;
            let scale2 = u2_len2 + v2_len2;
            let cross = (u2.x * v2.y - u2.y * v2.x).abs();
            if scale2 > 0. && cross <= 1e-12 * scale2 {
                let basis = if u2_len2 >= v2_len2 { u2 } else { v2 };
                let basis_len = det::hypot(basis.x, basis.y);
                if basis_len > 0. {
                    if !(a0.is_finite() && a1.is_finite()) {
                        return chords();
                    }
                    let dir = Vec2::new(basis.x / basis_len, basis.y / basis_len);
                    let cu = u2.x * dir.x + u2.y * dir.y;
                    let cv = v2.x * dir.x + v2.y * dir.y;
                    let amp = det::hypot(cu, cv);
                    let phi = det::atan2(cv, cu);
                    let along = |a: f64| cu * det::cos(a) + cv * det::sin(a);
                    let at = |t: f64| Vec2::new(o2.x + dir.x * t, o2.y + dir.y * t);
                    let (lo, hi) = if a0 <= a1 { (a0, a1) } else { (a1, a0) };
                    let s0 = along(a0);
                    let s1 = along(a1);
                    let (mut s_min, mut s_max) = if s0 <= s1 { (s0, s1) } else { (s1, s0) };
                    if hi - lo >= std::f64::consts::TAU {
                        // A span of one full turn or more (e.g. `[0, 20π]`) covers the entire
                        // projected diameter `[-amp, +amp]`.
                        s_min = -amp;
                        s_max = amp;
                    } else if hi - lo > 2e-12 {
                        let pi = std::f64::consts::PI;
                        let lo_k = ((lo - phi) / pi).floor();
                        let hi_k = ((hi - phi) / pi).ceil();
                        if !(lo_k.is_finite()
                            && hi_k.is_finite()
                            && hi_k >= lo_k
                            && hi_k - lo_k <= 4.)
                        {
                            return chords();
                        }
                        let count = (hi_k - lo_k) as u32;
                        for step in 0..=count {
                            let e = phi + (lo_k + f64::from(step)) * pi;
                            if e > lo && e < hi {
                                let se = along(e);
                                s_min = s_min.min(se);
                                s_max = s_max.max(se);
                            }
                        }
                    }
                    let (a, b) = if s0 <= s1 {
                        (at(s_min), at(s_max))
                    } else {
                        (at(s_max), at(s_min))
                    };
                    if s_max - s_min <= 1e-12 * amp {
                        return (vec![Seg2::Line { a, b: a }], CurveAccuracy::Analytic);
                    }
                    return (vec![Seg2::Line { a, b }], CurveAccuracy::Analytic);
                }
            }
            let pieces = ((a1 - a0).abs() / std::f64::consts::FRAC_PI_2)
                .ceil()
                .max(1.) as usize;
            let at = |a: f64| o + u * det::cos(a) + v * det::sin(a);
            let mut out = Vec::new();
            for k in 0..pieces {
                let (b0, b1) = (
                    a0 + (a1 - a0) * k as f64 / pieces as f64,
                    a0 + (a1 - a0) * (k + 1) as f64 / pieces as f64,
                );
                let (m, h) = (0.5 * (b0 + b1), 0.5 * (b1 - b0));
                let w = det::cos(h);
                if w <= 1e-12 {
                    return chords();
                }
                out.push(Seg2::Conic {
                    a: s(at(b0)),
                    apex: s(o + (u * det::cos(m) + v * det::sin(m)) / w),
                    b: s(at(b1)),
                    w,
                });
            }
            (out, CurveAccuracy::Analytic)
        }
        _ => chords(),
    }
}

/// A cell of the crossing grid holding more chords than this finds its pairs through a finer
/// grid of its own ([`crossings`]): below it, testing every pair costs less than the grid.
const CROWDED: usize = 32;
/// The groups crossings are gathered in by pair, each on its own worker ([`crossings`]).
const PAIR_GROUPS: usize = 64;
/// A crossing of two tracks: the first track, its chord and the fraction along it, then the
/// second track's.
type Crossing = (usize, usize, f64, usize, usize, f64);
/// The entries a crowded cell's finer grid holds at most, for each chord on it.
const CROWD_ENTRIES: usize = 16;

/// Finds where projected tracks cross or touch and records the split parameters on both, but
/// for pairs of two tracks `needed` leaves out ([`crossings_past_of`]; empty needs every track).
/// Says how many crossings it found, and how many pairs of chords it tested for one.
fn crossings(tracks: &mut [Track], ctx: &Ctx, needed: &[bool]) -> Result<(usize, usize), HlrError> {
    crossings_past_of(tracks, ctx, CROWDED, true, needed)
}

/// [`crossings`], a cell holding more than `crowded` chords finding its pairs through a finer
/// grid of its own, and with `together` no chord tested against a chord of another curve that
/// lies on its own from end to end: the same splits whatever the two are, but for those at a
/// curve's own ends, which the tests check against testing every pair of every cell.
#[cfg(test)]
fn crossings_past(
    tracks: &mut [Track],
    ctx: &Ctx,
    crowded: usize,
    together: bool,
) -> Result<(usize, usize), HlrError> {
    crossings_past_of(tracks, ctx, crowded, together, &[])
}

/// [`crossings_past`] with no chord of a track `needed` leaves out (`false`) tested against
/// another such chord: their crossings would cut only pieces nothing reads. A pair with a needed
/// track is tested as before, so a needed track gets the same splits. An empty `needed` needs
/// every track.
fn crossings_past_of(
    tracks: &mut [Track],
    ctx: &Ctx,
    crowded: usize,
    together: bool,
    needed: &[bool],
) -> Result<(usize, usize), HlrError> {
    struct Seg {
        track: usize,
        /// Whether the track's crossings are needed (see [`crossings_past_of`]).
        needed: bool,
        i: usize,
        a: [f64; 2],
        b: [f64; 2],
        lo: [f64; 2],
        hi: [f64; 2],
        sag: f64,
        straight: bool,
        /// The grid cells it was put in: first and last column and row.
        cells: [usize; 4],
    }
    /// The chords of one crowded cell on a finer grid of the cell's own (see [`CROWDED`]).
    struct Crowd {
        /// Per chord of the cell, by its place in the cell's list: the finer cells its box
        /// covers (first and last column and row), or none for a chord that reaches into
        /// another cell.
        fine: Vec<Option<[usize; 4]>>,
        /// The finer grid's cells per side.
        m: usize,
        /// Per finer cell, the places of the chords in it, ascending.
        cells: Vec<Vec<usize>>,
        /// The places of the chords that reach into another cell, ascending.
        wide: Vec<usize>,
    }
    impl Crowd {
        /// The places after `k` of the fine-cell chords that chord `k` must be tested against,
        /// ascending, into `out`. Callers merge this with `&self.wide[wide_from..]` without
        /// copying or re-sorting `self.wide`.
        fn fine_partners(&self, k: usize, own: [usize; 4], out: &mut Vec<usize>) {
            out.clear();
            let single = own[0] == own[2] && own[1] == own[3];
            for y in own[1]..=own[3] {
                for x in own[0]..=own[2] {
                    let Some(cell) = self.cells.get(y * self.m + x) else {
                        continue;
                    };
                    let from = cell.partition_point(|l| *l <= k);
                    for &l in cell.get(from..).unwrap_or_default() {
                        // Two boxes sharing several finer cells meet in the first of them.
                        if let Some(Some(other)) = self.fine.get(l) {
                            if own[0].max(other[0]) == x && own[1].max(other[1]) == y {
                                out.push(l);
                            }
                        }
                    }
                }
            }
            if !single && out.len() > 1 {
                out.sort_unstable();
            }
        }

        /// Whether chords `k` and `l` of the cell are tested against each other: one reaches
        /// into another cell, or their boxes share a finer cell.
        fn meets(&self, k: usize, l: usize) -> bool {
            match (self.fine.get(k), self.fine.get(l)) {
                (Some(Some(a)), Some(Some(b))) => {
                    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
                }
                _ => true,
            }
        }

        /// How many places chord `k` is tested against, without allocating or sorting.
        fn count(&self, k: usize, len: usize) -> usize {
            let Some(Some(own)) = self.fine.get(k) else {
                return len.saturating_sub(k + 1);
            };
            let mut n = 0usize;
            for y in own[1]..=own[3] {
                for x in own[0]..=own[2] {
                    let Some(cell) = self.cells.get(y * self.m + x) else {
                        continue;
                    };
                    let from = cell.partition_point(|l| *l <= k);
                    for &l in cell.get(from..).unwrap_or_default() {
                        if let Some(Some(other)) = self.fine.get(l) {
                            if own[0].max(other[0]) == x && own[1].max(other[1]) == y {
                                n += 1;
                            }
                        }
                    }
                }
            }
            let from = self.wide.partition_point(|l| *l <= k);
            n.saturating_add(self.wide.len().saturating_sub(from))
        }
    }
    let mut segs = Vec::new();
    // Where each track's segments start in `segs`.
    let mut first_seg = Vec::new();
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for (ti, t) in tracks.iter().enumerate() {
        first_seg.push(segs.len());
        let straight = matches!(t.c3(), C3::Line { .. });
        for (i, w) in t.samples.windows(2).enumerate() {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
                continue;
            };
            let slo = [a.1[0].min(b.1[0]), a.1[1].min(b.1[1])];
            let shi = [a.1[0].max(b.1[0]), a.1[1].max(b.1[1])];
            lo = [lo[0].min(slo[0]), lo[1].min(slo[1])];
            hi = [hi[0].max(shi[0]), hi[1].max(shi[1])];
            segs.push(Seg {
                track: ti,
                needed: needed.get(ti) != Some(&false),
                i,
                a: a.1,
                b: b.1,
                lo: slo,
                hi: shi,
                sag: t.sags.get(i).copied().unwrap_or(0.),
                straight,
                cells: [0; 4],
            });
        }
    }
    if segs.is_empty() {
        return Ok((0, 0));
    }
    let n = ((segs.len() as f64).sqrt().ceil() as usize).clamp(1, 512);
    let cell = [
        ((hi[0] - lo[0]) / n as f64).max(1e-12),
        ((hi[1] - lo[1]) / n as f64).max(1e-12),
    ];
    let idx = |p: [f64; 2]| -> (usize, usize) {
        (
            vec::clamp_to(((p[0] - lo[0]) / cell[0]).floor(), 0., (n - 1) as f64) as usize,
            vec::clamp_to(((p[1] - lo[1]) / cell[1]).floor(), 0., (n - 1) as f64) as usize,
        )
    };
    let mut grid: Vec<Vec<usize>> = vec![Vec::new(); n * n];
    let mut entries = 0usize;
    for (si, s) in segs.iter_mut().enumerate() {
        if si % 65536 == 0 && ctx.cancelled() {
            return Err(HlrError::Cancelled);
        }
        let g = s.sag + 1e-9 * ctx.scale;
        let (a, b) = (
            idx([s.a[0].min(s.b[0]) - g, s.a[1].min(s.b[1]) - g]),
            idx([s.a[0].max(s.b[0]) + g, s.a[1].max(s.b[1]) + g]),
        );
        entries = entries.saturating_add((b.0 - a.0 + 1).saturating_mul(b.1 - a.1 + 1));
        if entries > 50_000_000 {
            return Err(HlrError::Budget("crossing grid"));
        }
        s.cells = [a.0, a.1, b.0, b.1];
        for y in a.1..=b.1 {
            for x in a.0..=b.0 {
                if let Some(c) = grid.get_mut(y * n + x) {
                    c.push(si);
                }
            }
        }
    }
    // A crowded cell's chords on a finer grid of its own. The grid's cells are sized from the
    // number of chords over the whole scene, while a chord's length follows from its curve's
    // sag: a small curved feature puts hundreds of chords in one cell, far shorter than the
    // cell, and every pair of them was tested. Franklin's analysis of the uniform grid has the
    // cost linear in the chords and their crossings when a cell is about a chord long, and
    // leaves data that are denser in places to a hierarchy (W. R. Franklin, Adaptive grids for
    // geometric operations, Auto-Carto 6). So the chords that lie wholly in a crowded cell are
    // put on a grid of that cell alone, about a chord across, and two of them are tested only
    // when their boxes share one of its cells. A box holds its chord grown by the chord's sag
    // and the tolerance, as the scene's grid has it; two chords whose boxes are apart are
    // farther apart than their sags and the tolerance together, so they neither cross, touch,
    // coincide nor come within reach of each other's curves, and testing them found nothing.
    let crowd_of = |x: usize, y: usize, cellv: &[usize]| -> Option<Crowd> {
        if cellv.len() <= crowded {
            return None;
        }
        let inside = |s: &Seg| s.cells == [x, y, x, y];
        let count = cellv
            .iter()
            .filter(|i| segs.get(**i).is_some_and(inside))
            .count();
        let m = ((count as f64).sqrt().ceil() as usize).clamp(1, 256);
        let origin = [lo[0] + x as f64 * cell[0], lo[1] + y as f64 * cell[1]];
        let fine = [cell[0] / m as f64, cell[1] / m as f64];
        let at = |p: [f64; 2]| -> (usize, usize) {
            (
                vec::clamp_to(((p[0] - origin[0]) / fine[0]).floor(), 0., (m - 1) as f64) as usize,
                vec::clamp_to(((p[1] - origin[1]) / fine[1]).floor(), 0., (m - 1) as f64) as usize,
            )
        };
        let mut crowd = Crowd {
            fine: Vec::new(),
            m,
            cells: vec![Vec::new(); m * m],
            wide: Vec::new(),
        };
        // The finer grid is worth its room only while a chord is about a finer cell long. Chords
        // that each cover many finer cells (long ones lying on each other inside one cell) gain
        // nothing from it and would fill it without bound: past this many entries the cell
        // tests every pair, as it always did.
        let most = count.saturating_mul(CROWD_ENTRIES);
        let mut entries = 0usize;
        for (k, i) in cellv.iter().enumerate() {
            let own = segs.get(*i).filter(|s| inside(s)).map(|s| {
                let g = s.sag + 1e-9 * ctx.scale;
                let (a, b) = (
                    at([s.a[0].min(s.b[0]) - g, s.a[1].min(s.b[1]) - g]),
                    at([s.a[0].max(s.b[0]) + g, s.a[1].max(s.b[1]) + g]),
                );
                [a.0, a.1, b.0, b.1]
            });
            match own {
                Some(own) => {
                    entries = entries
                        .saturating_add((own[2] - own[0] + 1).saturating_mul(own[3] - own[1] + 1));
                    if entries > most {
                        return None;
                    }
                    for fy in own[1]..=own[3] {
                        for fx in own[0]..=own[2] {
                            if let Some(c) = crowd.cells.get_mut(fy * m + fx) {
                                c.push(k);
                            }
                        }
                    }
                }
                None => crowd.wide.push(k),
            }
            crowd.fine.push(own);
        }
        Some(crowd)
    };
    // Curves that lie on each other from end to end, chord for chord: one part placed several
    // times behind itself, a plate's top and bottom outlines seen from above, aligned holes
    // seen along their axis. Two such curves cross nowhere in particular. Their chords either
    // lie on each other, which is no crossing, or touch where both curves go on together,
    // which is none either; what is left is where the curves end, and a curve is cut at its
    // own ends anyway. So the chords of one such group are never tested against each other,
    // only against the other curves, each for itself: K curves on each other cost K times
    // one curve's tests, not K times K. Each track is told by the first track of its group.
    // A group's curves have the same number of chords, each within half the tolerance of the
    // first curve's chord end for end (so within the tolerance of any other's), and are
    // curves with a sag or single straight lines: chords of a polyline that touch are
    // crossings today, and stay so.
    let near = 0.5e-9 * ctx.scale;
    let chords_of = |ti: usize| -> &[Seg] {
        let from = first_seg.get(ti).copied().unwrap_or(segs.len());
        let to = first_seg.get(ti + 1).copied().unwrap_or(segs.len());
        segs.get(from..to).unwrap_or_default()
    };
    let lies_on = |a: &[Seg], b: &[Seg]| {
        a.len() == b.len()
            && a.iter().zip(b).all(|(s, t)| {
                det::hypot(s.a[0] - t.a[0], s.a[1] - t.a[1]) <= near
                    && det::hypot(s.b[0] - t.b[0], s.b[1] - t.b[1]) <= near
            })
    };
    let mut group_of: Vec<usize> = (0..tracks.len()).collect();
    if together {
        let quantum = 1e-6 * ctx.scale.max(1e-300);
        let cell_of = |p: [f64; 2]| {
            [
                (p[0] / quantum).round() as i64,
                (p[1] / quantum).round() as i64,
            ]
        };
        let mut firsts: std::collections::BTreeMap<(usize, [[i64; 2]; 3]), Vec<usize>> =
            std::collections::BTreeMap::new();
        for (ti, t) in tracks.iter().enumerate() {
            if ti % 256 == 0 && ctx.cancelled() {
                return Err(HlrError::Cancelled);
            }
            let chords = chords_of(ti);
            let line = chords.len() == 1 && matches!(t.c3(), C3::Line { .. });
            if !(line || (!chords.is_empty() && chords.iter().all(|c| c.sag > 0.))) {
                continue;
            }
            let (Some(first), Some(mid), Some(last)) =
                (chords.first(), chords.get(chords.len() / 2), chords.last())
            else {
                continue;
            };
            // Curves on each other fall in one bucket but for the few astride a bucket's
            // edge, which are then tested as before.
            let list = firsts
                .entry((
                    chords.len(),
                    [cell_of(first.a), cell_of(mid.a), cell_of(last.b)],
                ))
                .or_default();
            match list.iter().find(|r| lies_on(chords_of(**r), chords)) {
                Some(r) => {
                    if let Some(slot) = group_of.get_mut(ti) {
                        *slot = *r;
                    }
                }
                None => list.push(ti),
            }
        }
    }
    let mut grouped = vec![false; tracks.len()];
    for (ti, g) in group_of.iter().enumerate().filter(|(ti, g)| ti != *g) {
        for i in [ti, *g] {
            if let Some(slot) = grouped.get_mut(i) {
                *slot = true;
            }
        }
    }
    let any_grouped = grouped.contains(&true);
    // Per chord, by its index in `segs`: its curve's group, and whether that curve is grouped
    // with another. Read for every pair, so looked up once here.
    let (seg_group, seg_grouped): (Vec<usize>, Vec<bool>) = if any_grouped {
        segs.iter()
            .map(|s| {
                (
                    group_of.get(s.track).copied().unwrap_or(s.track),
                    grouped.get(s.track) == Some(&true),
                )
            })
            .unzip()
    } else {
        (Vec::new(), Vec::new())
    };
    let track_of =
        |cellv: &[usize], l: usize| cellv.get(l).and_then(|i| segs.get(*i)).map(|s| s.track);
    let group_at =
        |cellv: &[usize], l: usize| cellv.get(l).and_then(|i| seg_group.get(*i)).copied();
    // The group with the most chords in a cell, when two or more of its curves are there, and
    // the places in the cell's list of the chords outside it.
    let lying_of = |cellv: &[usize]| -> Option<(usize, Vec<usize>)> {
        if !any_grouped || !cellv.iter().any(|i| seg_grouped.get(*i) == Some(&true)) {
            return None;
        }
        // Per group: its last track seen, how many of its tracks, how many of its chords.
        let mut sizes: std::collections::BTreeMap<usize, (usize, usize, usize)> =
            std::collections::BTreeMap::new();
        for s in cellv.iter().filter_map(|i| segs.get(*i)) {
            let Some(g) = group_of.get(s.track).copied() else {
                continue;
            };
            let e = sizes.entry(g).or_insert((s.track, 1, 0));
            if e.0 != s.track {
                *e = (s.track, e.1 + 1, e.2);
            }
            e.2 += 1;
        }
        let (g, _) = sizes
            .iter()
            .filter(|(_, v)| v.1 > 1)
            .max_by_key(|(g, v)| (v.2, std::cmp::Reverse(**g)))?;
        let outside = cellv
            .iter()
            .enumerate()
            .filter(|(_, i)| segs.get(**i).and_then(|s| group_of.get(s.track)) != Some(g))
            .map(|(k, _)| k)
            .collect();
        Some((*g, outside))
    };
    // For chord `k` of the cell's group that lies on others ([`lying_of`]): the places after
    // `k` of its own curve's later chords, which follow it in the list, then of the later
    // chords outside its group, ascending, into `out`. Says how many it listed before the
    // crowded cell's finer grid left any out: the work the search does for it.
    let lying_partners = |crowd: Option<&Crowd>,
                          outside: &[usize],
                          cellv: &[usize],
                          k: usize,
                          out: &mut Vec<usize>|
     -> usize {
        out.clear();
        let track = track_of(cellv, k);
        let mut l = k + 1;
        while track.is_some() && track_of(cellv, l) == track {
            out.push(l);
            l += 1;
        }
        let from = outside.partition_point(|p| *p <= k);
        out.extend(outside.get(from..).unwrap_or_default());
        let listed = out.len();
        if let Some(crowd) = crowd {
            out.retain(|l| crowd.meets(k, *l));
        }
        listed
    };
    // A pair of segments is visited once per cell they share, so the number of visits is
    // known before the search starts: counted by rows, as the search runs them. Crowded cells'
    // finer grids are kept per row so the search pass reuses them without rebuilding. What is
    // counted is the places each chord lists, those it then leaves out (another curve of its
    // own group) too: the work the search does. The rows share the count, so it stops once
    // the budget is past whichever rows got there.
    let rows: Vec<usize> = (0..n).collect();
    let listed = AtomicUsize::new(0);
    // A row adds its count to the shared one in blocks of this many, and stops once the sum is
    // past the budget.
    const FLUSH: usize = 1 << 20;
    let past = |pending: &mut usize| {
        let add = std::mem::take(pending);
        listed.fetch_add(add, Ordering::Relaxed).saturating_add(add) > 500_000_000
    };
    type RowCounts = (
        usize,
        Vec<(usize, Crowd)>,
        Vec<(usize, (usize, Vec<usize>))>,
    );
    let row_counts = ctx.map(&rows, 4, |&y| -> Result<RowCounts, HlrError> {
        let (mut visits, mut pending) = (0usize, 0usize);
        let mut scratch = Vec::new();
        let mut row_crowds: Vec<(usize, Crowd)> = Vec::new();
        let mut row_lying: Vec<(usize, (usize, Vec<usize>))> = Vec::new();
        for x in 0..n {
            let Some(cellv) = grid.get(y * n + x) else {
                continue;
            };
            let crowd = crowd_of(x, y, cellv);
            let lying = lying_of(cellv);
            if crowd.is_some() || lying.is_some() {
                for k in 0..cellv.len() {
                    if k % 1024 == 0 && ctx.cancelled() {
                        return Err(HlrError::Cancelled);
                    }
                    let work = match &lying {
                        Some((g, outside)) if group_at(cellv, k) == Some(*g) => {
                            lying_partners(crowd.as_ref(), outside, cellv, k, &mut scratch)
                        }
                        _ => match &crowd {
                            Some(crowd) => crowd.count(k, cellv.len()),
                            None => cellv.len().saturating_sub(k + 1),
                        },
                    };
                    visits = visits.saturating_add(work);
                    pending = pending.saturating_add(work);
                    // Past the budget the sum is refused whatever the rest adds.
                    if pending >= FLUSH && past(&mut pending) {
                        return Ok((visits, Vec::new(), Vec::new()));
                    }
                }
            } else {
                let work = cellv.len().saturating_mul(cellv.len().saturating_sub(1)) / 2;
                visits = visits.saturating_add(work);
                pending = pending.saturating_add(work);
            }
            if pending >= FLUSH && past(&mut pending) {
                return Ok((visits, Vec::new(), Vec::new()));
            }
            if let Some(crowd) = crowd {
                row_crowds.push((x, crowd));
            }
            if let Some(lying) = lying {
                row_lying.push((x, lying));
            }
        }
        let _ = past(&mut pending);
        Ok((visits, row_crowds, row_lying))
    })?;
    let pairs = row_counts
        .iter()
        .fold(0usize, |acc, (v, _, _)| acc.saturating_add(*v));
    if pairs > 500_000_000 || listed.load(Ordering::Relaxed) > 500_000_000 {
        return Err(HlrError::Budget("crossing pair"));
    }
    let (row_crowds, row_lying): (
        Vec<Vec<(usize, Crowd)>>,
        Vec<Vec<(usize, (usize, Vec<usize>))>>,
    ) = row_counts.into_iter().map(|(_, c, l)| (c, l)).unzip();
    let tol = 1e-9 * ctx.scale;
    let tracks_ro: &[Track] = tracks;
    // Two chords that lie on each other end to end, to rounding.
    let coincide = |s: &Seg, t: &Seg| {
        [
            point_segment(s.a, t.a, t.b),
            point_segment(s.b, t.a, t.b),
            point_segment(t.a, s.a, s.b),
            point_segment(t.b, s.a, s.b),
        ]
        .iter()
        .all(|d| *d <= tol)
    };
    // The segment of the same track on the other side of a segment's end `f` (0 or 1).
    let across = |s: &Seg, f: f64| -> Option<&Seg> {
        let i = if f == 1. {
            s.i + 1
        } else {
            s.i.checked_sub(1)?
        };
        segs.get(first_seg.get(s.track)? + i)
            .filter(|n| n.track == s.track && n.i == i)
    };
    // Two curves that coincide meet at every sample point they share, chord ends touching. Such
    // a meeting is no crossing when the curves also coincide on both sides of it; where a
    // coincident run starts or ends, one side differs and the meeting is kept.
    // The end (0 or 1) of a segment that fraction `f` along it lies at, to rounding.
    let end_at = |s: &Seg, f: f64| {
        let len = det::hypot(s.b[0] - s.a[0], s.b[1] - s.a[1]);
        if f * len <= tol {
            Some(0.)
        } else if (1. - f) * len <= tol {
            Some(1.)
        } else {
            None
        }
    };
    let shared_point = |s: &Seg, t: &Seg, (u, v): (f64, f64)| {
        end_at(s, u)
            .zip(end_at(t, v))
            .and_then(|(fu, fv)| across(s, fu).zip(across(t, fv)))
            .is_some_and(|(s2, t2)| coincide(s, t2) && coincide(s2, t))
    };
    // Screen points of a segment's exact curve, `k` pieces (one for lines and polylines).
    let sub = |track: usize, i: usize, k: usize| -> Vec<[f64; 2]> {
        let Some(tr) = tracks_ro.get(track) else {
            return Vec::new();
        };
        let (Some(a), Some(b)) = (tr.samples.get(i), tr.samples.get(i + 1)) else {
            return Vec::new();
        };
        let Some(p) = ctx.scene.get(tr.placement) else {
            return Vec::new();
        };
        let k = if matches!(tr.c3(), C3::Line { .. } | C3::Polyline(_)) {
            1
        } else {
            k
        };
        (0..=k)
            .map(|j| {
                ctx.view
                    .screen(p.apply(tr.c3().at(a.0 + (b.0 - a.0) * j as f64 / k as f64)))
            })
            .collect()
    };
    // Rows of cells in parallel, joined in grid order, so the crossings come out in the same
    // order whichever thread found them.
    let total = AtomicUsize::new(0);
    let sub_margin = 2.0 * tol + 1e-12 * ctx.scale;
    let found = ctx.map(&rows, 4, |&y| {
        let mut found = Vec::new();
        let (mut visits, mut tests) = (0usize, 0usize);
        let mut fine_buf = Vec::new();
        let mut lying_buf = Vec::new();
        let mut sub_cache: std::collections::HashMap<(usize, usize), Vec<[f64; 2]>> =
            std::collections::HashMap::new();
        let crowds = row_crowds.get(y).map(Vec::as_slice).unwrap_or(&[]);
        let mut crowd_cursor = 0usize;
        let lyings = row_lying.get(y).map(Vec::as_slice).unwrap_or(&[]);
        let mut lying_cursor = 0usize;
        for x in 0..n {
            let Some(cellv) = grid.get(y * n + x) else {
                continue;
            };
            let crowd = match crowds.get(crowd_cursor) {
                Some((cx, c)) if *cx == x => {
                    crowd_cursor += 1;
                    Some(c)
                }
                _ => None,
            };
            let mut test_pair = |i: usize, j: usize| -> Result<(), HlrError> {
                visits += 1;
                if visits % 65536 == 0 && ctx.cancelled() {
                    return Err(HlrError::Cancelled);
                }
                let (Some(s), Some(t)) = (segs.get(i), segs.get(j)) else {
                    return Ok(());
                };
                // A pair sharing several cells is intersected in the first of them only.
                if s.cells[0].max(t.cells[0]) != x || s.cells[1].max(t.cells[1]) != y {
                    return Ok(());
                }
                if (s.track == t.track && s.i.abs_diff(t.i) <= 1) || !(s.needed || t.needed) {
                    return Ok(());
                }
                tests += 1;
                let reach = s.sag + t.sag + tol;
                let margin = reach + tol + 1e-12 * ctx.scale;
                if s.hi[0] + margin < t.lo[0]
                    || t.hi[0] + margin < s.lo[0]
                    || s.hi[1] + margin < t.lo[1]
                    || t.hi[1] + margin < s.lo[1]
                {
                    return Ok(());
                }
                // Chords of two curves that lie on each other end to end, to rounding (one
                // curve projected again, aligned holes seen along their axes), cross only
                // within that rounding, everywhere and nowhere in particular: visibility
                // changes where such a run starts or ends, which chords that only partly
                // overlap find. Intersecting their fine pieces is wasted work. Chords merely
                // within each other's sag are not skipped: the curves between them can still
                // cross.
                let curved = s.track != t.track && s.sag + t.sag > 0.;
                if curved && coincide(s, t) {
                    return Ok(());
                }
                let before = found.len();
                let overlaps = s.straight && t.straight;
                let (hit_buf, hit_len) = seg_hits(s.a, s.b, t.a, t.b, tol, overlaps);
                let hits = hit_buf.get(..hit_len).unwrap_or(&[]);
                if hits.is_empty() && s.sag + t.sag > 0. && seg_gap(s.a, s.b, t.a, t.b) <= reach {
                    // The chords miss but the curves may not: two crossings close together can
                    // lie within one chord's sag. Intersect finer pieces of the exact curves.
                    sub_cache
                        .entry((s.track, s.i))
                        .or_insert_with(|| sub(s.track, s.i, 16));
                    sub_cache
                        .entry((t.track, t.i))
                        .or_insert_with(|| sub(t.track, t.i, 16));
                    if let (Some(ps), Some(pt)) = (
                        sub_cache.get(&(s.track, s.i)),
                        sub_cache.get(&(t.track, t.i)),
                    ) {
                        let (ns, nt) = (
                            ps.len().saturating_sub(1).max(1) as f64,
                            pt.len().saturating_sub(1).max(1) as f64,
                        );
                        for (sx, w) in ps.windows(2).enumerate() {
                            let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
                                continue;
                            };
                            let (alo0, ahi0) = (a[0].min(b[0]), a[0].max(b[0]));
                            let (alo1, ahi1) = (a[1].min(b[1]), a[1].max(b[1]));
                            for (sy, z) in pt.windows(2).enumerate() {
                                let (Some(c), Some(d)) = (z.first(), z.get(1)) else {
                                    continue;
                                };
                                if ahi0 + sub_margin < c[0].min(d[0])
                                    || c[0].max(d[0]) + sub_margin < alo0
                                    || ahi1 + sub_margin < c[1].min(d[1])
                                    || c[1].max(d[1]) + sub_margin < alo1
                                {
                                    continue;
                                }
                                let (sh, sh_len) = seg_hits(*a, *b, *c, *d, tol, false);
                                for &(u, v) in sh.get(..sh_len).unwrap_or(&[]) {
                                    found.push((
                                        s.track,
                                        s.i,
                                        (sx as f64 + u) / ns,
                                        t.track,
                                        t.i,
                                        (sy as f64 + v) / nt,
                                    ));
                                }
                            }
                        }
                    }
                } else {
                    for &(u, v) in hits {
                        if !(curved && shared_point(s, t, (u, v))) {
                            found.push((s.track, s.i, u, t.track, t.i, v));
                        }
                    }
                }
                let added = found.len() - before;
                if added > 0
                    && total
                        .fetch_add(added, Ordering::Relaxed)
                        .saturating_add(added)
                        > 50_000_000
                {
                    return Err(HlrError::Budget("crossing"));
                }
                Ok(())
            };
            // The pairs come in the order of the cell's list, a crowded cell's too, so the
            // crossings come out in the order they always did, but for those left out.
            let lying = match lyings.get(lying_cursor) {
                Some((lx, l)) if *lx == x => {
                    lying_cursor += 1;
                    Some(l)
                }
                _ => None,
            };
            for (k, &i) in cellv.iter().enumerate() {
                let own_group = seg_group.get(i).copied();
                if let Some((g, outside)) = lying {
                    if own_group == Some(*g) {
                        let _ = lying_partners(crowd, outside, cellv, k, &mut lying_buf);
                        for &l in &lying_buf {
                            if let Some(&j) = cellv.get(l) {
                                test_pair(i, j)?;
                            }
                        }
                        continue;
                    }
                }
                // Another curve of its own group is left out, when its curve has a group.
                let own_track = segs.get(i).map(|s| s.track);
                let filter = seg_grouped.get(i) == Some(&true);
                let apart = |j: usize| {
                    seg_group.get(j).copied() != own_group
                        || segs.get(j).map(|s| s.track) == own_track
                };
                match crowd.and_then(|c| c.fine.get(k).copied().flatten().map(|own| (c, own))) {
                    Some((c, own)) => {
                        c.fine_partners(k, own, &mut fine_buf);
                        let wide_from = c.wide.partition_point(|l| *l <= k);
                        let wide = c.wide.get(wide_from..).unwrap_or(&[]);
                        let (mut fi, mut wi) = (0usize, 0usize);
                        while fi < fine_buf.len() || wi < wide.len() {
                            let l = match (fine_buf.get(fi), wide.get(wi)) {
                                (Some(&f), Some(&w)) if f <= w => {
                                    fi += 1;
                                    f
                                }
                                (Some(_), Some(&w)) => {
                                    wi += 1;
                                    w
                                }
                                (Some(&f), None) => {
                                    fi += 1;
                                    f
                                }
                                (None, Some(&w)) => {
                                    wi += 1;
                                    w
                                }
                                (None, None) => break,
                            };
                            if let Some(&j) = cellv.get(l) {
                                if !filter || apart(j) {
                                    test_pair(i, j)?;
                                }
                            }
                        }
                    }
                    None if !filter => {
                        for &j in cellv.get(k + 1..).unwrap_or(&[]) {
                            test_pair(i, j)?;
                        }
                    }
                    None => {
                        for &j in cellv.get(k + 1..).unwrap_or(&[]) {
                            if apart(j) {
                                test_pair(i, j)?;
                            }
                        }
                    }
                }
            }
        }
        Ok((found, tests))
    })?;
    // Each row's count is its own, so the sum is the same whichever threads ran the rows.
    let tests = found
        .iter()
        .fold(0usize, |n, (_, tests)| n.saturating_add(*tests));
    let rows_found: Vec<Vec<Crossing>> = found.into_iter().map(|(found, _)| found).collect();
    // Curves that nearly coincide in projection (two fitted copies of one intersection, say)
    // cross each other again and again within their tolerance; visibility changes only where
    // the coincidence starts or ends, so such a pair keeps only its outermost crossings.
    //
    // Each pair's crossings are gathered in the order found (row by row), into one of
    // [`PAIR_GROUPS`] groups by pair, every group on its own worker. Which order the pairs come in
    // changes nothing: a track's cuts are sorted before they are read ([`classify_track`]).
    let pair = |c: &Crossing| (c.0.min(c.3), c.0.max(c.3));
    let group_of = |c: &Crossing| {
        let (a, b) = pair(c);
        // In u64, so the mix is the same where usize is 32 bits wide (wasm).
        let mix = (a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (b as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        mix.checked_rem(PAIR_GROUPS as u64).unwrap_or(0) as usize
    };
    let parted = ctx.map(&rows_found, 1, |row| {
        let mut parts: Vec<Vec<Crossing>> = vec![Vec::new(); PAIR_GROUPS];
        for c in row {
            if let Some(part) = parts.get_mut(group_of(c)) {
                part.push(*c);
            }
        }
        Ok(parts)
    })?;
    drop(rows_found);
    // Each curve's largest chord sag, read by every pair of crossings tested below: worked out
    // once here instead of over all its chords for each pair.
    let max_sag: Vec<f64> = tracks_ro
        .iter()
        .map(|t| t.sags.iter().fold(0., |m: f64, v| m.max(*v)))
        .collect();
    let sag = |t: usize| max_sag.get(t).copied().unwrap_or(0.);
    let groups: Vec<usize> = (0..PAIR_GROUPS).collect();
    let kept = ctx.map(&groups, 1, |&g| {
        // The group's crossings, in the order found, then by pair (a stable sort keeps each
        // pair's in the order found).
        let mut all: Vec<Crossing> = parted
            .iter()
            .flat_map(|parts| parts.get(g).into_iter().flatten().copied())
            .collect();
        all.sort_by_key(pair);
        let mut kept = Vec::new();
        let mut from = 0usize;
        while let Some(first) = all.get(from) {
            let key = pair(first);
            let to = all
                .get(from..)
                .and_then(|rest| rest.iter().position(|d| pair(d) != key))
                .map_or(all.len(), |n| from + n);
            let mut list = all.get(from..to).unwrap_or(&[]).to_vec();
            from = to;
            if list.len() > 8 {
                if ctx.cancelled() {
                    return Err(HlrError::Cancelled);
                }
                list.sort_by(|a, b| (a.1 as f64 + a.2).total_cmp(&(b.1 as f64 + b.2)));
                // Collapse only when the curves stay within their sag of each other between every
                // pair of consecutive crossings (one curve seen twice); a curve that weaves across
                // another keeps all its crossings.
                let together = list.windows(2).all(|w| {
                    let (Some(x), Some(y)) = (w.first(), w.get(1)) else {
                        return false;
                    };
                    let (Some(ta), Some(tb)) = (tracks_ro.get(x.0), tracks_ro.get(x.3)) else {
                        return false;
                    };
                    let mid = 0.5
                        * (sample_param(tracks_ro, x.0, x.1, x.2)
                            + sample_param(tracks_ro, y.0, y.1, y.2));
                    let Some(pa) = ctx.scene.get(ta.placement) else {
                        return false;
                    };
                    let q = ctx.view.screen(pa.apply(ta.c3().at(mid)));
                    let reach = 4. * (sag(x.0) + sag(x.3)) + tol;
                    // Only the other curve's chords between its two crossings (and one either side).
                    let (j0, j1) = (x.4.min(y.4).saturating_sub(1), x.4.max(y.4) + 2);
                    tb.samples
                        .get(j0..j1.min(tb.samples.len()))
                        .is_some_and(|run| {
                            run.windows(2).any(|w| match (w.first(), w.get(1)) {
                                (Some(a), Some(b)) => point_segment(q, a.1, b.1) <= reach,
                                _ => false,
                            })
                        })
                });
                if together {
                    let (Some(first), Some(last)) = (list.first().copied(), list.last().copied())
                    else {
                        continue;
                    };
                    list = vec![first, last];
                }
            }
            kept.extend(list);
        }
        Ok(kept)
    })?;
    drop(parted);
    let found: Vec<Crossing> = kept.into_iter().flatten().collect();
    let count = found.len();
    let refined = ctx.map(&found, 256, |&(ta, ia, u, tb, ib, v)| {
        Ok(refine(
            tracks_ro,
            ctx,
            ta,
            sample_param(tracks_ro, ta, ia, u),
            tb,
            sample_param(tracks_ro, tb, ib, v),
        ))
    })?;
    for (&(ta, _, _, tb, _, _), (pa, pb)) in found.iter().zip(refined) {
        if let Some(t) = tracks.get_mut(ta) {
            t.splits.push(pa);
        }
        if let Some(t) = tracks.get_mut(tb) {
            t.splits.push(pb);
        }
    }
    Ok((count, tests))
}

/// The screen boxes of the placements whose lines are wanted, each grown by 1e-4 of the scene:
/// a curve of another placement whose own screen box meets none of them can neither cross nor
/// cover a wanted line, so it needs no tracing, sampling or classifying. `None` when every
/// placement's lines are wanted (`lines_of` empty or all set).
struct WantedBoxes(Vec<([f64; 2], [f64; 2])>);

impl WantedBoxes {
    fn new(lines_of: &[bool], ctx: &Ctx) -> Option<WantedBoxes> {
        if lines_of.iter().all(|w| *w) {
            return None;
        }
        let grow = 1e-4 * ctx.scale;
        Some(WantedBoxes(
            ctx.boxes
                .iter()
                .zip(lines_of)
                .filter(|(_, w)| **w)
                .map(|((lo, hi, _), _)| {
                    ([lo[0] - grow, lo[1] - grow], [hi[0] + grow, hi[1] + grow])
                })
                .collect(),
        ))
    }

    /// Whether the screen box `lo`..`hi` meets a wanted placement's.
    fn meet(&self, lo: [f64; 2], hi: [f64; 2]) -> bool {
        self.0.iter().any(|(wlo, whi)| {
            lo[0] <= whi[0] && wlo[0] <= hi[0] && lo[1] <= whi[1] && wlo[1] <= hi[1]
        })
    }

    /// The screen box of the box `lo`..`hi` placed by `p`.
    fn screen(lo: Vec3, hi: Vec3, p: &Placement, view: &View) -> ([f64; 2], [f64; 2]) {
        let (mut slo, mut shi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for k in 0..8 {
            let c = Vec3::new(
                if k & 1 == 0 { lo.x } else { hi.x },
                if k & 2 == 0 { lo.y } else { hi.y },
                if k & 4 == 0 { lo.z } else { hi.z },
            );
            let s = view.screen(p.apply(c));
            slo = [slo[0].min(s[0]), slo[1].min(s[1])];
            shi = [shi[0].max(s[0]), shi[1].max(s[1])];
        }
        (slo, shi)
    }
}

/// The most grid entries, and the most cells walked and chord pairs tested (its `budget`), that
/// choosing the needed tracks ([`needed_tracks`]) may take: past either every track is needed, as
/// without a choice.
const NEEDED_WORK: usize = 50_000_000;

/// Which tracks the drawing needs cut and classified: the `wanted` ones, and the others that
/// come near enough to a wanted one on screen for [`cover`] to weigh their pieces against it (a
/// wanted piece lying on another line's visible piece is covered by it). Near is within the
/// coverage tolerance and the sags of both curves' chords, with room to spare: a piece's points
/// lie within its track's sag of the track's chords, and a coincidence `cover` finds between two
/// pieces is within that tolerance and the pieces' sags.
fn needed_tracks(
    tracks: &[Track],
    wanted: &[bool],
    ctx: &Ctx,
    budget: usize,
) -> Result<Vec<bool>, HlrError> {
    if wanted.iter().all(|w| *w) {
        return Ok(wanted.to_vec());
    }
    let sag = tracks
        .iter()
        .flat_map(|t| t.sags.iter())
        .fold(0., |m: f64, s| m.max(*s));
    let tol = 1e-7 + 1e-9 * ctx.scale;
    let reach = 2. * tol + 8. * sag + 1e-9 * ctx.scale;
    let chords = |t: &Track| {
        t.samples
            .windows(2)
            .filter_map(|w| Some((w.first()?.1, w.get(1)?.1)))
            .collect::<Vec<_>>()
    };
    let mut near: Vec<([f64; 2], [f64; 2])> = Vec::new();
    for (t, _) in tracks.iter().zip(wanted).filter(|(_, w)| **w) {
        near.extend(chords(t));
    }
    if near.is_empty() {
        return Ok(wanted.to_vec());
    }
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for (a, b) in &near {
        for p in [a, b] {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
    }
    lo = [lo[0] - reach, lo[1] - reach];
    hi = [hi[0] + reach, hi[1] + reach];
    let n = ((near.len() as f64).sqrt().ceil() as usize).clamp(1, 1024);
    let cell = [
        ((hi[0] - lo[0]) / n as f64).max(1e-12),
        ((hi[1] - lo[1]) / n as f64).max(1e-12),
    ];
    let at = |x: f64, k: usize| {
        (((x - vec::at(lo, k)) / vec::at(cell, k)).floor().max(0.) as usize).min(n - 1)
    };
    let mut grid: Vec<Vec<usize>> = vec![Vec::new(); n * n];
    // Per wanted chord, the first column and row of the cells it is in: a pair is tested only in
    // the first cell both are in, so once whatever cells they share.
    let mut firsts: Vec<[usize; 2]> = Vec::new();
    let mut entries = 0usize;
    for (i, (a, b)) in near.iter().enumerate() {
        if i % 65536 == 0 && ctx.cancelled() {
            return Err(HlrError::Cancelled);
        }
        let (x0, x1) = (at(a[0].min(b[0]) - reach, 0), at(a[0].max(b[0]) + reach, 0));
        let (y0, y1) = (at(a[1].min(b[1]) - reach, 1), at(a[1].max(b[1]) + reach, 1));
        firsts.push([x0, y0]);
        entries = entries.saturating_add((x1 - x0 + 1).saturating_mul(y1 - y0 + 1));
        if entries > NEEDED_WORK {
            // Too many to sort out: every track is needed, as without a choice.
            return Ok(vec![true; tracks.len()]);
        }
        for y in y0..=y1 {
            for x in x0..=x1 {
                if let Some(c) = grid.get_mut(y * n + x) {
                    c.push(i);
                }
            }
        }
    }
    // The query's work (cells walked and pairs tested) over all workers. Past the budget the
    // choice is given up and every track is needed, as without one: the crossings' own budget
    // then refuses a scene too large, as it always did.
    let work = AtomicUsize::new(0);
    // Work is added to the shared count in blocks, never larger than the budget.
    let flush = budget.saturating_add(1).min(4096);
    let over = AtomicBool::new(false);
    let indexed: Vec<(usize, &Track)> = tracks.iter().enumerate().collect();
    let flags = ctx.map(&indexed, 16, |&(ti, t)| {
        if wanted.get(ti) != Some(&false) {
            return Ok(true);
        }
        let mut pending = 0usize;
        // Adds the work done since the last call; true when the call should stop: the budget
        // is spent (by any worker) or the caller cancelled.
        let mut spend = |done: usize| -> Result<bool, HlrError> {
            pending += done;
            if pending < flush {
                return Ok(over.load(Ordering::Relaxed));
            }
            let add = std::mem::take(&mut pending);
            if work.fetch_add(add, Ordering::Relaxed).saturating_add(add) > budget {
                over.store(true, Ordering::Relaxed);
            }
            if ctx.cancelled() {
                return Err(HlrError::Cancelled);
            }
            Ok(over.load(Ordering::Relaxed))
        };
        for (a, b) in chords(t) {
            if spend(1)? {
                return Ok(true);
            }
            // Outside the wanted chords' grown box: near none of them.
            if a[0].max(b[0]) < lo[0]
                || a[0].min(b[0]) > hi[0]
                || a[1].max(b[1]) < lo[1]
                || a[1].min(b[1]) > hi[1]
            {
                continue;
            }
            let (x0, y0) = (at(a[0].min(b[0]), 0), at(a[1].min(b[1]), 1));
            for y in y0..=at(a[1].max(b[1]), 1) {
                for x in x0..=at(a[0].max(b[0]), 0) {
                    let Some(c) = grid.get(y * n + x) else {
                        continue;
                    };
                    if spend(1 + c.len())? {
                        return Ok(true);
                    }
                    for i in c {
                        let (Some((c0, c1)), Some(first)) = (near.get(*i), firsts.get(*i)) else {
                            continue;
                        };
                        // Tested in an earlier cell both are in.
                        if x0.max(first[0]) != x || y0.max(first[1]) != y {
                            continue;
                        }
                        if seg_hits(a, b, *c0, *c1, tol, false).1 > 0
                            || seg_gap(a, b, *c0, *c1) <= reach
                        {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        Ok(false)
    })?;
    if over.load(Ordering::Relaxed) {
        return Ok(vec![true; tracks.len()]);
    }
    Ok(flags)
}

/// Cuts each edge at the ends of the silhouettes of its own faces that lie on it: there the
/// face turns from facing the eye to facing away along the edge, and the edge's visibility can
/// change where nothing crosses it (the silhouette only touches it). The parameter is the
/// edge's nearest to the silhouette's end (within `1e-7 + 1e-9` of the scene of it), found by
/// sampling and then golden-section search on the distance. Without the cut the change is
/// found only by sampling a piece between other cuts, which misses one in a piece's first or
/// last tenth (by a rim's seam) and places the others at the classifier's own-face margin.
/// Edges whose pieces nothing needs (`needed`) are left alone.
fn contact_splits(tracks: &mut [Track], ctx: &Ctx, needed: &[bool]) {
    let tol = 1e-7 + 1e-9 * ctx.scale;
    let mut found: Vec<(usize, f64)> = Vec::new();
    // the edges each placement draws, so a silhouette looks at its own placement's alone
    let mut edges_of: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for (ei, edge) in tracks.iter().enumerate() {
        if matches!(edge.source, Source::Edge { .. }) && needed.get(ei) != Some(&false) {
            edges_of.entry(edge.placement).or_default().push(ei);
        }
    }
    for sil in tracks.iter() {
        if !matches!(sil.source, Source::Silhouette { .. }) {
            continue;
        }
        let ends = [sil.c3().at(sil.range[0]), sil.c3().at(sil.range[1])];
        let Some(place) = ctx.scene.get(sil.placement) else {
            continue;
        };
        let on_screen = ends.map(|p| ctx.view.screen(place.apply(p)));
        for &ei in edges_of.get(&sil.placement).into_iter().flatten() {
            let Some(edge) = tracks.get(ei) else {
                continue;
            };
            if !edge.own.iter().any(|f| sil.own.contains(f)) {
                continue;
            }
            // the edge's screen box, grown by its chords' sag and the tolerance: an end outside
            // it is not on the edge, and no search is made for it
            let sag = edge.sags.iter().fold(0., |m: f64, v| m.max(*v)) + tol;
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for (_, [x, y]) in &edge.samples {
                lo = [lo[0].min(*x), lo[1].min(*y)];
                hi = [hi[0].max(*x), hi[1].max(*y)];
            }
            for (&p, [x, y]) in ends.iter().zip(on_screen) {
                let inside =
                    x >= lo[0] - sag && x <= hi[0] + sag && y >= lo[1] - sag && y <= hi[1] + sag;
                if !inside {
                    continue;
                }
                if let Some(t) = nearest_param(edge.c3(), edge.range, p, tol) {
                    found.push((ei, t));
                }
            }
        }
    }
    for (ei, t) in found {
        if let Some(edge) = tracks.get_mut(ei) {
            // a cut at the edge's own end changes nothing
            let span = edge.range[1] - edge.range[0];
            if t > edge.range[0] + 1e-12 * span && t < edge.range[1] - 1e-12 * span {
                edge.splits.push(t);
            }
        }
    }
}

/// The parameter in `range` of `c`'s point nearest `p`, where that point is within `tol` of it:
/// the best of 64 samples, then golden-section search on the distance between its neighbours.
fn nearest_param(c: &C3, range: [f64; 2], p: Vec3, tol: f64) -> Option<f64> {
    const N: u32 = 64;
    let (a, b) = (range[0], range[1]);
    if !(a.is_finite() && b.is_finite() && b > a) {
        return None;
    }
    let at = |i: u32| a + (b - a) * f64::from(i) / f64::from(N);
    let dist = |t: f64| c.at(t).dist(p);
    let best = (0..=N).min_by(|&i, &j| dist(at(i)).total_cmp(&dist(at(j))))?;
    let (mut lo, mut hi) = (at(best.saturating_sub(1)), at((best + 1).min(N)));
    let g = 0.5 * (5f64.sqrt() - 1.);
    for _ in 0..80 {
        let (m1, m2) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if dist(m1) <= dist(m2) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    let t = 0.5 * (lo + hi);
    (dist(t) <= tol).then_some(t)
}

fn sample_param(tracks: &[Track], t: usize, i: usize, f: f64) -> f64 {
    let Some(tr) = tracks.get(t) else { return 0. };
    match (tr.samples.get(i), tr.samples.get(i + 1)) {
        (Some(a), Some(b)) => a.0 + (b.0 - a.0) * f,
        _ => tr.range[0],
    }
}

/// Newton refinement of a crossing on the exact projected curves; keeps the linear estimate
/// when the curves are tangent or the iteration leaves the curves' ranges.
fn refine(tracks: &[Track], ctx: &Ctx, ta: usize, sa: f64, tb: usize, sb: f64) -> (f64, f64) {
    let (Some(a), Some(b)) = (tracks.get(ta), tracks.get(tb)) else {
        return (sa, sb);
    };
    let (Some(pa), Some(pb)) = (ctx.scene.get(a.placement), ctx.scene.get(b.placement)) else {
        return (sa, sb);
    };
    if matches!(a.c3(), C3::Polyline(_)) || matches!(b.c3(), C3::Polyline(_)) {
        return (sa, sb);
    }
    let fa = |s: f64| ctx.view.screen(pa.apply(a.c3().at(s)));
    let fb = |s: f64| ctx.view.screen(pb.apply(b.c3().at(s)));
    let da = |s: f64| ctx.view.screen(pa.apply(a.c3().d1(s)) - pa.translation);
    let db = |s: f64| ctx.view.screen(pb.apply(b.c3().d1(s)) - pb.translation);
    let (mut s, mut t) = (sa, sb);
    for _ in 0..30 {
        let (p, q) = (fa(s), fb(t));
        let f = [p[0] - q[0], p[1] - q[1]];
        let (ja, jb) = (da(s), db(t));
        // [ja, -jb] [ds, dt]^T = -f
        let det = ja[0] * (-jb[1]) - (-jb[0]) * ja[1];
        if det.abs() <= 1e-14 * (1. + ja[0].abs() + ja[1].abs()) * (1. + jb[0].abs() + jb[1].abs())
        {
            return (sa, sb);
        }
        let ds = (-f[0] * (-jb[1]) - (-jb[0]) * (-f[1])) / det;
        let dt = (ja[0] * (-f[1]) - (-f[0]) * ja[1]) / det;
        s += ds;
        t += dt;
        if ds.abs() + dt.abs() <= 1e-15 * (1. + s.abs() + t.abs()) {
            break;
        }
    }
    let ok = |x: f64, r: [f64; 2]| {
        x.is_finite() && x >= r[0] - 1e-12 * (r[1] - r[0]) && x <= r[1] + 1e-12 * (r[1] - r[0])
    };
    let close = (s - sa).abs() <= 0.5 * (a.range[1] - a.range[0])
        && (t - sb).abs() <= 0.5 * (b.range[1] - b.range[0]);
    if ok(s, a.range) && ok(t, b.range) && close {
        (
            vec::clamp_to(s, a.range[0], a.range[1]),
            vec::clamp_to(t, b.range[0], b.range[1]),
        )
    } else {
        (sa, sb)
    }
}

/// Marks hidden and uncertain pieces lying within `tol` of a visible piece of another line: of the
/// lines `wanted` marks (all when it is short of them), every line's pieces covering them.
fn cover(
    lines: &mut [Line],
    wanted: &[bool],
    tol: f64,
    step: f64,
    ctx: &Ctx,
) -> Result<(), HlrError> {
    // Chords of visible and hidden pieces, keyed by (line, piece) so a piece never covers
    // itself; another piece of the same line may (a circle seen edge-on folds over itself).
    // `tol` is the base; each chord adds its own sag, each query point the sag of its chord.
    let mut segs: Vec<((usize, usize), Visibility, [f64; 2], [f64; 2], f64)> = Vec::new();
    for (li, l) in lines.iter().enumerate() {
        for (pi, p) in l
            .pieces
            .iter()
            .enumerate()
            .filter(|(_, p)| p.visibility != Visibility::Uncertain)
        {
            segs.extend(
                p.points
                    .windows(2)
                    .filter_map(|w| Some(((li, pi), p.visibility, *w.first()?, *w.get(1)?, p.sag))),
            );
        }
    }
    let reach = segs.iter().map(|s| s.4).fold(0., f64::max) * 2. + tol;
    if segs.is_empty() {
        return Ok(());
    }
    // Bucket the chords on a grid of cells at least `tol` wide.
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for (_, _, a, b, _) in &segs {
        for p in [a, b] {
            lo = [lo[0].min(p[0]), lo[1].min(p[1])];
            hi = [hi[0].max(p[0]), hi[1].max(p[1])];
        }
    }
    let n = ((segs.len() as f64).sqrt().ceil() as usize).clamp(1, 1024);
    let cell = [
        ((hi[0] - lo[0]) / n as f64).max(reach),
        ((hi[1] - lo[1]) / n as f64).max(reach),
    ];
    let at = |x: f64, k: usize| {
        (((x - vec::at(lo, k)) / vec::at(cell, k)).floor().max(0.) as usize).min(n - 1)
    };
    let mut grid: Vec<Vec<usize>> = vec![Vec::new(); n * n];
    for (i, (_, _, a, b, _)) in segs.iter().enumerate() {
        for y in at(a[1].min(b[1]) - reach, 1)..=at(a[1].max(b[1]) + reach, 1) {
            for x in at(a[0].min(b[0]) - reach, 0)..=at(a[0].max(b[0]) + reach, 0) {
                if let Some(c) = grid.get_mut(y * n + x) {
                    c.push(i);
                }
            }
        }
    }
    // Which coincident pieces hide a piece: visible ones hide hidden and uncertain pieces;
    // a duplicate of a visible or hidden piece on an earlier line is dropped, and so is one of
    // an earlier hidden piece of the same line (the way back of a circle seen edge-on).
    let hides = |key: (usize, usize), own: Visibility, other: (usize, usize), state: Visibility| {
        other != key
            && match (own, state) {
                (Visibility::Hidden | Visibility::Uncertain, Visibility::Visible) => true,
                (Visibility::Visible, Visibility::Visible) => other.0 < key.0,
                (Visibility::Hidden, Visibility::Hidden) => other < key,
                _ => false,
            }
    };
    let near =
        |key: (usize, usize), own: Visibility, q: [f64; 2], slack: f64, checks: &mut usize| {
            *checks += 1;
            let Some(bucket) = grid.get(at(q[1], 1) * n + at(q[0], 0)) else {
                return false;
            };
            bucket
                .iter()
                .filter_map(|i| segs.get(*i))
                .any(|(k, state, a, b, sag)| {
                    hides(key, own, *k, *state) && point_segment(q, *a, *b) <= tol + sag + slack
                })
        };
    // Lines in parallel: a piece's flag depends on the chords alone, never on other flags.
    // `total` counts the checks over all lines, whichever thread made them.
    let total = AtomicUsize::new(0);
    let lines_ro: &[Line] = lines;
    let indices: Vec<usize> = (0..lines_ro.len()).collect();
    let flags = ctx.map(&indices, 16, |&li| {
        let Some(l) = lines_ro.get(li) else {
            return Ok(Vec::new());
        };
        if wanted.get(li) == Some(&false) {
            return Ok(vec![false; l.pieces.len()]);
        }
        let mut flags = Vec::new();
        for (pi, p) in l.pieces.iter().enumerate() {
            if pi % 16 == 0 && ctx.cancelled() {
                return Err(HlrError::Cancelled);
            }
            // Points along every chord at most `step` apart (a coincident line may cover a long
            // chord's ends and middle yet leave gaps between them). Points between the exact
            // ones lie on the chord, up to the piece's sag from its curve.
            let mut covered = !p.points.is_empty();
            let (mut checks, mut polled) = (0usize, 0usize);
            for w in p.points.windows(2) {
                let (Some(a), Some(b)) = (w.first(), w.get(1)) else {
                    continue;
                };
                // A long piece makes many checks: poll between its chords.
                if checks - polled >= 65536 {
                    polled = checks;
                    if ctx.cancelled() {
                        return Err(HlrError::Cancelled);
                    }
                }
                let k = (det::hypot(a[0] - b[0], a[1] - b[1]) / step)
                    .ceil()
                    .clamp(1., 1e6) as usize;
                covered = covered
                    && (0..=k).all(|j| {
                        let f = j as f64 / k as f64;
                        // The piece's own representation error (chord sag, fitted bound) applies
                        // to every point it is checked at.
                        let slack = p.sag;
                        near(
                            (li, pi),
                            p.visibility,
                            [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f],
                            slack,
                            &mut checks,
                        )
                    });
                if !covered {
                    break;
                }
            }
            if let [q] = p.points.as_slice() {
                covered = near((li, pi), p.visibility, *q, p.sag, &mut checks);
            }
            if total
                .fetch_add(checks, Ordering::Relaxed)
                .saturating_add(checks)
                > 200_000_000
            {
                return Err(HlrError::Budget("coverage"));
            }
            flags.push(covered);
        }
        Ok(flags)
    })?;
    for (l, flags) in lines.iter_mut().zip(flags) {
        for (p, covered) in l.pieces.iter_mut().zip(flags) {
            p.covered = covered;
        }
    }
    Ok(())
}

fn point_segment(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
    let l2 = ex * ex + ey * ey;
    let t = if l2 > 0. {
        (((q[0] - a[0]) * ex + (q[1] - a[1]) * ey) / l2).clamp(0., 1.)
    } else {
        0.
    };
    det::hypot(a[0] + t * ex - q[0], a[1] + t * ey - q[1])
}

/// Smallest distance between two screen segments that do not cross.
fn seg_gap(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> f64 {
    point_segment(a, c, d)
        .min(point_segment(b, c, d))
        .min(point_segment(c, a, b))
        .min(point_segment(d, a, b))
}

/// Intersections of two screen segments, touching included: fractions along each (at most 4).
fn seg_hits(
    a: [f64; 2],
    b: [f64; 2],
    c: [f64; 2],
    d: [f64; 2],
    tol: f64,
    overlaps: bool,
) -> ([(f64, f64); 4], usize) {
    let mut out = [(0., 0.); 4];
    let r = [b[0] - a[0], b[1] - a[1]];
    let s = [d[0] - c[0], d[1] - c[1]];
    let den = r[0] * s[1] - r[1] * s[0];
    let w = [c[0] - a[0], c[1] - a[1]];
    let (rl, sl) = (
        (r[0] * r[0] + r[1] * r[1]).sqrt(),
        (s[0] * s[0] + s[1] * s[1]).sqrt(),
    );
    if rl <= 0. || sl <= 0. {
        return (out, 0);
    }
    if den.abs() > 1e-12 * rl * sl {
        let u = (w[0] * s[1] - w[1] * s[0]) / den;
        let v = (w[0] * r[1] - w[1] * r[0]) / den;
        let (tu, tv) = (tol / rl, tol / sl);
        if u >= -tu && u <= 1. + tu && v >= -tv && v <= 1. + tv {
            out[0] = (u.clamp(0., 1.), v.clamp(0., 1.));
            return (out, 1);
        }
        return (out, 0);
    }
    // Parallel: overlapping collinear lines split at each other's endpoints. Sampled curves
    // that coincide are skipped: their chords overlap everywhere and would split at every sample.
    let dist = (w[0] * r[1] - w[1] * r[0]).abs() / rl;
    if dist > tol || !overlaps {
        return (out, 0);
    }
    let along = |p: [f64; 2]| ((p[0] - a[0]) * r[0] + (p[1] - a[1]) * r[1]) / (rl * rl);
    let back = |p: [f64; 2]| ((p[0] - c[0]) * s[0] + (p[1] - c[1]) * s[1]) / (sl * sl);
    let mut len = 0usize;
    for (p, on_cd) in [(c, true), (d, true), (a, false), (b, false)] {
        let (u, v) = if on_cd {
            (along(p), if p == c { 0. } else { 1. })
        } else {
            (if p == a { 0. } else { 1. }, back(p))
        };
        if (0. ..=1.).contains(&u) && (0. ..=1.).contains(&v) {
            if let Some(slot) = out.get_mut(len) {
                *slot = (u, v);
                len += 1;
            }
        }
    }
    (out, len)
}

/// States at a few interior points, with transitions located by bisection.
fn classify_range(
    t: &Track,
    a: f64,
    b: f64,
    ctx: &Ctx,
) -> Result<Vec<([f64; 2], Visibility)>, HlrError> {
    let fr = [0.1, 0.3, 0.5, 0.7, 0.9];
    let xs: Vec<f64> = fr.iter().map(|f| a + (b - a) * f).collect();
    let mut states = Vec::new();
    for x in &xs {
        states.push(classify(t, *x, ctx)?);
    }
    let mut out: Vec<([f64; 2], Visibility)> = Vec::new();
    let mut start = a;
    for k in 0..xs.len() {
        let (Some(&s), Some(&x)) = (states.get(k), xs.get(k)) else {
            continue;
        };
        if let (Some(&next), Some(&nx)) = (states.get(k + 1), xs.get(k + 1)) {
            if next != s {
                ctx.transitions.fetch_add(1, Ordering::Relaxed);
                let (mut lo, mut hi) = (x, nx);
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    if classify(t, mid, ctx)? == s {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let cut = 0.5 * (lo + hi);
                out.push(([start, cut], s));
                start = cut;
            }
        } else {
            out.push(([start, b], s));
        }
        let _ = x;
    }
    Ok(out)
}

fn classify(t: &Track, x: f64, ctx: &Ctx) -> Result<Visibility, HlrError> {
    // The budget is for the whole call: each ray takes the next number from the shared count.
    let n = ctx.rays.fetch_add(1, Ordering::Relaxed).saturating_add(1);
    if n > ctx.max_rays {
        return Err(HlrError::Budget("ray"));
    }
    if n % 1024 == 0 && ctx.cancelled() {
        return Err(HlrError::Cancelled);
    }
    let own = ctx
        .scene
        .get(t.placement)
        .ok_or(HlrError::Invalid("placement"))?;
    if t.behind.iter().any(|r| x > r[0] && x < r[1]) {
        return Ok(Visibility::Hidden);
    }
    Ok(classify_point(
        ctx,
        t.placement,
        &t.own,
        [t.own_eps, t.own_tol],
        own.apply(t.c3().at(x)),
    ))
}

/// The parts of a traced outline just behind its `cusps`, seen along `d` in the body's frame, as
/// far as the surface in front of them is nearer than twice `own_eps`. Along the sight line, `s`
/// from the cusp's depth, the distance from the surface is (s - z)^2 (s + 2 z) to third order for
/// the outline's point at depth `z`: where z > 0 the ray toward the viewer runs inside the body
/// until it leaves through the surface at -2 z, or meets the surface there from outside. The point
/// is hidden either way, by a face 3 z in front of it.
/// A face within a bound of the surface has a cusp of its own, as near this one as the curve is to
/// its outline. The outline's own faces, `faces`, may end short of the surface in front, so each
/// point is asked for the sheet there ([`S3::sheet_in_front`]); from the first without one on, the
/// rays decide.
fn behind_cusps(
    outline: &silhouette::Sil,
    faces: &[&FaceData],
    d: Vec3,
    own_eps: f64,
) -> Vec<[f64; 2]> {
    let covered = |cusp: Vec3, p: Vec3| {
        faces.iter().any(|f| {
            let uv = f.surface.sheet_in_front(cusp, p, d);
            uv.is_some_and(|uv| f.trim.contains(uv) == Some(true))
        })
    };
    let C3::Polyline(pts) = &outline.curve else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for &cusp in &outline.cusps {
        let k = cusp as usize;
        let Some(at) = pts.get(k) else {
            continue;
        };
        let reach = |points: &mut dyn Iterator<Item = &Vec3>| {
            let (mut last, mut n) = (0., 0usize);
            for p in points {
                let z = (*p - *at).dot(d);
                if z <= last || !covered(*at, *p) {
                    break;
                }
                (last, n) = (z, n + 1);
                if 3. * z >= 2. * own_eps {
                    break;
                }
            }
            n as f64
        };
        let after = reach(&mut pts.iter().skip(k + 1));
        let before = reach(&mut pts.iter().take(k).rev());
        out.push([cusp - before, cusp + after]);
    }
    out
}

/// Visibility of a world point on placement `placement` lying on its faces `own`, within
/// `own_reach` of them: a track's `own_eps` and `own_tol`.
fn classify_point(
    ctx: &Ctx,
    placement: usize,
    own: &[usize],
    own_reach: [f64; 2],
    world: Vec3,
) -> Visibility {
    let mut tests = RayTests::default();
    let state = classify_point_counted(ctx, placement, own, own_reach, world, &mut tests);
    ctx.face_box_tests.fetch_add(tests.boxes, Ordering::Relaxed);
    ctx.surface_tests
        .fetch_add(tests.surfaces, Ordering::Relaxed);
    state
}

/// What the rays of one point were tested against.
#[derive(Default)]
struct RayTests {
    /// Faces' boxes.
    boxes: usize,
    /// Faces' surfaces.
    surfaces: usize,
}

/// The faces of one body seen along the rays cast in one direction. It is all in the body's
/// frame, where the rays are tested against the faces: a placement's rotation is only nearly
/// one, so a point carried through it and back is not quite where it was.
struct FaceGrid {
    /// A view along the rays, and the grid over the faces' boxes on its screen. `None` for a
    /// body of few faces.
    seen: Option<(View, ScreenGrid)>,
}

impl FaceGrid {
    /// For rays along `d`, seen with `up` up the screen, with each face's box grown by twice
    /// `pad` there.
    fn new(faces: &[FaceData], d: Vec3, up: Vec3, pad: f64) -> FaceGrid {
        let seen = || {
            let view = View::new(d, up).ok()?;
            let boxes: Vec<_> = faces
                .iter()
                .map(|f| {
                    let (mut slo, mut shi, mut dmin) = ([f64::MAX; 2], [f64::MIN; 2], f64::MAX);
                    for k in 0..8 {
                        let c = Vec3::new(
                            if k & 1 == 0 { f.lo.x } else { f.hi.x },
                            if k & 2 == 0 { f.lo.y } else { f.hi.y },
                            if k & 4 == 0 { f.lo.z } else { f.hi.z },
                        );
                        let s = view.screen(c);
                        slo = [slo[0].min(s[0]), slo[1].min(s[1])];
                        shi = [shi[0].max(s[0]), shi[1].max(s[1])];
                        dmin = dmin.min(c.dot(view.d));
                    }
                    (slo, shi, dmin)
                })
                .collect();
            Some((view, ScreenGrid::new(&boxes, pad)?))
        };
        FaceGrid { seen: seen() }
    }

    /// The faces a ray through `p` may meet, each at most once; `None` when it may be any.
    fn candidates(&self, p: Vec3, pad: f64) -> Option<impl Iterator<Item = usize> + '_> {
        let (view, grid) = self.seen.as_ref()?;
        let at = view.screen(p);
        if !(at[0].is_finite() && at[1].is_finite()) {
            return None;
        }
        let (bucket, large) = grid.candidates(at, pad);
        Some(bucket.iter().chain(large).copied())
    }
}

/// How a point is told to be inside a body: the directions rays are cast in from it, in the
/// body's frame, each with the body's faces seen along it, so a ray tests only the faces it can
/// meet.
struct Inside {
    /// How far along the visibility ray the point tested lies.
    step: f64,
    rays: Vec<(Vec3, FaceGrid)>,
}

impl Inside {
    /// `None` for a body whose crossings cannot be counted for certain.
    fn of(def: &Prepared, eps_own: f64) -> Option<Inside> {
        // Parity needs every crossing: only a plane, quadric or torus is crossed in closed form,
        // with all its roots. A spline face's grid solve may find one of two crossings in a cell,
        // and one missed flips the answer, so a body with one is left uncertain.
        let exact = |f: &FaceData| match f.analytic {
            Analytic::Other => false,
            Analytic::Plane => matches!(f.surface, S3::Plane { .. }),
            _ => true,
        };
        if !def.closed || def.faces.iter().any(|f| f.bound > 0. || !exact(f)) {
            return None;
        }
        // A short way along the ray: far past the hits the visibility rays leave out as the
        // point's own (`eps_own`), and small beside the body.
        let size = (def.hi - def.lo).len();
        let step = (1e3 * eps_own).min(1e-3 * size).max(10. * eps_own);
        // Directions no face of a modelled body is likely to run along.
        let directions = [
            Vec3::new(0.537_7, 0.329_1, 0.776_1),
            Vec3::new(-0.612_3, 0.701_9, -0.363_8),
            Vec3::new(0.243_6, -0.857_2, 0.453_9),
        ];
        let rays = directions
            .iter()
            .filter_map(|d| d.normalized())
            // The grid grows its boxes by twice the pad: more than the faces' boxes, grown by
            // the step on each axis, reach past their own on the screen.
            .map(|d| (d, FaceGrid::new(&def.faces, d, Vec3::new(0., 0., 1.), step)))
            .collect();
        Some(Inside { step, rays })
    }
}

/// Screen boxes, of placed bodies or of one body's faces, on a uniform grid, so each visibility
/// ray tests only those whose screen box reaches it (plus any large one spanning many cells).
struct ScreenGrid {
    lo: [f64; 2],
    hi: [f64; 2],
    cell: [f64; 2],
    n: usize,
    buckets: Vec<Vec<usize>>,
    large: Vec<usize>,
}

impl ScreenGrid {
    /// Builds a screen-space grid when there are enough boxes to beat a linear scan.
    fn new(boxes: &[([f64; 2], [f64; 2], f64)], pad: f64) -> Option<ScreenGrid> {
        if boxes.len() <= 16 {
            return None;
        }
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for (slo, shi, _) in boxes {
            lo = [lo[0].min(slo[0]), lo[1].min(slo[1])];
            hi = [hi[0].max(shi[0]), hi[1].max(shi[1])];
        }
        if !(lo[0].is_finite() && lo[1].is_finite() && hi[0].is_finite() && hi[1].is_finite()) {
            return None;
        }
        let n = ((boxes.len() as f64).sqrt().ceil() as usize).clamp(1, 256);
        let cell = [
            ((hi[0] - lo[0]) / n as f64).max(1e-12),
            ((hi[1] - lo[1]) / n as f64).max(1e-12),
        ];
        let mut index = ScreenGrid {
            lo,
            hi,
            cell,
            n,
            buckets: vec![Vec::new(); n * n],
            large: Vec::new(),
        };
        // Twice the ray's AABB pad guards against cell-boundary rounding; each candidate is still
        // checked against its exact box.
        let grow = 2. * pad;
        let mut entries = 0usize;
        for (qi, (slo, shi, _)) in boxes.iter().enumerate() {
            let a = index.cell_of([slo[0] - grow, slo[1] - grow]);
            let b = index.cell_of([shi[0] + grow, shi[1] + grow]);
            let span =
                (b[0].saturating_sub(a[0]) + 1).saturating_mul(b[1].saturating_sub(a[1]) + 1);
            if span > 64 || entries.saturating_add(span) > 2_000_000 {
                index.large.push(qi);
                continue;
            }
            entries = entries.saturating_add(span);
            for y in a[1]..=b[1] {
                for x in a[0]..=b[0] {
                    if let Some(bucket) = index.buckets.get_mut(y * n + x) {
                        bucket.push(qi);
                    }
                }
            }
        }
        Some(index)
    }

    fn cell_of(&self, p: [f64; 2]) -> [usize; 2] {
        let f = |k: usize| {
            vec::clamp_to(
                ((vec::at(p, k) - vec::at(self.lo, k)) / vec::at(self.cell, k)).floor(),
                0.,
                (self.n - 1) as f64,
            ) as usize
        };
        [f(0), f(1)]
    }

    /// The indices of the boxes that may contain `screen`, grown by `pad` (each at most once).
    fn candidates(&self, screen: [f64; 2], pad: f64) -> (&[usize], &[usize]) {
        let inside = screen[0] >= self.lo[0] - pad
            && screen[0] <= self.hi[0] + pad
            && screen[1] >= self.lo[1] - pad
            && screen[1] <= self.hi[1] + pad;
        if !inside {
            return (&[], &[]);
        }
        let c = self.cell_of(screen);
        let bucket: &[usize] = self
            .buckets
            .get(c[1] * self.n + c[0])
            .map_or(&[], Vec::as_slice);
        (bucket, self.large.as_slice())
    }
}

/// [`classify_point`], counting the surface ray tests in `tests`.
fn classify_point_counted(
    ctx: &Ctx,
    placement: usize,
    own: &[usize],
    [own_eps, own_tol]: [f64; 2],
    world: Vec3,
    tests: &mut RayTests,
) -> Visibility {
    let screen = ctx.view.screen(world);
    let depth = world.dot(ctx.view.d);
    let toward = -ctx.view.d;
    let mut uncertain = false;
    let mut hits: Vec<Hit> = Vec::new();
    let hidden = {
        let mut check = |qi: usize| -> bool {
            let Some(q) = ctx.scene.get(qi) else {
                return false;
            };
            let Some((slo, shi, dmin)) = ctx.boxes.get(qi) else {
                return false;
            };
            let pad = ctx.eps_other;
            if screen[0] < slo[0] - pad
                || screen[0] > shi[0] + pad
                || screen[1] < slo[1] - pad
                || screen[1] > shi[1] + pad
                || *dmin > depth
            {
                return false;
            }
            let Some(def) = ctx.defs.get(q.body) else {
                return false;
            };
            let (p0, dl) = (q.local(world), q.local_dir(toward));
            let check_face = |fi: usize| -> bool {
                let Some(f) = def.faces.get(fi) else {
                    return false;
                };
                tests.boxes += 1;
                let is_own = qi == placement && own.contains(&fi);
                let Some([l0, l1]) = slab(p0, dl, f.lo, f.hi) else {
                    return false;
                };
                let eps = if is_own { own_eps } else { ctx.eps_other };
                let range = [l0.max(eps), l1];
                if !(range[1] >= range[0]) {
                    return false;
                }
                tests.surfaces += 1;
                hits.clear();
                f.surface.ray_as(&f.analytic, p0, dl, range, &mut hits);
                // A face drawn from a surface within ε of what it is crosses the ray within
                // ε / |n · d| of a hit on that surface, to first order; `None` where there is no
                // normal to cross along, and nothing is known of the face.
                let margin_of = |h: &Hit| -> Option<f64> {
                    if !(f.bound > 0.) {
                        return Some(0.);
                    }
                    let c = f.surface.normal(h.uv)?.dot(dl).abs();
                    (c > 0.).then(|| f.bound / c)
                };
                // The ray's point at `lam`, its signed distance from the surface along the normal
                // at the surface's point nearest it from `h`; `None` where there is no normal.
                let side = |lam: f64, h: &Hit| -> Option<f64> {
                    let q = p0 + dl * lam;
                    let uv = f.surface.inverse(q, Some(h.uv))?;
                    Some((q - f.surface.point(uv)).dot(f.surface.normal(uv)?))
                };
                // Hits nearer the point than `start` are its own surface or rounding.
                let start = if is_own { own_eps } else { ctx.eps_own };
                for h in &hits {
                    // An edge up to its tolerance inside its own face's surface: the ray leaves
                    // that surface again, which hides nothing. Along the ray, `s` from the point,
                    // the distance from the surface is -e + b s + k s^2 to second order, and at
                    // the hit, `lam` away, it is 0 with slope c = |n . d|, so c lam = 2 e - b lam.
                    // Where that is at most twice the tolerance t, e <= t and the ray has been no
                    // deeper than t: where it first runs deeper (b < 0), by b^2 / 4k <=
                    // (t - e) / 2 more. That holds near the edge, as far as a chord t deep in a
                    // surface as large as the face reaches; a ray that runs along its own wall
                    // meets it farther on. A face that waves within that reach can rise in front
                    // of the edge and still leave at so small a slope: halfway it is deeper than t.
                    // The surface at the edge has to face the viewer (b >= 0), or the edge is past
                    // its outline there and hidden, however shallow the ray runs behind it. The
                    // point is up to t from the edge, which turns b by up to t times the curvature
                    // along the ray, (c - b) / lam. A fitted spline leans by more than its distance
                    // from what it was fitted to says: imported walls seen edge-on have their edges up
                    // to 4 t past the outline, and are allowed twice that.
                    let reach = 2. * (2. * (f.hi - f.lo).len() * own_tol).sqrt();
                    if is_own && h.lam <= reach && !h.grazing {
                        let leaving = f.surface.normal(h.uv).map(|n| n.dot(dl));
                        let faces_viewer = |c: f64| {
                            let at = f.surface.inverse(p0, Some(h.uv))?;
                            let b = f.surface.normal(at)?.dot(dl) * c.signum();
                            let fitted = matches!(f.surface, S3::Nurbs(_));
                            let (times, off) = if fitted { (8., 1e-5) } else { (1., 1e-7) };
                            Some(b >= -(times * own_tol * (c.abs() - b) / h.lam + off))
                        };
                        if leaving.is_some_and(|c| {
                            c.abs() * h.lam <= 2. * own_tol && faces_viewer(c) == Some(true)
                        }) && side(0.5 * h.lam, h).is_some_and(|e| e.abs() <= own_tol)
                        {
                            continue;
                        }
                    }
                    let p = f.surface.point(h.uv);
                    // Closer than its margin to the face's boundary, or to `start`, the hit
                    // decides nothing: the face itself may pass on either side of the point, or
                    // miss the ray. A ray within ε of a face's surface that never crosses it is
                    // not seen here.
                    let Some(margin) = margin_of(h) else {
                        uncertain = true;
                        continue;
                    };
                    // The face, within ε of its surface, crosses the ray between two of its
                    // points only where those lie more than ε from the surface on its two sides.
                    // They are measured twice the margin before the hit (not before `start`) and
                    // after it, whatever the surface's shape between: a ray that passes it less
                    // than ε deep, between two crossings or near one where first order fails, has
                    // a point within ε of it there, and the face may miss the ray.
                    if margin > 0. {
                        let before = side((h.lam - 2. * margin).max(start), h);
                        let after = side(h.lam + 2. * margin, h);
                        let crosses = before.zip(after).is_some_and(|(a, b)| {
                            a.abs() > f.bound && b.abs() > f.bound && (a < 0.) != (b < 0.)
                        });
                        if !crosses {
                            uncertain = true;
                            continue;
                        }
                    }
                    let tol = 2. * f.trim.chord_error + 1e-7 * (f.hi - f.lo).len() + margin;
                    // A hit on the boundary is uncertain on either side of it, so the parity test
                    // is left out there: its cost grows with the boundary around the hit, all of a
                    // circle when bodies in line along the view meet each other on their circles.
                    if f.trim.near(p, tol) {
                        uncertain = true;
                        continue;
                    }
                    match f.trim.contains(h.uv) {
                        None => uncertain = true,
                        Some(inside) => {
                            // An unsupported freeform face never hides anything for certain.
                            let unsure = f.freeform && !ctx.freeform;
                            if inside && (unsure || h.grazing || h.lam < start + margin) {
                                uncertain = true;
                            } else if inside {
                                return true;
                            }
                        }
                    }
                }
                false
            };
            let grid = ctx
                .face_grid_of
                .get(qi)
                .and_then(|&at| ctx.face_grids.get(at))
                .map(|g| {
                    g.get_or_init(|| {
                        let up = q.local_dir(ctx.view.y);
                        FaceGrid::new(&def.faces, dl, up, ctx.eps_other)
                    })
                });
            match grid.and_then(|g| g.candidates(p0, ctx.eps_other)) {
                Some(mut faces) => faces.any(check_face),
                None => (0..def.faces.len()).any(check_face),
            }
        };
        match &ctx.placement_index {
            Some(index) if screen[0].is_finite() && screen[1].is_finite() => {
                let (bucket, large) = index.candidates(screen, ctx.eps_other);
                bucket.iter().chain(large).any(|&qi| check(qi))
            }
            _ => (0..ctx.scene.len()).any(check),
        }
    };
    // A point the rays left uncertain is still hidden where its ray runs inside its own body.
    if hidden || (uncertain && runs_inside_its_body(ctx, placement, world, toward, tests)) {
        Visibility::Hidden
    } else if uncertain {
        Visibility::Uncertain
    } else {
        Visibility::Visible
    }
}

/// Whether the ray toward the viewer from `world`, a point on placement `placement`'s body,
/// certainly runs inside that body for a while: a point of it a short way along is inside the
/// body, by the parity of the body's faces a ray from there crosses (#31049). The body's faces
/// then bound a solid ([`Prepared::closed`]) the ray has to leave again before the viewer, so
/// the point is hidden whatever an occluder's edge leaves undecided further along (a back edge
/// whose ray leaves the body exactly through a front edge). It is used only where the visibility
/// rays left the point uncertain, and says no wherever anything is unsure: a body that is not
/// closed, a face within a bound of its surface or one that is not a plane, quadric or torus
/// (whose crossings are all found in closed form), or, in each of three directions tried, a
/// crossing that grazes, lies near a face's boundary or cannot be placed in or out of its face.
/// The first direction with none of those answers.
fn runs_inside_its_body(
    ctx: &Ctx,
    placement: usize,
    world: Vec3,
    toward: Vec3,
    tests: &mut RayTests,
) -> bool {
    let Some(q) = ctx.scene.get(placement) else {
        return false;
    };
    let Some(def) = ctx.defs.get(q.body) else {
        return false;
    };
    let inside = ctx.insides.get(q.body);
    let inside = inside.and_then(|i| i.get_or_init(|| Inside::of(def, ctx.eps_own)).as_ref());
    let Some(Inside { step, rays }) = inside else {
        return false;
    };
    let step = *step;
    let inside = q.local(world + toward * step);
    let mut hits: Vec<Hit> = Vec::new();
    // Each face's box grown by the step, so a face the point lies on or beside is not cut off by
    // its box's side through the point.
    let pad = Vec3::new(step, step, step);
    // The first direction whose every crossing is clear answers; one that is not is left.
    let parity = rays.iter().find_map(|(d, grid)| {
        let d = *d;
        // Whether the ray crosses face `fi`, as a count; `None` where that is unsure.
        let crossings_of = |fi: usize| -> Option<usize> {
            let Some(f) = def.faces.get(fi) else {
                return Some(0);
            };
            tests.boxes += 1;
            let Some([l0, l1]) = slab(inside, d, f.lo - pad, f.hi + pad) else {
                return Some(0);
            };
            // From a step behind the point (`slab` starts at it): a surface it lies on, or
            // within rounding of, is crossed near it on one side or the other, and is seen.
            let range = [l0.min(-step), l1];
            if !(range[1] >= range[0]) {
                return Some(0);
            }
            tests.surfaces += 1;
            hits.clear();
            f.surface.ray_as(&f.analytic, inside, d, range, &mut hits);
            let mut crossings = 0;
            for h in &hits {
                // Nearer than half the step, the point may be on either side of the surface.
                if h.grazing || h.lam.abs() <= 0.5 * step {
                    return None;
                }
                if h.lam < 0. {
                    continue;
                }
                let p = f.surface.point(h.uv);
                let tol = 2. * f.trim.chord_error + 1e-7 * (f.hi - f.lo).len();
                if f.trim.near(p, tol) {
                    return None;
                }
                if f.trim.contains(h.uv)? {
                    crossings += 1;
                }
            }
            Some(crossings)
        };
        let crossings: usize = match grid.candidates(inside, 2. * step) {
            Some(faces) => faces.map(crossings_of).sum::<Option<usize>>()?,
            None => (0..def.faces.len())
                .map(crossings_of)
                .sum::<Option<usize>>()?,
        };
        Some(crossings % 2 == 1)
    });
    parity == Some(true)
}

/// Phase timing where a clock exists.
struct Clock {
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    last: std::cell::Cell<std::time::Instant>,
}

impl Clock {
    fn start() -> Clock {
        Clock {
            #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
            last: std::cell::Cell::new(std::time::Instant::now()),
        }
    }
    fn lap(&self) -> f64 {
        #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
        {
            let now = std::time::Instant::now();
            let ms = now.duration_since(self.last.get()).as_secs_f64() * 1e3;
            self.last.set(now);
            ms
        }
        #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
        0.
    }
}

/// Ray parameter range inside an axis-aligned box.
fn slab(p: Vec3, d: Vec3, lo: Vec3, hi: Vec3) -> Option<[f64; 2]> {
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for (o, dd, a, b) in [
        (p.x, d.x, lo.x, hi.x),
        (p.y, d.y, lo.y, hi.y),
        (p.z, d.z, lo.z, hi.z),
    ] {
        if dd.abs() < 1e-300 {
            if o < a || o > b {
                return None;
            }
        } else {
            let (x, y) = ((a - o) / dd, (b - o) / dd);
            t0 = t0.max(x.min(y));
            t1 = t1.min(x.max(y));
        }
    }
    (t1 >= t0.max(0.)).then_some([t0.max(0.), t1])
}

/// Whether `knots` for `count` control points are clamped: the first and the last degree + 1
/// knots each equal.
fn clamped(knots: &[f64], count: usize) -> bool {
    let Some(order) = knots.len().checked_sub(count).filter(|order| *order >= 2) else {
        return false;
    };
    let equal = |k: Option<&[f64]>| k.is_some_and(|k| k.iter().all(|x| Some(x) == k.first()));
    equal(knots.get(..order)) && equal(knots.get(knots.len() - order..))
}

#[cfg(test)]
mod tests;
