//! 3D sketch curves (wires): polylines with explicit coordinates that a sketch carries besides its
//! planar geometry — included 3D edges, curves projected onto surfaces, intersection curves.
//! They are reference geometry: drawn and usable as paths, not part of profiles or the solver.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::det::DetMath;
use cad_geom::vec_geom::{distance_along_polyline, ends_apart_3d, laid_end_to_end, length_along_polyline, polyline_length_3d};
use cad_values::{Plane, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use crate::link::{Link, LinkGeom, LinkKind, LinkSource};
use crate::model::{Result, Sketch, SketchError, in_range3, radius_in_range};
use crate::wire_blend::WireBlend;
use crate::wire_solve::{WireConstraintKind, WirePoint};

/// Most points one wire may have.
pub const MAX_WIRE_POINTS: usize = 100_000;
/// A drawn id must fit the same byte limit when the sketch is reopened.
const MAX_WIRE_ID_BYTES: usize = 512;
/// The default brush diameter in millimetres.
pub const DEFAULT_INK_DIAMETER: f64 = 1.0;

/// Coordinate meaning of a stored wire and its editable fit points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WireSpace {
    /// Legacy drawn or detached geometry remains physically fixed in the world.
    #[default]
    World,
    /// Geometry follows the sketch's owning component placement.
    Component,
}

impl WireSpace {
    /// Coordinate semantics of a retained legacy producer, including a currently lost link.
    pub fn from_legacy_link(link: &Link) -> Self {
        match (&link.kind, &link.source) {
            (LinkKind::Include, _)
            | (
                _,
                LinkSource::OnSurface { .. }
                | LinkSource::Intersection { .. }
                | LinkSource::Iso { .. }
                | LinkSource::Helix { .. }
                | LinkSource::FaceOffset { .. },
            ) => Self::Component,
            _ => Self::World,
        }
    }
}

/// An exact circular arc drawn in 3D space: centre, unit normal of its plane, radius, and the
/// arc from `start` to `end` counter-clockwise about `normal` (through the wire's middle fit
/// point). All coordinates are in the wire's `space`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireArc {
    pub center: Vec3,
    pub normal: Vec3,
    pub radius: f64,
    pub start: Vec3,
    pub end: Vec3,
}

/// A control point spline drawn in 3D space: the clamped uniform B-spline of `degree` over the
/// wire's `fit` points, which are its control points. The curve touches only the first and the
/// last of them; the others pull it towards them. Fewer control points than `degree + 1` lower
/// the degree to one less than their count, as for a control spline on the sketch plane
/// ([`crate::curves::bspline_beziers`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireControl {
    pub degree: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    pub id: String,
    /// Polyline in `space` coordinates.
    pub pts: Vec<Vec3>,
    #[serde(default)]
    pub space: WireSpace,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Drawn in a 3D sketch: the points the curve was drawn through (one: a point; two: a
    /// line; more: a smooth spline). `pts` is made from them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fit: Vec<Vec3>,
    /// Brush stroke diameter in millimetres. Absent on ordinary sketch curves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink_diameter: Option<f64>,
    /// Custom brush stroke sRGB color. The theme supplies the color when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink_color: Option<[u8; 3]>,
    /// Drawn in a 3D sketch as an exact circular arc: the analytic curve, whose `fit` points
    /// are its three defining points (start, through, end) and whose `pts` are its samples.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<WireArc>,
    /// Drawn in a 3D sketch as a control point spline: its `fit` points are its control points
    /// (the curve passes through the first and the last only) and its `pts` are its samples.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<WireControl>,
    /// A linked curve's exact geometry where its source has one (an included edge or sketch
    /// curve, an intersection curve): record curves end to end along `pts`, in `space`
    /// coordinates. Empty for a curve known only as its points (projected onto a face, iso
    /// curves). Set when the link is resolved, with `pts`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exact: Vec<WireCurve>,
    /// Of an offset curve's link (`LinkSource::FaceOffset`): what this curve comes from. A refresh
    /// keeps the curve's id only with a curve from the same piece and place
    /// ([`Sketch::refresh_link_wires`]). Empty for every other link's.
    #[serde(default, skip_serializing_if = "WireSource::is_empty")]
    pub source: WireSource,
    /// A 3D blend curve's two curve ends and continuity (#34066): the blend is made again from
    /// them as they move ([`Sketch::follow_blends`]). Absent on every other curve, and on blends
    /// saved before it, which keep the shape they were made with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<WireBlend>,
}

/// What one curve of an offset curve's link comes from ([`Wire::source`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WireSource {
    /// The persistent name of the model edge or face the picked source runs on along that the curve
    /// comes from. Empty for a curve of the picked source itself.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub piece: String,
    /// The parts of that piece it comes from, each from and to, in mm from the piece's start, and the
    /// length of the whole piece: they tell two curves of one piece apart. From and to are as the
    /// piece's own curve runs, so from is the larger where the piece is read against it. Empty where
    /// not known (a design saved before they were kept).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<[f64; 3]>,
}

impl WireSource {
    /// Whether it says nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.piece.is_empty() && self.spans.is_empty()
    }
}

/// How a link's wires were told among those its source gives now ([`Sketch::reread_link_wires`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reread {
    /// By where they lie.
    There,
    /// None lies where one did: by where along the source they say they are.
    Along,
    /// None of them was found.
    Nowhere,
}

/// One exact piece of a 3D sketch curve ([`Wire::exact`]): a record curve on its interval.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WireCurve {
    pub curve: solidcraft_kernel::api::record::brep::Curve,
    pub interval: [f64; 2],
}

impl WireCurve {
    /// The piece carried by the rigid motion `point` of points and `vector` of directions (a
    /// placement). `None` for an intersection curve, whose surfaces are not carried here.
    pub fn mapped(&self, point: &impl Fn(Vec3) -> Vec3, vector: &impl Fn(Vec3) -> Vec3) -> Option<WireCurve> {
        use solidcraft_kernel::api::record::brep::{Curve, Frame};
        let a = |q: [f64; 3]| Vec3::new(q[0], q[1], q[2]);
        let b = |v: Vec3| [v.x, v.y, v.z];
        let p = |q: [f64; 3]| b(point(a(q)));
        let frame = |f: &Frame| Frame { origin: p(f.origin), x_axis: b(vector(a(f.x_axis))), y_axis: b(vector(a(f.y_axis))) };
        let curve = match &self.curve {
            Curve::Line { start, end } => Curve::Line { start: p(*start), end: p(*end) },
            Curve::Circle { frame: f, radius } => Curve::Circle { frame: frame(f), radius: *radius },
            Curve::Ellipse { frame: f, radii } => Curve::Ellipse { frame: frame(f), radii: *radii },
            Curve::Polyline { points } => Curve::Polyline { points: points.iter().map(|q| p(*q)).collect() },
            Curve::Spline { knots, points } => Curve::Spline { knots: knots.clone(), points: points.iter().map(|q| p(*q)).collect() },
            Curve::RationalSpline { knots, homogeneous } => Curve::RationalSpline {
                knots: knots.clone(),
                homogeneous: homogeneous
                    .iter()
                    .map(|h| {
                        let q = point(a([h[0], h[1], h[2]]) * (1.0 / h[3]));
                        [q.x * h[3], q.y * h[3], q.z * h[3], h[3]]
                    })
                    .collect(),
            },
            Curve::SurfaceIntersection { .. } => return None,
        };
        Some(WireCurve { curve, interval: self.interval })
    }
}

impl Wire {
    /// The wire carried by the rigid motion `point` of points and `vector` of directions: its
    /// points, fit points and exact curves (dropped where one cannot be carried, leaving the
    /// points).
    pub fn map(&mut self, point: impl Fn(Vec3) -> Vec3, vector: impl Fn(Vec3) -> Vec3) {
        for q in self.pts.iter_mut().chain(&mut self.fit) {
            *q = point(*q);
        }
        if let Some(arc) = &mut self.arc {
            let normal = vector(arc.normal);
            arc.center = point(arc.center);
            arc.start = point(arc.start);
            arc.end = point(arc.end);
            arc.normal = normal.normalized().unwrap_or(arc.normal);
            arc.radius = arc.center.dist(arc.start);
        }
        self.exact = self.exact.iter().map(|c| c.mapped(&point, &vector)).collect::<Option<_>>().unwrap_or_default();
    }

    /// A drawn control point spline's exact curve ([`control_curve`]); `None` for any other wire.
    pub fn control_curve(&self) -> Option<WireCurve> {
        control_curve(&self.fit, self.control?.degree)
    }

    /// The samples this drawn spline or line has when its points are `fit`: over them for a
    /// control point spline, through them otherwise.
    pub(crate) fn samples_of(&self, fit: &[Vec3]) -> Result<Vec<Vec3>> {
        match self.control {
            Some(control) => drawn_control(fit, control.degree),
            None => drawn_polyline(fit),
        }
    }
}

/// Most fit points of a drawn 3D curve.
pub const MAX_FIT_POINTS: usize = 500;

/// The polyline of a drawn 3D curve through `fit`: the point itself, the line, or the centripetal
/// Catmull–Rom spline through the points (smooth, no overshoot loops), sampled
/// ([`solidcraft_geom::catmull_rom`] has the curve itself, exactly).
pub fn fit_polyline(fit: &[Vec3]) -> Vec<Vec3> {
    solidcraft_geom::catmull_rom::samples(fit)
}

/// Fewest control points of a 3D control point spline: two would make a line.
pub const MIN_CONTROL_POINTS: usize = 3;

/// Polyline samples per knot span of a 3D control point spline.
const CONTROL_SPAN_SAMPLES: usize = 24;

/// The degree of the control point spline of `degree` over `n` control points.
fn control_degree(n: usize, degree: u8) -> usize {
    usize::from(degree).min(n.saturating_sub(1)).max(1)
}

/// The knots of the clamped uniform B-spline of degree `k` over `n` control points, on [0, 1]:
/// each end `k + 1` times, and the `n - k` spans between them of equal length.
fn control_knots(n: usize, k: usize) -> Vec<f64> {
    let spans = n.saturating_sub(k).max(1);
    let mut knots = vec![0.0; k + 1];
    knots.extend((1..spans).map(|i| i as f64 / spans as f64));
    knots.extend(std::iter::repeat_n(1.0, k + 1));
    knots
}

/// The control point spline of `degree` over `ctrl` as its exact curve, on [0, 1]: the clamped
/// uniform B-spline ([`WireControl`]). `None` for fewer than two control points or degree 0.
pub fn control_curve(ctrl: &[Vec3], degree: u8) -> Option<WireCurve> {
    if ctrl.len() < 2 || degree == 0 {
        return None;
    }
    let knots = control_knots(ctrl.len(), control_degree(ctrl.len(), degree));
    let points = ctrl.iter().map(|p| [p.x, p.y, p.z]).collect();
    Some(WireCurve { curve: solidcraft_kernel::api::record::brep::Curve::Spline { knots, points }, interval: [0.0, 1.0] })
}

/// The polyline of the control point spline of `degree` over `ctrl`: each knot span as its
/// Bézier piece ([`solidcraft_geom::bspline::segment`], the pieces a sweep follows), sampled
/// evenly, from the first control point to the last. Empty when the spline does not evaluate.
pub fn control_polyline(ctrl: &[Vec3], degree: u8) -> Vec<Vec3> {
    control_samples(ctrl, degree).unwrap_or_default()
}

fn control_samples(ctrl: &[Vec3], degree: u8) -> Option<Vec<Vec3>> {
    use solidcraft_geom::bspline::{HPoint, bezier_point, segment};
    let (first, last) = (*ctrl.first()?, *ctrl.last()?);
    if ctrl.len() < 2 || degree == 0 {
        return None;
    }
    let k = control_degree(ctrl.len(), degree);
    let knots = control_knots(ctrl.len(), k);
    let h: Vec<HPoint> = ctrl.iter().map(|p| HPoint::weighted(*p, 1.0)).collect();
    let mut breaks = knots.clone();
    breaks.dedup();
    let mut out = Vec::with_capacity(breaks.len() * CONTROL_SPAN_SAMPLES + 1);
    out.push(first);
    for span in breaks.windows(2) {
        let (a, b) = (*span.first()?, *span.get(1)?);
        let (_, piece) = segment(k, &knots, &h, a, b).ok()?;
        for i in 1..=CONTROL_SPAN_SAMPLES {
            out.push(bezier_point(&piece, i as f64 / CONTROL_SPAN_SAMPLES as f64).project()?);
        }
    }
    // The curve ends on its last control point: the same point, not one rounded beside it.
    *out.last_mut()? = last;
    Some(out)
}

/// Chord-height tolerance (mm) when sampling a drawn 3D arc into `pts`.
pub(crate) const ARC_TOL: f64 = 1e-3;

/// The circular arc through `start`, `through` and `end` — the three points uniquely define
/// it — running counter-clockwise about the plane normal from `start` through `through` to
/// `end`. `None` when the points coincide, are collinear (no circle through them) or the
/// circle is out of range.
pub fn arc_from_3_points(start: Vec3, through: Vec3, end: Vec3) -> Option<WireArc> {
    let (b, c) = (through - start, end - start);
    if b.len2() < 1e-18 || c.len2() < 1e-18 {
        return None;
    }
    let n = b.cross(c);
    // Collinear points make |n| vanish relative to the chord lengths; scale the test with them.
    if n.len2() < 1e-18 * b.len2() * c.len2() {
        return None;
    }
    let normal = n.normalized()?;
    let center = start + (n.cross(b) * c.len2() + c.cross(n) * b.len2()) * (0.5 / n.len2());
    let radius = center.dist(start);
    if !center.is_finite() || !radius_in_range(radius) {
        return None;
    }
    Some(WireArc { center, normal, radius, start, end })
}

/// The sweep of an exact 3D arc: the angle in (0, 2π) from `start` to `end` counter-clockwise
/// about `normal`.
pub fn arc_sweep(arc: &WireArc) -> f64 {
    let (u, v) = (arc.start - arc.center, arc.end - arc.center);
    let a = u.cross(v).dot(arc.normal).det_atan2(u.dot(v));
    if a <= 0.0 { a + std::f64::consts::TAU } else { a }
}

/// The polyline of an exact 3D arc, sampled so every chord's sagitta stays within `tol`.
pub fn arc_polyline(arc: &WireArc, tol: f64) -> Vec<Vec3> {
    let sweep = arc_sweep(arc);
    if !(arc.radius > 0.0) || !arc.radius.is_finite() || !sweep.is_finite() {
        return vec![arc.start, arc.end];
    }
    // Sagitta of a chord spanning Δ on a circle r: r(1 − cos(Δ/2)) ≤ tol.
    let max_step = (2.0 * (1.0 - (tol / arc.radius).clamp(0.0, 1.0)).det_acos()).max(1e-4);
    let n = (sweep / max_step).ceil() as usize;
    let n = n.clamp(2, MAX_WIRE_POINTS);
    let u = arc.start - arc.center;
    let e = arc.normal.cross(u); // in the arc's plane, perpendicular to u, same length
    let mut out = Vec::with_capacity(n + 1);
    for k in 0..=n {
        let t = sweep * k as f64 / n as f64;
        out.push(if k == n { arc.end } else { arc.center + u * t.det_cos() + e * t.det_sin() });
    }
    out
}

/// Is a saved arc consistent: in range, unit normal, and its ends on the circle?
fn arc_ok(arc: &WireArc, fit: &[Vec3]) -> bool {
    let on_circle = |p: Vec3| (arc.center.dist(p) - arc.radius).abs() < 1e-6 * arc.radius.max(1.0);
    in_range3(arc.center)
        && in_range3(arc.start)
        && in_range3(arc.end)
        && arc.normal.is_finite()
        && (arc.normal.len() - 1.0).abs() < 1e-6
        && radius_in_range(arc.radius)
        && fit.len() == 3
        && on_circle(arc.start)
        && on_circle(arc.end)
}

/// Is a saved control point spline consistent: a drawn curve that is nothing else, with a
/// degree and a count of control points the spline can have?
fn control_ok(control: &WireControl, w: &Wire) -> bool {
    control_degree_ok(control.degree)
        && (MIN_CONTROL_POINTS..=MAX_FIT_POINTS).contains(&w.fit.len())
        && w.link.is_none()
        && w.arc.is_none()
        && w.exact.is_empty()
}

fn clean(w: &[Vec3]) -> Option<Vec<Vec3>> {
    if w.is_empty() || w.len() > MAX_WIRE_POINTS {
        return None;
    }
    if let [p] = w {
        return in_range3(*p).then(|| vec![*p]);
    }
    let mut out: Vec<Vec3> = Vec::new();
    for p in w {
        if !in_range3(*p) {
            return None;
        }
        if out.last().is_none_or(|l| l.dist(*p) > 1e-9) {
            out.push(*p);
        }
    }
    (out.len() >= 2).then_some(out)
}

fn clean_wires(wires: &[Vec<Vec3>]) -> Result<Vec<Vec<Vec3>>> {
    if wires.len() > crate::link::MAX_LINK_ENTITIES || wires.iter().fold(0usize, |n, w| n.saturating_add(w.len())) > 1_000_000 {
        return Err(SketchError::Invalid("3D linked curves exceed the stored geometry budget".into()));
    }
    wires.iter().map(|w| clean(w).ok_or_else(|| SketchError::Invalid("3D linked curve points out of range or coincident".into()))).collect()
}

/// The polyline of a drawn 3D curve through `fit`: checked for the count, the range and repeats,
/// then made by [`fit_polyline`].
pub(crate) fn drawn_polyline(fit: &[Vec3]) -> Result<Vec<Vec3>> {
    if fit.is_empty() || fit.len() > MAX_FIT_POINTS {
        return Err(SketchError::Invalid(format!("a 3D curve needs 1 to {MAX_FIT_POINTS} points")));
    }
    if fit.iter().any(|p| !in_range3(*p)) {
        return Err(SketchError::Invalid("3D point out of range".into()));
    }
    if fit.windows(2).any(|w| w[0].dist(w[1]) < 1e-9) {
        return Err(SketchError::Invalid("the points of a 3D curve must differ".into()));
    }
    let pts = fit_polyline(fit);
    if pts.iter().any(|p| !in_range3(*p)) {
        return Err(SketchError::Invalid("3D spline samples out of range".into()));
    }
    Ok(pts)
}

/// Whether a 3D control point spline may have this degree.
fn control_degree_ok(degree: u8) -> bool {
    (1..=cad_values::MAX_BEZIER_DEGREE).contains(&usize::from(degree))
}

/// The samples of a 3D control point spline of `degree` over `ctrl`, the control points checked
/// first.
pub(crate) fn drawn_control(ctrl: &[Vec3], degree: u8) -> Result<Vec<Vec3>> {
    if !(MIN_CONTROL_POINTS..=MAX_FIT_POINTS).contains(&ctrl.len()) {
        return Err(SketchError::Invalid(format!("a 3D control point spline needs {MIN_CONTROL_POINTS} to {MAX_FIT_POINTS} control points")));
    }
    if !control_degree_ok(degree) {
        return Err(SketchError::Invalid(format!("a 3D control point spline has degree 1 to {}", cad_values::MAX_BEZIER_DEGREE)));
    }
    if ctrl.iter().any(|p| !in_range3(*p)) {
        return Err(SketchError::Invalid("3D point out of range".into()));
    }
    if ctrl.windows(2).any(|w| w[0].dist(w[1]) < 1e-9) {
        return Err(SketchError::Invalid("neighbouring control points of a 3D curve must differ".into()));
    }
    control_samples(ctrl, degree)
        .filter(|pts| pts.iter().all(|p| in_range3(*p)))
        .ok_or_else(|| SketchError::Invalid("3D spline samples out of range".into()))
}

/// Refuse a sketch whose 3D curves would hold more than `count` curves or `points` points.
fn check_wire_budget(count: usize, points: usize) -> Result<()> {
    if count > crate::link::MAX_LINK_ENTITIES || points > 1_000_000 {
        return Err(SketchError::Invalid("3D curves exceed the stored geometry budget".into()));
    }
    Ok(())
}

/// The pieces of its source a curve of an offset's link is joined from, by name, and where along each
/// it lies ([`WireSource::spans`]).
pub type WirePieces = BTreeMap<String, Vec<[f64; 3]>>;

/// A way to tell a place along a piece: from where to where, and how many mm of the piece one is.
type Reading = fn([f64; 3]) -> ([f64; 2], f64);

/// How a place along a piece is told in another reading of the piece, which may be longer or shorter:
/// by its share of the whole, by its distance from the start, or by that from the end.
const READINGS: [Reading; 3] = [
    |[from, to, whole]| ([from / whole, to / whole], whole),
    |[from, to, _]| ([from, to], 1.0),
    |[from, to, whole]| ([whole - to, whole - from], 1.0),
];

/// What two curves that lie in the same place have in common.
#[derive(Clone, Copy)]
struct Common {
    /// How much of the shorter one, in thousandths.
    part: u64,
    /// Its length in thousandths of a mm, however the places are told: of several curves within one
    /// the longest has the most.
    length: u64,
}

impl Common {
    /// `shared` of the length `shorter` of the shorter of two curves, `mm` long. `None` for a half (within a
    /// rounding) or less: what the two share says no more than that they are near each other, and two
    /// curves beside each other may both have half of a third.
    fn of(shared: f64, shorter: f64, mm: f64) -> Option<Self> {
        let part = shared / shorter;
        let thousandths = |x: f64| (x * 1000.0).round() as u64;
        (part > 0.5 + 1e-6).then(|| Self { part: thousandths(part), length: thousandths(mm) })
    }
}

/// What two curves have in common of the pieces they share, their places along them told by `read`;
/// how long that is, along the pieces as `b` has them.
fn same_place(a: &WirePieces, b: &WirePieces, read: Reading) -> Option<Common> {
    let read = |[from, to, whole]: [f64; 3]| read([from.min(to), from.max(to), whole]);
    let length = |spans: &[[f64; 3]]| spans.iter().map(|s| read(*s).0).map(|[lo, hi]| (hi - lo).max(0.0)).sum::<f64>();
    let common = |a: [f64; 2], b: [f64; 2]| (a[1].min(b[1]) - a[0].max(b[0])).max(0.0);
    let (mut shared, mut mm, mut of_a, mut of_b) = (0.0, 0.0, 0.0, 0.0);
    for (piece, a) in a {
        let Some(b) = b.get(piece) else { continue };
        for (a, b) in a.iter().flat_map(|a| b.iter().map(|b| (read(*a).0, read(*b)))) {
            let both = common(a, b.0);
            shared += both;
            mm += both * b.1;
        }
        of_a += length(a);
        of_b += length(b);
    }
    Common::of(shared, of_a.min(of_b), mm)
}

/// What two curves have in common, told by their points: how much of the shorter runs along the
/// other, to a hundredth of the longer's length and a tenth of its own. That is well past what the
/// fit of an offset and its points are off by; where an offset comes back beside itself as near,
/// [`lies_where`] tells its two sides apart. One beside the end of the other, however small the gap
/// between them, has no more than that tenth near it, not the half it takes ([`Common`]).
fn same_line(a: &[Vec3], b: &[Vec3]) -> Option<Common> {
    let [of_a, of_b] = [a, b].map(polyline_length_3d);
    let (short, long) = if of_a <= of_b { (a, b) } else { (b, a) };
    let (least, most) = (of_a.min(of_b), of_a.max(of_b));
    let shared = length_along_polyline(short, long, (0.01 * most).min(0.1 * least));
    Common::of(shared, least, shared)
}

/// How near two curves are to each other, for half of the shorter one.
fn apart(a: &[Vec3], b: &[Vec3]) -> f64 {
    let (short, long) = if polyline_length_3d(a) <= polyline_length_3d(b) { (a, b) } else { (b, a) };
    distance_along_polyline(short, long)
}

/// Which of the curves `was` each of `now` lies where it did, told by their points alone
/// ([`same_line`]). Two of the curves of one list can lie beside each other so near that a curve of
/// the other list is in the place of both (an offset round a long narrow slot, cut in its two sides):
/// it is only in that of the nearer.
fn lies_where(was: &[&[Vec3]], now: &[&[Vec3]]) -> Vec<Option<usize>> {
    let mut on: BTreeMap<(usize, usize), Common> = BTreeMap::new();
    for (i, a) in was.iter().enumerate() {
        on.extend(now.iter().enumerate().filter_map(|(j, b)| Some(((i, j), same_line(a, b)?))));
    }
    let off = |(i, j): (usize, usize)| was.get(i).zip(now.get(j)).map_or(f64::INFINITY, |(a, b)| apart(a, b));
    let nearer = |at: (usize, usize), other: (usize, usize), two: Option<(&&[Vec3], &&[Vec3])>| {
        at != other && on.contains_key(&other) && two.is_some_and(|(a, b)| same_line(a, b).is_some()) && off(other) < off(at)
    };
    let beside = |(i, j): (usize, usize)| {
        (0..was.len()).any(|k| nearer((i, j), (k, j), was.get(i).zip(was.get(k))))
            || (0..now.len()).any(|k| nearer((i, j), (i, k), now.get(j).zip(now.get(k))))
    };
    goes_on_where(was.len(), now.len(), |i, j| on.get(&(i, j)).copied().filter(|_| !beside((i, j))))
}

/// The curves of `all` that have a part of `piece`, by their place in it, and those parts.
fn on_piece<'a>(all: &'a [WirePieces], piece: &str) -> Vec<(usize, &'a [[f64; 3]])> {
    all.iter().enumerate().filter_map(|(k, pieces)| Some((k, pieces.get(piece)?.as_slice()))).collect()
}

/// The parts `spans` of a piece told from its other end.
fn turned(spans: &[[f64; 3]]) -> Vec<[f64; 3]> {
    spans.iter().map(|[from, to, whole]| [whole - from, whole - to, *whole]).collect()
}

/// `now`, what the curves `wires` come from, with each piece told from the end that `was`, what
/// `held` came from, told it from. An edge is read as its face's loop runs, which is the other way
/// once the face is turned over, and from the edge's other face; and its curve may be made anew the
/// other way round. Either shows as a piece read along its curve before and against it now, or the
/// reverse. Which of the two turned, the curves say: each of `held` is paired with the one of
/// `wires` where it was, the nearest first, and the piece is told the way round that has the pairs
/// share more.
fn told_as_before(held: &[&Wire], was: &[WirePieces], wires: &[Vec<Vec3>], now: &[WirePieces]) -> Vec<WirePieces> {
    let against = |on: &[(usize, &[[f64; 3]])]| on.iter().any(|(_, spans)| spans.iter().any(|[from, to, _]| from > to));
    let alone = |spans: Vec<[f64; 3]>| WirePieces::from([(String::new(), spans)]);
    let mut told = now.to_vec();
    for piece in now.iter().flat_map(BTreeMap::keys).collect::<BTreeSet<_>>() {
        let (before, after) = (on_piece(was, piece), on_piece(now, piece));
        if before.is_empty() || against(&before) == against(&after) {
            continue;
        }
        let mut pairs = Vec::new();
        for (i, a) in &before {
            for (j, b) in &after {
                let (Some(old), Some(new)) = (held.get(*i), wires.get(*j)) else { continue };
                pairs.push((ends_apart_3d(&old.pts, new), *i, *j, *a, *b));
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut paired = [BTreeSet::new(), BTreeSet::new()];
        pairs.retain(|(_, i, j, ..)| {
            let free = !paired[0].contains(i) && !paired[1].contains(j);
            free && paired[0].insert(*i) && paired[1].insert(*j)
        });
        // by the reading that has them share the most: the piece may be longer or shorter too
        let shared = |way: fn(&[[f64; 3]]) -> Vec<[f64; 3]>| {
            let by = |read| pairs.iter().filter_map(|(.., a, b)| same_place(&alone(a.to_vec()), &alone(way(b)), read)).map(|on| on.part).sum::<u64>();
            READINGS.into_iter().map(by).max()
        };
        if shared(turned) > shared(<[_]>::to_vec) {
            for spans in told.iter_mut().filter_map(|pieces| pieces.get_mut(piece)) {
                *spans = turned(spans);
            }
        }
    }
    told
}

/// What a choice of curves that go on comes to: how many do, the length they share, and how many of
/// them are at the place they were.
type Best = (usize, u64, usize);

/// A curve of a link: the pieces it comes from and its points.
type Placed<'a> = (&'a WirePieces, &'a [Vec3]);

/// Which of the curves `was` each of `now` goes on from, both of the same pieces and in their order
/// along them. A curve goes on only where it was ([`Common`]), in order: as many as can, then those
/// that share the longest part, then place for place where there are as many as before, then the
/// first. So a gap that moves, opens or closes leaves the curves beside it theirs; one that goes does
/// not pass its id to the next; a curve made of several, or one of several made of one, goes on from
/// or as the longest; and one found nowhere near where it was goes. Those left are then matched in
/// any order (on a ring a gap may pass its start, and the curve across that is the last). Where the
/// piece is longer or shorter than it was, its curves may have kept their distance from one of its
/// ends and not their share of it: the reading by which most go on is taken, and a curve that two
/// such readings find different ones for goes on from none.
///
/// Where a curve does not say where it lies (a design saved before they did), all go by their order
/// alone, as they did then, while there are as many as before or more, and so do links whose curves
/// never say. Of fewer that say, some have gone or several are one now, which their order can't tell:
/// the same rule is then read from where the curves are, and where that finds none for any of them
/// (the model has changed as well), from where their lengths and the gaps between them put them along
/// the piece.
fn goes_on_from(was: &[Placed<'_>], now: &[Placed<'_>]) -> Vec<Option<usize>> {
    let say = |all: &[Placed<'_>]| all.iter().all(|(pieces, _)| !pieces.is_empty() && pieces.values().all(|spans| !spans.is_empty()));
    let pieces = |all: &[Placed<'_>]| all.iter().map(|(pieces, _)| (*pieces).clone()).collect::<Vec<_>>();
    if say(was) && say(now) {
        return goes_on_along(&pieces(was), &pieces(now));
    }
    if now.len() < was.len() && say(now) {
        let held = lines(was);
        let found = lies_where(&held, &lines(now));
        if found.iter().any(Option::is_some) {
            return found;
        }
        // all of one piece, or how they lie along it can't be told from their lengths
        let mut names = was.iter().chain(now).map(|(pieces, _)| pieces.keys().collect::<Vec<_>>());
        let one = names.next().filter(|first| first.len() == 1 && names.all(|n| n == *first)).and_then(|n| n.first().copied());
        if let Some(piece) = one {
            // the piece is taken to start with the first and to end with the last
            let spans = laid_end_to_end(&held);
            let whole = spans.last().map_or(0.0, |s| s[1]);
            let against = now.iter().flat_map(|(pieces, _)| pieces.values().flatten()).any(|[from, to, _]| from > to);
            let told = |&[from, to]: &[f64; 2]| if against { [whole - from, whole - to, whole] } else { [from, to, whole] };
            let laid: Vec<_> = spans.iter().map(|s| WirePieces::from([(piece.clone(), vec![told(s)])])).collect();
            return goes_on_along(&laid, &pieces(now));
        }
    }
    (0..now.len()).map(|k| (k < was.len()).then_some(k)).collect()
}

/// [`goes_on_from`] of curves that say where they lie.
fn goes_on_along(was: &[WirePieces], now: &[WirePieces]) -> Vec<Option<usize>> {
    let by = |read| goes_on_where(was.len(), now.len(), |i, j| same_place(was.get(i)?, now.get(j)?, read));
    let read = READINGS.map(by);
    let count = |found: &Vec<Option<usize>>| found.iter().flatten().count();
    let most = read.iter().map(count).max().unwrap_or_default();
    let best: Vec<_> = read.iter().filter(|found| count(found) == most).collect();
    let agreed = |k: usize| {
        let mut said = best.iter().map(|found| found.get(k).copied().flatten());
        let first = said.next().flatten();
        first.filter(|_| said.all(|at| at == first))
    };
    (0..now.len()).map(agreed).collect()
}

/// [`goes_on_from`] of `was` curves and `now` new ones, `common` what one of each has in common.
fn goes_on_where(was: usize, now: usize, common: impl Fn(usize, usize) -> Option<Common>) -> Vec<Option<usize>> {
    let shared: BTreeMap<(usize, usize), u64> =
        (0..was).flat_map(|i| (0..now).map(move |j| (i, j))).filter_map(|at| Some((at, common(at.0, at.1)?.length))).collect();
    // the best that the curves from `i` and from `j` on come to
    let mut best: BTreeMap<(usize, usize), Best> = BTreeMap::new();
    let mut goes: BTreeSet<(usize, usize)> = BTreeSet::new();
    let at = |best: &BTreeMap<(usize, usize), Best>, i: usize, j: usize| best.get(&(i, j)).copied().unwrap_or_default();
    for i in (0..was).rev() {
        for j in (0..now).rev() {
            let mut most = at(&best, i + 1, j).max(at(&best, i, j + 1));
            if let Some(shared) = shared.get(&(i, j)) {
                let (count, sum, placed) = at(&best, i + 1, j + 1);
                let on = (count + 1, sum + shared, placed + usize::from(was == now && i == j));
                if on >= most {
                    most = on;
                    goes.insert((i, j));
                }
            }
            best.insert((i, j), most);
        }
    }
    let mut found = vec![None; now];
    let (mut i, mut j) = (0, 0);
    while i < was && j < now {
        if goes.contains(&(i, j)) {
            if let Some(k) = found.get_mut(j) {
                *k = Some(i);
            }
            (i, j) = (i + 1, j + 1);
        } else if at(&best, i + 1, j) >= at(&best, i, j + 1) {
            i += 1;
        } else {
            j += 1;
        }
    }
    for j in 0..now {
        if found.get(j).is_none_or(Option::is_some) {
            continue;
        }
        let on = |i: usize| shared.get(&(i, j));
        let most = (0..was).filter(|i| !found.contains(&Some(*i)) && on(*i).is_some()).max_by_key(|i| (on(*i), std::cmp::Reverse(*i)));
        if let Some(k) = found.get_mut(j) {
            *k = most;
        }
    }
    found
}

/// [`goes_on_from`] of each group of curves, a group those with the same `key`: for each of `now` the
/// place in `was`.
fn goes_on_by<K: Ord>(was: &[Placed<'_>], now: &[Placed<'_>], key: impl Fn(&WirePieces) -> K) -> Vec<Option<usize>> {
    let mut groups: BTreeMap<K, [Vec<usize>; 2]> = BTreeMap::new();
    for (k, (pieces, _)) in was.iter().enumerate() {
        groups.entry(key(pieces)).or_default()[0].push(k);
    }
    for (k, (pieces, _)) in now.iter().enumerate() {
        groups.entry(key(pieces)).or_default()[1].push(k);
    }
    let mut found = vec![None; now.len()];
    for [w, n] in groups.into_values() {
        let from: Vec<Placed<'_>> = w.iter().filter_map(|k| was.get(*k).copied()).collect();
        let to: Vec<Placed<'_>> = n.iter().filter_map(|k| now.get(*k).copied()).collect();
        let on = goes_on_from(&from, &to);
        for (k, i) in n.into_iter().zip(on) {
            if let Some(at) = found.get_mut(k) {
                *at = i.and_then(|i| w.get(i).copied());
            }
        }
    }
    found
}

/// The points of each curve.
fn lines<'a>(all: &[Placed<'a>]) -> Vec<&'a [Vec3]> {
    all.iter().map(|(_, pts)| *pts).collect()
}

/// The curves of a link, each with its points.
fn placed<'a>(pieces: &'a [WirePieces], lines: impl IntoIterator<Item = &'a [Vec3]>) -> Vec<Placed<'a>> {
    pieces.iter().zip(lines).collect()
}

/// The id each of a link's new wires keeps of the wires `held`, by the piece of the source it comes
/// from and where along it (`sources`; [`Sketch::set_link_wires_from`]). `None`: a new one.
///
/// A wire joined from several pieces names one of them, the first by name. Another may be first once
/// the model's features are renumbered (a pasted body) or the wire is joined from other pieces. So a
/// wire held that none naming its piece goes on from is looked for among all the pieces each new one
/// is joined from (`pieces`, one each; empty: only the piece named is known).
fn ids_by_piece(held: &[&Wire], wires: &[Vec<Vec3>], sources: &[WireSource], pieces: &[WirePieces]) -> Vec<Option<String>> {
    let piece = |s: &WireSource| WirePieces::from([(s.piece.clone(), s.spans.clone())]);
    let was: Vec<WirePieces> = held.iter().map(|w| piece(&w.source)).collect();
    let all = sources.iter().enumerate().map(|(k, s)| {
        let mut all = pieces.get(k).cloned().unwrap_or_default();
        all.extend(piece(s));
        all
    });
    let all = told_as_before(held, &was, wires, &all.collect::<Vec<_>>());
    // the piece each names apart from the others it is joined from
    let split = |(all, s): (&WirePieces, &WireSource)| all.clone().into_iter().partition::<WirePieces, _>(|(piece, _)| *piece == s.piece);
    let (now, others): (Vec<WirePieces>, Vec<WirePieces>) = all.iter().zip(sources).map(split).unzip();
    let name = |pieces: &WirePieces| pieces.keys().next().cloned();
    let had = placed(&was, held.iter().map(|w| w.pts.as_slice()));
    let has = placed(&now, wires.iter().map(Vec::as_slice));
    let mut found = goes_on_by(&had, &has, name);
    // a curve of the picked source itself goes on only as one of it
    let own = |s: &WireSource| s.piece.is_empty();
    let others: Vec<WirePieces> = others.into_iter().zip(sources).map(|(on, s)| if own(s) { WirePieces::new() } else { on }).collect();
    let mut left = was;
    for (k, pieces) in left.iter_mut().enumerate() {
        if found.contains(&Some(k)) {
            pieces.clear();
        }
    }
    go_on_by_piece(&left, &others, &mut found, |_, was, is| goes_on_alone(was, is));
    found.into_iter().map(|at| held.get(at?).map(|w| w.id.clone())).collect()
}

/// The places in `found` still open, one of each new curve.
fn open_places(found: &[Option<usize>]) -> Vec<usize> {
    found.iter().enumerate().filter(|(_, at)| at.is_none()).map(|(j, _)| j).collect()
}

/// The parts `spans` as those of a curve of one piece, whichever it is.
fn of_one_piece(spans: &[[f64; 3]]) -> WirePieces {
    WirePieces::from([(String::new(), spans.to_vec())])
}

/// Some of a list of curves, by their place in it, each with its parts of one piece ([`on_piece`]).
type OnPiece<'a> = [(usize, &'a [[f64; 3]])];

/// Which of the curves `was`, each of one piece or of none, those of `now` still open in `found` go on
/// from: of each piece, the ones `goes` says of those left (for each new one the place in the list of
/// the old). A new one joined from several pieces can be the one after a curve of each: it is the
/// longest's, by the length they share, and of two as long the first's by name; the others are then
/// looked for among what is still open.
fn go_on_by_piece(
    was: &[WirePieces],
    now: &[WirePieces],
    found: &mut [Option<usize>],
    goes: impl Fn(&str, &OnPiece<'_>, &OnPiece<'_>) -> Vec<Option<usize>>,
) {
    let pieces: BTreeSet<&String> = was.iter().flat_map(BTreeMap::keys).collect();
    loop {
        // of each new curve the length shared with the one it goes on from, and which that is
        let mut longest: BTreeMap<usize, (u64, usize)> = BTreeMap::new();
        for piece in &pieces {
            let mut was = on_piece(was, piece);
            was.retain(|(i, _)| !found.contains(&Some(*i)));
            let mut is = on_piece(now, piece);
            let open = open_places(found);
            is.retain(|(j, _)| open.contains(j));
            for ((j, new), i) in is.iter().zip(goes(piece, &was, &is)) {
                let Some((i, old)) = i.and_then(|i| was.get(i)) else { continue };
                let (old, new) = (of_one_piece(old), of_one_piece(new));
                let long = READINGS.into_iter().filter_map(|read| same_place(&old, &new, read)).map(|on| on.length).max().unwrap_or(0);
                if longest.get(j).is_none_or(|(most, _)| long > *most) {
                    longest.insert(*j, (long, *i));
                }
            }
        }
        if longest.is_empty() {
            return;
        }
        for (j, (_, i)) in longest {
            if let Some(at) = found.get_mut(j) {
                *at = Some(i);
            }
        }
    }
}

/// For [`go_on_by_piece`]: where they were along the piece; not known where, the one of it that was is
/// the one that is.
fn goes_on_alone(was: &OnPiece<'_>, is: &OnPiece<'_>) -> Vec<Option<usize>> {
    let alone = |on: &OnPiece<'_>| on.iter().map(|(_, spans)| of_one_piece(spans)).collect::<Vec<_>>();
    if was.iter().chain(is).all(|(_, spans)| !spans.is_empty()) {
        goes_on_along(&alone(was), &alone(is))
    } else if was.len() == 1 && is.len() == 1 {
        vec![Some(0)]
    } else {
        vec![None; is.len()]
    }
}

/// For [`go_on_by_piece`]: which of the curves `left` of a piece those `open` are where they were, told
/// by the curves of the piece already `found` ([`Sketch::regain_link_wires`]). `before` and `after` are
/// all the curves of the piece the link had and has.
///
/// The piece may be longer or shorter than when the link was stored. Those found say how a place along
/// it is told since: by the reading that has them share the most. Where several do as well, a curve is
/// the one only if they all say so; where none has any of them share, nothing is known. Where one of
/// the curves doesn't say where it lies, they go by their order, while there are as many as there were
/// and each of those found is at its own place in it.
fn goes_back_to(before: &OnPiece<'_>, after: &OnPiece<'_>, found: &[Option<usize>], left: &OnPiece<'_>, open: &OnPiece<'_>) -> Vec<Option<usize>> {
    let from = |j: usize| found.get(j).copied().flatten();
    if before.iter().chain(after).any(|(_, spans)| spans.is_empty()) {
        let known: Vec<_> = after.iter().zip(before).filter_map(|((j, _), (i, _))| Some(from(*j)? == *i)).collect();
        let in_order = before.len() == after.len() && !known.is_empty() && known.into_iter().all(|own| own);
        let was = |j: usize| {
            let (_, (i, _)) = after.iter().zip(before).find(|((k, _), _)| *k == j)?;
            left.iter().position(|(k, _)| k == i)
        };
        return open.iter().map(|(j, _)| was(*j).filter(|_| in_order)).collect();
    }
    let mut pairs = Vec::new();
    for (j, new) in after {
        if let Some((_, old)) = before.iter().find(|(i, _)| from(*j) == Some(*i)) {
            pairs.push((of_one_piece(old), of_one_piece(new)));
        }
    }
    let shared = READINGS.map(|read| pairs.iter().filter_map(|(old, new)| same_place(old, new, read)).map(|on| on.part).sum::<u64>());
    let most = shared.into_iter().max().unwrap_or_default();
    if most == 0 && !pairs.is_empty() {
        return vec![None; open.len()];
    }
    let by = |read| goes_on_where(left.len(), open.len(), |i, j| same_place(&of_one_piece(left.get(i)?.1), &of_one_piece(open.get(j)?.1), read));
    let told: Vec<_> = READINGS.into_iter().zip(shared).filter(|(_, on)| *on == most).map(|(read, _)| by(read)).collect();
    let agreed = |j: usize| {
        let mut said = told.iter().map(|at| at.get(j).copied().flatten());
        let first = said.next().flatten();
        first.filter(|_| said.all(|at| at == first))
    };
    (0..open.len()).map(agreed).collect()
}

/// [`ids_by_piece`] where the source is picked anew and what the wires held come from can't be read,
/// or gives none of them ([`Sketch::set_link_wires_unread`]). `now` has all the pieces of each new
/// wire. Their places in the two lists say nothing: a curve gone and a new one leave as many.
fn ids_of_unread(held: &[&Wire], wires: &[Vec<Vec3>], now: &[WirePieces], gone: bool) -> Vec<Option<String>> {
    // what each says it is of: nothing of the pick's own, which was another pick then
    let said_of = |s: &WireSource| (!s.piece.is_empty()).then(|| (s.piece.clone(), s.spans.clone())).into_iter().collect();
    let said: Vec<WirePieces> = held.iter().map(|w| said_of(&w.source)).collect();
    let now = told_as_before(held, &said, wires, now);
    let mut found: Vec<Option<usize>> = vec![None; wires.len()];
    // of a piece they say, where they were along it
    go_on_by_piece(&said, &now, &mut found, |_, was, is| goes_on_alone(was, is));
    // the others where they were
    let left: Vec<usize> = (0..held.len()).filter(|i| !found.contains(&Some(*i))).collect();
    let open = open_places(&found);
    let was: Vec<&[Vec3]> = left.iter().filter_map(|i| held.get(*i)).map(|w| w.pts.as_slice()).collect();
    let is: Vec<&[Vec3]> = open.iter().filter_map(|j| wires.get(*j)).map(Vec::as_slice).collect();
    let mut on = lies_where(&was, &is);
    // with the source gone and none of them where one was, the link is pointed elsewhere: its one
    // curve is its one curve, and several those laid out as they were. With some still there it is
    // not, and one that comes beyond them is not the one that went
    let fresh = open.iter().filter_map(|j| now.get(*j)).all(|pieces| !said.iter().any(|s| s.keys().any(|piece| pieces.contains_key(piece))));
    let nowhere = found.iter().chain(&on).all(Option::is_none);
    if gone && fresh && nowhere && was.len() == is.len() && (was.len() == 1 || laid_alike(&was, &is)) {
        on = (0..was.len()).map(Some).collect();
    }
    for (j, i) in open.into_iter().zip(on) {
        if let Some(at) = found.get_mut(j) {
            *at = i.and_then(|i| left.get(i).copied());
        }
    }
    found.into_iter().map(|at| held.get(at?).map(|w| w.id.clone())).collect()
}

/// Whether as many curves are each as long, and as far from the one before, as those of the other
/// list, to a hundredth of the whole.
fn laid_alike(a: &[&[Vec3]], b: &[&[Vec3]]) -> bool {
    let [a, b] = [a, b].map(laid_end_to_end);
    let whole = a.last().map_or(0.0, |s| s[1]);
    a.len() == b.len() && a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() <= 0.01 * whole)
}

/// [`ids_by_piece`] where the source is picked anew ([`Sketch::set_link_wires_repicked`]): `was`
/// has all the pieces of each of `held`, `now` those of each new wire. `sure`: they are what the wires
/// are known to come from.
fn ids_of_repicked(
    held: &[&Wire],
    was: &[WirePieces],
    wires: &[Vec<Vec3>],
    sources: &[WireSource],
    now: &[WirePieces],
    sure: bool,
) -> Vec<Option<String>> {
    let now = &told_as_before(held, was, wires, now);
    // of the same pieces, where they were along them
    let had = placed(was, held.iter().map(|w| w.pts.as_slice()));
    let has = placed(now, wires.iter().map(Vec::as_slice));
    let mut found = goes_on_by(&had, &has, |pieces| pieces.keys().cloned().collect::<Vec<_>>());
    found.resize(sources.len(), None);
    // one of no known piece is not known to go on from another such
    let known = |all: &[WirePieces], at: usize| all.get(at).is_some_and(|pieces| !pieces.is_empty());
    for (k, at) in found.iter_mut().enumerate() {
        *at = at.filter(|_| known(now, k));
    }
    let mut left: BTreeSet<usize> = (0..held.len()).filter(|at| !found.contains(&Some(*at))).collect();
    // of most of the same pieces, there too, then the longest part of them (what goes on to one of
    // all the same is settled above)
    for (k, new) in found.iter_mut().zip(&has).filter(|(k, _)| k.is_none()) {
        let shared = |at: &usize| {
            let old = had.get(*at).filter(|(w, _)| !w.keys().eq(new.0.keys()))?;
            let on = goes_on_from(&[*old], &[*new]).first().copied().flatten().is_some();
            let both = old.0.keys().filter(|piece| new.0.contains_key(*piece)).count();
            let long = same_place(old.0, new.0, READINGS[0]).map_or(0, |common| common.length);
            (both > 0 && on).then_some((both, long))
        };
        *k = left.iter().copied().filter(|at| shared(at).is_some()).max_by_key(|at| (shared(at), std::cmp::Reverse(*at)));
        k.iter().for_each(|at| _ = left.remove(at));
    }
    // the ids whose pieces are gone, to the curves of pieces the link had none of: the pick's to the
    // pick's, then in order
    let had = |pieces: &WirePieces| was.iter().any(|w| w.keys().any(|piece| pieces.contains_key(piece)));
    let has = |pieces: &WirePieces| now.iter().any(|n| n.keys().any(|piece| pieces.contains_key(piece)));
    left.retain(|at| sure && !was.get(*at).is_some_and(has));
    let mut fresh: Vec<_> = found.iter_mut().zip(sources).zip(now).filter(|((k, _), pieces)| k.is_none() && !had(pieces)).map(|(k, _)| k).collect();
    for (k, _) in fresh.iter_mut().filter(|(_, s)| s.piece.is_empty()) {
        **k = left.iter().copied().find(|at| held.get(*at).is_some_and(|w| w.source.piece.is_empty()));
        k.iter().for_each(|at| _ = left.remove(at));
    }
    for ((k, _), at) in fresh.into_iter().filter(|(k, _)| k.is_none()).zip(left) {
        *k = Some(at);
    }
    found.into_iter().map(|at| held.get(at?).map(|w| w.id.clone())).collect()
}

impl Sketch {
    fn wire_budget(&self, replacing: Option<&str>, new_count: usize, new_points: usize) -> Result<()> {
        let mut count = new_count;
        let mut points = new_points;
        for w in self.wires.iter().filter(|w| replacing.is_none() || w.link.as_deref() != replacing) {
            count = count.saturating_add(1);
            points = points.saturating_add(w.pts.len()).saturating_add(w.fit.len());
        }
        check_wire_budget(count, points)
    }

    /// Whether a drawn curve (a 3D equation curve, #12662) may take these polyline and fit point
    /// counts in place of wire `index` (`None`: as a new wire).
    pub(crate) fn wire_budget_for(&self, index: Option<usize>, points: usize, fit: usize) -> Result<()> {
        let mut count = 1usize;
        let mut total = points.saturating_add(fit);
        for (i, w) in self.wires.iter().enumerate() {
            if Some(i) == index {
                continue;
            }
            count = count.saturating_add(1);
            total = total.saturating_add(w.pts.len()).saturating_add(w.fit.len());
        }
        check_wire_budget(count, total)
    }

    /// Validate saved arrays without regenerating legacy geometry or changing point values.
    pub fn validate_wires(&self) -> Result<()> {
        if self.wires.len() > crate::link::MAX_LINK_ENTITIES {
            return Err(SketchError::Invalid("too many 3D curves".into()));
        }
        let mut work = 0usize;
        let mut ids = std::collections::BTreeSet::new();
        for w in &self.wires {
            work = work.saturating_add(w.pts.len()).saturating_add(w.fit.len());
            if work > 1_000_000
                || w.id.is_empty()
                || w.id.len() > MAX_WIRE_ID_BYTES
                || !ids.insert(&w.id)
                || w.link.as_ref().is_some_and(|id| id.is_empty() || id.len() > 512)
                || w.pts.is_empty()
                || w.pts.len() > MAX_WIRE_POINTS
                || w.fit.len() > MAX_FIT_POINTS
                || w.ink_diameter.is_some_and(|w| !(1e-9..=1e9).contains(&w))
                || (w.pts.len() == 1 && w.fit.len() != 1 && !(w.fit.is_empty() && w.link.is_some()))
                || w.pts.iter().chain(&w.fit).any(|p| !in_range3(*p))
                || w.arc.as_ref().is_some_and(|a| !arc_ok(a, &w.fit))
                || w.control.as_ref().is_some_and(|c| !control_ok(c, w))
            {
                return Err(SketchError::Invalid("3D curve arrays, ids or point bounds are invalid".into()));
            }
        }
        Ok(())
    }

    /// Producer semantics for legacy wires with retained association provenance. Breaking a
    /// link removes this evidence, so detached wires conservatively retain world coordinates.
    pub fn legacy_wire_space(&self, wire: &Wire) -> WireSpace {
        let Some(link) = wire.link.as_deref().and_then(|id| self.link(id)) else { return WireSpace::World };
        WireSpace::from_legacy_link(link)
    }

    /// Whether a curve is reference geometry that planar corner tools cannot modify.
    /// Shared by command validation and the Fillet/Chamfer pick filters.
    pub fn is_spatial_corner_curve(&self, id: &str) -> bool {
        self.wire_index(id).is_some()
    }

    pub fn wire_index(&self, id: &str) -> Option<usize> {
        self.wires.iter().position(|w| w.id == id)
    }

    /// Wires owned by a link, in creation order.
    pub fn link_wires(&self, id: &str) -> Vec<usize> {
        self.wires.iter().enumerate().filter(|(_, w)| w.link.as_deref() == Some(id)).map(|(i, _)| i).collect()
    }

    /// Add a link with planar geometry and/or 3D wires.
    pub fn add_link_with_wires(&mut self, kind: LinkKind, source: LinkSource, geom: &[LinkGeom], wires: &[Vec<Vec3>]) -> Result<String> {
        let ws = clean_wires(wires)?;
        self.wire_budget(None, ws.len(), ws.iter().map(Vec::len).sum())?;
        if ws.is_empty() {
            return self.add_link(kind, source, geom);
        }
        let id = if geom.is_empty() {
            let id = self.fresh("j")?;
            self.links.push(Link::new(id.clone(), kind, source));
            id
        } else {
            self.add_link(kind, source, geom)?
        };
        self.set_link_wires(&id, &ws)?;
        Ok(id)
    }

    /// Replace a link's wires (ids are kept in order; extra wires get new ids).
    pub fn set_link_wires(&mut self, id: &str, wires: &[Vec<Vec3>]) -> Result<()> {
        self.set_link_wires_from(id, wires, &[], &[])
    }

    /// [`Self::set_link_wires`] with what each wire comes from ([`Wire::source`], one each; an empty
    /// list: each from the source itself, not known where along it). An id is kept, in order, only by
    /// a wire from the piece it named that lies along it where that one did, over more than half of
    /// the shorter of the two; the others go, and a wire that keeps none gets a new one. One made of
    /// several keeps the id of the longest. A wire joined from several pieces names one of them only:
    /// an id that no wire naming its piece keeps goes on, by the same rule, to one that has the piece
    /// among all it is joined from (`pieces`, one each; an empty list: not known), and of several such
    /// ids it takes the longest's. Where the link's wires do not say where they lie, those of a piece
    /// keep theirs in order alone, or, where there are fewer than it had, by where their points are.
    /// Refused, the link's wires are as they were.
    pub fn set_link_wires_from(&mut self, id: &str, wires: &[Vec<Vec3>], sources: &[WireSource], pieces: &[WirePieces]) -> Result<()> {
        self.replace_link_wires(id, wires, sources, |held, ws, sources| ids_by_piece(held, ws, sources, pieces))
    }

    /// [`Self::set_link_wires_from`] for a link whose source is picked anew: `was` has all the
    /// pieces of the source each wire it has is joined from, one each in their order, read with the
    /// wires the link has ([`Self::reread_link_wires`], which says `how` it told them), and `now`
    /// those of each new one, the pick's too, however [`Wire::source`] leaves it out. A curve of the same pieces, where it was along
    /// them, keeps its id though the pick has moved onto it or off it, then one of most of them; an id
    /// whose pieces are all gone goes on to a curve of none the link had, the pick's to the pick's
    /// first, then in order: not where the wires were told by where along the source they said they
    /// were, which may be another edge by now.
    pub fn set_link_wires_repicked(
        &mut self,
        id: &str,
        wires: &[Vec<Vec3>],
        sources: &[WireSource],
        was: &[WirePieces],
        now: &[WirePieces],
        how: Reread,
    ) -> Result<()> {
        if self.link_wires(id).len() != was.len() {
            return Err(SketchError::Invalid(format!("link {id}: {} 3D curves are not those of {} read", self.link_wires(id).len(), was.len())));
        }
        self.replace_link_wires(id, wires, sources, |held, ws, sources| ids_of_repicked(held, was, ws, sources, now, how == Reread::There))
    }

    /// [`Self::set_link_wires_repicked`] where what the link's wires come from isn't known: its
    /// source no longer reads (`gone`), or gives none of them any more. An id then goes on only to a
    /// curve of the piece its wire says, where it was along it, or to one that lies where it did.
    /// With the source gone and no curve where one was, the link is pointed at another place: its one
    /// curve keeps its id there, and so do several laid out as they were. The other ids go.
    pub fn set_link_wires_unread(&mut self, id: &str, wires: &[Vec<Vec3>], sources: &[WireSource], now: &[WirePieces], gone: bool) -> Result<()> {
        self.replace_link_wires(id, wires, sources, |held, ws, _| ids_of_unread(held, ws, now, gone))
    }

    /// Before link `id` is picked anew: its wires as its source gives them now, `wires` from
    /// `sources`, joined from `pieces` ([`Self::set_link_wires_from`]), each under the id of the wire
    /// that lies there, and how they were told. The wires of a frozen link are as they were when it
    /// was frozen, and what gives them may have changed since: their places in the two lists don't say which is which. Where none lies where one did
    /// (the model has moved as well), they go as a refresh would have them go, by where along the
    /// source they say they are; not where they don't say, but that one curve of the whole of a piece
    /// is the one it had. With none found the sketch is as it was.
    pub fn reread_link_wires(&mut self, id: &str, wires: &[Vec<Vec3>], sources: &[WireSource], pieces: &[WirePieces]) -> Result<Reread> {
        let ws = clean_wires(wires)?;
        let held: Vec<&Wire> = self.wires.iter().filter(|w| w.link.as_deref() == Some(id)).collect();
        if held.len() == ws.len() && held.iter().zip(&ws).all(|(w, pts)| w.pts == *pts) {
            self.set_link_wire_sources(id, sources)?;
            return Ok(Reread::There);
        }
        let was: Vec<&[Vec3]> = held.iter().map(|w| w.pts.as_slice()).collect();
        let now: Vec<&[Vec3]> = ws.iter().map(Vec::as_slice).collect();
        let mut kept: Vec<Option<String>> = lies_where(&was, &now).into_iter().map(|at| held.get(at?).map(|w| w.id.clone())).collect();
        let mut how = Reread::There;
        if kept.iter().all(Option::is_none) {
            how = Reread::Along;
            let whole = |s: &WireSource| matches!(s.spans.as_slice(), [[from, to, whole]] if (to - from).abs() >= 0.99 * whole);
            if held.iter().map(|w| &w.source).chain(sources).all(|s| !s.spans.is_empty()) {
                kept = ids_by_piece(&held, &ws, sources, pieces);
            } else if let ([one], [source]) = (held.as_slice(), sources)
                && one.source.piece == source.piece
                && whole(source)
            {
                kept = vec![Some(one.id.clone())];
            }
        }
        if kept.iter().all(Option::is_none) {
            return Ok(Reread::Nowhere);
        }
        self.replace_link_wires(id, wires, sources, |_, _, _| kept)?;
        Ok(how)
    }

    /// After link `id` got its new wires: the ids that went on the way to them, though the new wires
    /// have the curve again. `held` are the link's wires as they were stored, `was` the piece each says
    /// it is of and where along it, and `now` all the pieces of each wire the link has, the pick's own by
    /// the same name in both. What the link gave just before the change, `read` by their ids, can lack a
    /// curve that the new values give again (a cut above it that a smaller distance passes below): it
    /// only shows where the others are, and takes no id from what was stored. So an id the link has no
    /// more goes back to a wire that is where the id's was, unless that wire was there before the change
    /// too, where it was told to be another.
    pub fn regain_link_wires(&mut self, id: &str, held: &[Wire], was: &[WirePieces], now: &[WirePieces], read: &[String]) {
        let at = self.link_wires(id);
        if at.len() != now.len() || held.len() != was.len() {
            return;
        }
        let wires: Vec<&Wire> = at.iter().filter_map(|k| self.wires.get(*k)).collect();
        let lines: Vec<Vec<Vec3>> = wires.iter().map(|w| w.pts.clone()).collect();
        let known: Vec<Option<usize>> = wires.iter().map(|w| held.iter().position(|h| h.id == w.id)).collect();
        if (0..held.len()).all(|i| known.contains(&Some(i))) {
            return;
        }
        let now = told_as_before(&held.iter().collect::<Vec<_>>(), was, &lines, now);
        let new = |(w, pieces): (&&Wire, &WirePieces)| if read.contains(&w.id) { WirePieces::new() } else { pieces.clone() };
        let open: Vec<WirePieces> = wires.iter().zip(&now).map(new).collect();
        let mut found = known.clone();
        go_on_by_piece(was, &open, &mut found, |piece, left, open| goes_back_to(&on_piece(was, piece), &on_piece(&now, piece), &known, left, open));
        for ((k, i), known) in at.into_iter().zip(found).zip(known) {
            if let (Some(w), Some(old), None) = (self.wires.get_mut(k), i.and_then(|i| held.get(i)), known) {
                w.id.clone_from(&old.id);
            }
        }
    }

    /// Replace a link's wires, `keep` saying the id each new one has of those it held.
    fn replace_link_wires(
        &mut self,
        id: &str,
        wires: &[Vec<Vec3>],
        sources: &[WireSource],
        keep: impl FnOnce(&[&Wire], &[Vec<Vec3>], &[WireSource]) -> Vec<Option<String>>,
    ) -> Result<()> {
        if self.link(id).is_none() {
            return Err(SketchError::Unknown(id.into()));
        }
        let ws = clean_wires(wires)?;
        if !sources.is_empty() && sources.len() != ws.len() {
            return Err(SketchError::Invalid(format!("link {id}: {} 3D curves come from {} pieces", ws.len(), sources.len())));
        }
        self.wire_budget(Some(id), ws.len(), ws.iter().map(Vec::len).sum())?;
        let sources: Vec<WireSource> = (0..ws.len()).map(|k| sources.get(k).cloned().unwrap_or_default()).collect();
        let held: Vec<&Wire> = self.wires.iter().filter(|w| w.link.as_deref() == Some(id)).collect();
        let kept = keep(&held, &ws, &sources);
        // The new ids are taken while the sketch still holds the old wires, so none is one that a
        // wire further on keeps, and the link has the wires it had when there is none left to take.
        let mut fresh = Vec::with_capacity(ws.len());
        for ((pts, source), kept) in ws.into_iter().zip(sources).zip(kept) {
            let wid = kept.map_or_else(|| self.fresh(if pts.len() == 1 { "q" } else { "w" }), Ok)?;
            fresh.push(Wire {
                id: wid,
                pts,
                space: WireSpace::Component,
                link: Some(id.to_string()),
                fit: Vec::new(),
                ink_diameter: None,
                ink_color: None,
                arc: None,
                control: None,
                exact: Vec::new(),
                source,
                blend: None,
            });
        }
        self.wires.retain(|w| w.link.as_deref() != Some(id));
        self.wires.extend(fresh);
        Ok(())
    }

    /// [`Self::set_link_wires_from`] and [`Self::set_link_wire_curves`] for a link read again, or
    /// neither: refused, the link as it was, where the fresh wires do not fit the sketch, and where
    /// none comes from the source itself though the link has a curve of it, or none from any piece
    /// it has a curve of, among all that `pieces` says the curves are joined from too. The link's
    /// reference is lost then: what is left is not what its ids name.
    pub fn refresh_link_wires(
        &mut self,
        id: &str,
        wires: &[Vec<Vec3>],
        sources: &[WireSource],
        exact: &[Vec<WireCurve>],
        pieces: &[WirePieces],
    ) -> Result<()> {
        let held: std::collections::BTreeSet<&str> =
            self.wires.iter().filter(|w| w.link.as_deref() == Some(id)).map(|w| w.source.piece.as_str()).collect();
        let from = |piece: &str| {
            let named = if sources.is_empty() { piece.is_empty() } else { sources.iter().any(|s| s.piece == piece) };
            named || pieces.iter().any(|on| on.contains_key(piece))
        };
        if !held.is_empty() && !wires.is_empty() && ((held.contains("") && !from("")) || !held.iter().any(|&piece| from(piece))) {
            return Err(SketchError::Invalid("no curve comes from the source its curves came from; last geometry retained".into()));
        }
        if exact.len() != wires.len() {
            return Err(SketchError::Invalid(format!("link {id} has {} 3D curves, not {}", wires.len(), exact.len())));
        }
        self.set_link_wires_from(id, wires, sources, pieces)?;
        self.set_link_wire_curves(id, exact)
    }

    /// Say what each of a new link's wires comes from ([`Wire::source`]), in their order (an empty
    /// list: each from the source itself, whatever they said before).
    pub fn set_link_wire_sources(&mut self, id: &str, sources: &[WireSource]) -> Result<()> {
        let wires = self.link_wires(id);
        if !sources.is_empty() && wires.len() != sources.len() {
            return Err(SketchError::Invalid(format!("link {id}: {} 3D curves come from {} pieces", wires.len(), sources.len())));
        }
        for (k, i) in wires.into_iter().enumerate() {
            if let Some(w) = self.wires.get_mut(i) {
                w.source = sources.get(k).cloned().unwrap_or_default();
            }
        }
        Ok(())
    }

    /// Give a link's wires their exact curves ([`Wire::exact`]), one list per wire in the order
    /// [`Self::set_link_wires`] took them (an empty list: known only as points).
    pub fn set_link_wire_curves(&mut self, id: &str, exact: &[Vec<WireCurve>]) -> Result<()> {
        let wires = self.link_wires(id);
        if wires.len() != exact.len() {
            return Err(SketchError::Invalid(format!("link {id} has {} 3D curves, not {}", wires.len(), exact.len())));
        }
        for (i, curves) in wires.into_iter().zip(exact) {
            if let Some(w) = self.wires.get_mut(i) {
                w.exact = curves.clone();
            }
        }
        Ok(())
    }

    /// Add a curve drawn in a 3D sketch through `fit` (see [`Wire::fit`]).
    pub fn add_drawn_wire(&mut self, fit: &[Vec3]) -> Result<String> {
        self.add_drawn_wire_in(fit, WireSpace::World)
    }

    // Point references use dots and @, and frame picks use colons.
    fn drawn_id(&mut self, name: Option<&str>, prefix: &str) -> Result<String> {
        if let Some(id) = name {
            if id.len() > MAX_WIRE_ID_BYTES {
                return Err(SketchError::Invalid(format!("a 3D sketch id must fit in {MAX_WIRE_ID_BYTES} UTF-8 bytes")));
            }
            if id.chars().any(|c| matches!(c, '.' | ':' | '@') || c.is_whitespace() || c.is_control()) {
                return Err(SketchError::Invalid("a 3D sketch id cannot contain dots, colons, @, whitespace or control characters".into()));
            }
        }
        self.new_id(name, prefix, None)
    }

    /// Add a drawn curve without changing the coordinate meaning supplied by its author.
    pub fn add_drawn_wire_in(&mut self, fit: &[Vec3], space: WireSpace) -> Result<String> {
        self.add_drawn_wire_in_with_id(fit, space, None)
    }

    /// Draw a 3D wire with a caller-provided name or an automatic id.
    pub fn add_drawn_wire_in_with_id(&mut self, fit: &[Vec3], space: WireSpace, name: Option<&str>) -> Result<String> {
        let pts = drawn_polyline(fit)?;
        self.wire_budget(None, 1, pts.len() + fit.len())?;
        let id = self.drawn_id(name, if fit.len() == 1 { "q" } else { "w" })?;
        self.wires.push(Wire {
            id: id.clone(),
            pts,
            space,
            link: None,
            fit: fit.to_vec(),
            ink_diameter: None,
            ink_color: None,
            arc: None,
            control: None,
            exact: Vec::new(),
            source: WireSource::default(),
            blend: None,
        });
        Ok(id)
    }

    /// Add an exact circular arc drawn in a 3D sketch: `fit` is its three defining points
    /// (start, through, end) in `space`; the wire keeps the analytic arc and its samples.
    pub fn add_drawn_arc_in(&mut self, fit: &[Vec3], space: WireSpace) -> Result<String> {
        self.add_drawn_arc_in_with_id(fit, space, None)
    }

    /// Draw a 3D arc with a caller-provided name or an automatic id.
    pub fn add_drawn_arc_in_with_id(&mut self, fit: &[Vec3], space: WireSpace, name: Option<&str>) -> Result<String> {
        let [start, through, end] = fit else {
            return Err(SketchError::Invalid("a 3D arc needs exactly three points".into()));
        };
        for p in fit {
            if !in_range3(*p) {
                return Err(SketchError::Invalid("3D point out of range".into()));
            }
        }
        let arc = arc_from_3_points(*start, *through, *end)
            .ok_or_else(|| SketchError::Invalid("the three points of a 3D arc must differ and not be collinear".into()))?;
        let pts = arc_polyline(&arc, ARC_TOL);
        self.wire_budget(None, 1, pts.len() + fit.len())?;
        let id = self.drawn_id(name, "w")?;
        self.wires.push(Wire {
            id: id.clone(),
            pts,
            space,
            link: None,
            fit: fit.to_vec(),
            ink_diameter: None,
            ink_color: None,
            arc: Some(arc),
            control: None,
            exact: Vec::new(),
            source: WireSource::default(),
            blend: None,
        });
        Ok(id)
    }

    /// Add a control point spline drawn in a 3D sketch: `ctrl` is its control points in `space`
    /// (three or more); the wire keeps them, its degree and its samples ([`WireControl`]).
    pub fn add_drawn_control_in(&mut self, ctrl: &[Vec3], degree: u8, space: WireSpace) -> Result<String> {
        let pts = drawn_control(ctrl, degree)?;
        self.wire_budget(None, 1, pts.len() + ctrl.len())?;
        let id = self.fresh("w")?;
        self.wires.push(Wire {
            id: id.clone(),
            pts,
            space,
            link: None,
            fit: ctrl.to_vec(),
            ink_diameter: None,
            ink_color: None,
            arc: None,
            control: Some(WireControl { degree }),
            exact: Vec::new(),
            source: WireSource::default(),
            blend: None,
        });
        Ok(id)
    }

    /// Move a fit point of a drawn 3D curve, and every other drawn point at the same place
    /// (curves drawn end to end stay joined). Returns how many points moved.
    pub fn move_drawn_point(&mut self, wire: &str, index: usize, to: Vec3) -> Result<usize> {
        self.move_drawn_points(&[(wire.to_string(), index, to)])
    }

    /// [`Sketch::move_drawn_point`] for several points at once: every place is read before any
    /// point moves, and a place picked more than once moves once, to its first target.
    pub fn move_drawn_points(&mut self, moves: &[(String, usize, Vec3)]) -> Result<usize> {
        let mut targets: Vec<(WireSpace, Vec3, Vec3)> = Vec::new();
        for (wire, index, to) in moves {
            if !in_range3(*to) {
                return Err(SketchError::Invalid("3D point out of range".into()));
            }
            let w = self.wire_index(wire).ok_or_else(|| SketchError::Unknown(wire.clone()))?;
            let space = self
                .wires
                .get(w)
                .filter(|w| w.link.is_none())
                .map(|w| w.space)
                .ok_or_else(|| SketchError::Invalid("linked 3D geometry cannot be moved".into()))?;
            let from =
                self.wires.get(w).and_then(|w| w.fit.get(*index)).copied().ok_or_else(|| SketchError::Unknown(format!("{wire} point {index}")))?;
            if !targets.iter().any(|(sp, f, _)| *sp == space && f.dist(from) < 1e-9) {
                targets.push((space, from, *to));
            }
        }
        let mut n = 0;
        let mut changes = Vec::new();
        // Blends that follow their curves whose points as moved make no curve on their own:
        // they are made again from their curves below, and judged then.
        let mut deferred: Vec<(usize, SketchError)> = Vec::new();
        for (index, w) in self.wires.iter().enumerate().filter(|(_, w)| !w.fit.is_empty() && w.link.is_none()) {
            let mut fit = w.fit.clone();
            let mut changed = false;
            for p in fit.iter_mut() {
                if let Some((_, _, to)) = targets.iter().find(|(sp, f, _)| *sp == w.space && p.dist(*f) < 1e-9) {
                    *p = *to;
                    changed = true;
                    n += 1;
                }
            }
            if changed {
                // An exact arc keeps its analytic form: re-derive it from its three defining
                // points; a spline keeps its polyline, through its fit points or over its
                // control points. All before any change lands.
                let (arc, pts) = match w.arc {
                    Some(_) => {
                        let [start, through, end] = fit.as_slice() else {
                            return Err(SketchError::Invalid("a 3D arc needs exactly three points".into()));
                        };
                        let arc = arc_from_3_points(*start, *through, *end)
                            .ok_or_else(|| SketchError::Invalid("a 3D arc's points must differ and not be collinear".into()))?;
                        (Some(arc), arc_polyline(&arc, ARC_TOL))
                    }
                    None => match w.samples_of(&fit) {
                        Ok(pts) => (None, pts),
                        Err(e) if self.is_following_blend(&w.id) => {
                            deferred.push((index, e));
                            (None, w.pts.clone())
                        }
                        Err(e) => return Err(e),
                    },
                };
                changes.push((index, fit, arc, pts));
            }
        }
        let saved = self.wires_before(changes.iter().map(|c| c.0), !deferred.is_empty());
        for (index, fit, arc, pts) in changes {
            if let Some(w) = self.wires.get_mut(index) {
                w.fit = fit;
                w.arc = arc;
                w.pts = pts;
            }
        }
        // A blend on a curve that moved follows it, solved or not.
        self.follow_blends();
        if let Some(e) = self.first_unmade(deferred) {
            self.restore_wires(saved);
            return Err(e);
        }
        Ok(n)
    }

    /// The wires at `indices` as they are, to put back with [`Sketch::restore_wires`]; none
    /// unless `keep`.
    pub(crate) fn wires_before(&self, indices: impl Iterator<Item = usize>, keep: bool) -> Vec<(usize, Wire)> {
        if !keep {
            return Vec::new();
        }
        indices.filter_map(|i| self.wires.get(i).cloned().map(|w| (i, w))).collect()
    }

    /// Put back the wires [`Sketch::wires_before`] kept, and the blends that follow them.
    pub(crate) fn restore_wires(&mut self, saved: Vec<(usize, Wire)>) {
        for (i, w) in saved {
            if let Some(slot) = self.wires.get_mut(i) {
                *slot = w;
            }
        }
        self.follow_blends();
    }

    /// Of the `deferred` blends (a wire's index, with why its points did not make a curve), the
    /// first whose points still make none now that the blends have followed their curves.
    pub(crate) fn first_unmade<E>(&self, deferred: Vec<(usize, E)>) -> Option<E> {
        deferred.into_iter().find(|(i, _)| self.wires.get(*i).is_none_or(|w| w.samples_of(&w.fit).is_err())).map(|(_, e)| e)
    }

    /// Remove wires by id.
    pub fn remove_wires(&mut self, ids: &[String]) {
        self.wires.retain(|w| !ids.contains(&w.id));
        self.release_blends_on(ids);
        self.prune_wire_constraints();
        self.prune_equations(&ids.iter().cloned().collect());
        self.prune_links();
    }

    /// [`Self::break_drawn_wire`] at the points of the curve over `at`, places on `plane`: each
    /// the nearest point of the curve seen along the plane's normal, on the exact arc for an arc.
    /// A place over the line past the curve's start or end is refused, as on the sketch plane.
    pub fn break_drawn_wire_over(&mut self, id: &str, plane: &Plane, at: &[Vec2]) -> Result<Vec<String>> {
        let w = self.wire_index(id).and_then(|i| self.wires.get(i)).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        let mut places = Vec::with_capacity(at.len());
        for q in at {
            // An arc's place past an end is judged on its circle, by break_drawn_wire, not on
            // the chords of its samples: a pick just inside the start can lie behind the first.
            let near =
                over_plane_point(&w.pts, plane, *q, w.arc.is_none()).ok_or_else(|| SketchError::Invalid("nothing to break at there".into()))?;
            places.push(match &w.arc {
                Some(arc) => over_plane_arc_point(arc, plane, *q, near, &w.pts),
                None => near,
            });
        }
        self.break_drawn_wire(id, &places)
    }

    /// Split the drawn 3D line or arc `id` at the points `at` (in its space, each taken to the
    /// nearest place on the curve), keeping every piece (#23110). The curve keeps its id as the
    /// first piece, and each later piece gets a new id; the ids come back in order along the
    /// curve. The pieces lie exactly on the old curve: a line's are lines, an arc's are arcs of
    /// its circle. A 3D constraint on the curve's start stays on the first piece, one on its end
    /// moves to the last piece, and one on the whole curve (its direction, its circle) stays on
    /// the first piece. Refused for a linked curve, a 3D spline or point, a place off the curve
    /// or on an end, and a constraint whose meaning the split would change: an arc's middle
    /// point held, or a line made equal in length to another.
    pub fn break_drawn_wire(&mut self, id: &str, at: &[Vec3]) -> Result<Vec<String>> {
        let wi = self.wire_index(id).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        let w = self.wires.get(wi).cloned().ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        if w.link.is_some() {
            return Err(SketchError::Invalid(format!("`{id}` follows the geometry it was made from: break its link first")));
        }
        enum Shape {
            Line(Vec3, Vec3),
            Arc(WireArc, f64),
        }
        let shape = match (w.arc, w.control, w.fit.as_slice()) {
            (Some(arc), _, _) => Shape::Arc(arc, arc_sweep(&arc)),
            (None, None, [a, b]) => Shape::Line(*a, *b),
            _ => return Err(SketchError::Invalid(format!("Break splits 3D lines and arcs; `{id}` is a 3D spline or point"))),
        };
        // Each place as its fraction along the curve; `None` for a place off it.
        let fraction = |p: Vec3| -> Option<f64> {
            let f = match &shape {
                Shape::Line(a, b) => {
                    let d = *b - *a;
                    (p - *a).dot(d) / d.len2()
                }
                Shape::Arc(arc, sweep) => {
                    let (u, v) = (arc.start - arc.center, p - arc.center);
                    let mut angle = u.cross(v).dot(arc.normal).det_atan2(u.dot(v));
                    if angle < 0.0 {
                        angle += std::f64::consts::TAU;
                    }
                    // Past the end: the nearer end, so a place just before the start is at 0.
                    if angle > *sweep && std::f64::consts::TAU - angle < angle - sweep {
                        angle -= std::f64::consts::TAU;
                    }
                    angle / sweep
                }
            };
            f.is_finite().then_some(f)
        };
        let point = |f: f64| -> Vec3 {
            match &shape {
                Shape::Line(a, b) => *a + (*b - *a) * f,
                Shape::Arc(arc, sweep) => {
                    let u = arc.start - arc.center;
                    let e = arc.normal.cross(u);
                    let t = sweep * f;
                    arc.center + u * t.det_cos() + e * t.det_sin()
                }
            }
        };
        let (start, end) = (point(0.0), point(1.0));
        let mut cuts: Vec<f64> = Vec::new();
        for p in at {
            if !in_range3(*p) {
                return Err(SketchError::Invalid("3D point out of range".into()));
            }
            let f = fraction(*p).ok_or_else(|| SketchError::Invalid("nothing to break at there".into()))?;
            let q = point(f.clamp(0.0, 1.0));
            if (f < 0.0 && q.dist(point(f)) >= BREAK_GAP) || (f > 1.0 && q.dist(point(f)) >= BREAK_GAP) {
                return Err(SketchError::Invalid("nothing to break at there".into()));
            }
            let f = f.clamp(0.0, 1.0);
            let q = point(f);
            if q.dist(start) >= BREAK_GAP && q.dist(end) >= BREAK_GAP && cuts.iter().all(|c| point(*c).dist(q) >= BREAK_GAP) {
                cuts.push(f);
            }
        }
        if at.is_empty() {
            return Err(SketchError::Invalid("nothing to break at there".into()));
        }
        if cuts.is_empty() {
            return Err(SketchError::Invalid("the curve is already broken there".into()));
        }
        cuts.sort_by(f64::total_cmp);
        let mut bounds = vec![0.0];
        bounds.extend(&cuts);
        bounds.push(1.0);
        // The pieces' fit points, arcs and samples, all before anything changes.
        let mut pieces: Vec<(Vec<Vec3>, Option<WireArc>, Vec<Vec3>)> = Vec::new();
        for (k, span) in bounds.windows(2).enumerate() {
            let (f0, f1) = (span[0], span[1]);
            // The old curve's own ends, not ones evaluated beside them.
            let a = if k == 0 { start } else { point(f0) };
            let b = if k + 2 == bounds.len() { end } else { point(f1) };
            pieces.push(match &shape {
                Shape::Line(..) => {
                    let fit = vec![a, b];
                    let pts = drawn_polyline(&fit)?;
                    (fit, None, pts)
                }
                // On the old circle itself: a piece a hair long would not refit from three
                // points that round to one line.
                Shape::Arc(old, _) => {
                    let through = point(0.5 * (f0 + f1));
                    let arc = WireArc { start: a, end: b, ..*old };
                    (vec![a, through, b], Some(arc), arc_polyline(&arc, ARC_TOL))
                }
            });
        }
        let last_index = w.fit.len() - 1;
        let is_arc = matches!(shape, Shape::Arc(..));
        for c in &self.wire_constraints {
            if let WireConstraintKind::Midpoint { line, .. } = &c.kind
                && line == id
            {
                return Err(SketchError::Invalid(format!(
                    "3D constraint {} holds a point at the midpoint of `{id}`: delete it to break the line",
                    c.id
                )));
            }
        }
        // The constraints as they will be: those on the curve's end move to the last piece.
        let mut ids = vec![id.to_string()];
        for _ in 1..pieces.len() {
            ids.push(self.fresh("w")?);
        }
        let last = ids.last().cloned().unwrap_or_else(|| id.to_string());
        let mut constraints = self.wire_constraints.clone();
        for c in &mut constraints {
            if !c.kind.wires().contains(&id) {
                continue;
            }
            if let WireConstraintKind::Equal { a, b, arcs: false } = &c.kind
                && (a == id || b == id)
            {
                return Err(SketchError::Invalid(format!(
                    "3D constraint {} makes `{id}` as long as another line: delete it to break the line",
                    c.id
                )));
            }
            if !c.driven && matches!(&c.kind, WireConstraintKind::ArcLength { arc, .. } if arc == id) {
                return Err(SketchError::Invalid(format!("3D dimension {} sets the length of `{id}`: delete it to break the arc", c.id)));
            }
            let remap = |p: &mut WirePoint| -> Result<()> {
                if p.wire != id {
                    return Ok(());
                }
                if p.index == last_index {
                    p.wire.clone_from(&last);
                } else if p.index != 0 {
                    return Err(SketchError::Invalid(format!("a 3D constraint holds the middle point of `{id}`: delete it to break the arc")));
                }
                Ok(())
            };
            match &mut c.kind {
                WireConstraintKind::Coincident { a, b }
                | WireConstraintKind::Symmetric { a, b, .. }
                | WireConstraintKind::Distance { a, b, .. }
                | WireConstraintKind::AxisDistance { a, b, .. } => {
                    remap(a)?;
                    remap(b)?;
                }
                WireConstraintKind::Midpoint { p, .. }
                | WireConstraintKind::PointOnLine { p, .. }
                | WireConstraintKind::Fix { p, .. }
                | WireConstraintKind::OnPlane { p, .. }
                | WireConstraintKind::PlaneDistance { p, .. }
                | WireConstraintKind::PointOnCurve { p, .. } => remap(p)?,
                WireConstraintKind::Tangent { line, arc, line_end, arc_end } => {
                    if line == id && *line_end == last_index {
                        line.clone_from(&last);
                    }
                    if arc == id && is_arc && *arc_end == last_index {
                        arc.clone_from(&last);
                    }
                }
                WireConstraintKind::TangentCurve { curve, end, .. } | WireConstraintKind::TangentToPlane { curve, end, .. }
                    if curve == id && *end == Some(last_index) =>
                {
                    curve.clone_from(&last);
                }
                // On the whole curve: true of every piece, held on the first.
                _ => {}
            }
        }
        let mut new_wires = Vec::with_capacity(pieces.len());
        for (pid, (fit, arc, pts)) in ids.iter().zip(pieces) {
            let mut piece = w.clone();
            piece.id.clone_from(pid);
            piece.fit = fit;
            piece.arc = arc;
            piece.pts = pts;
            // A piece is not the blend it was cut from.
            piece.blend = None;
            new_wires.push(piece);
        }
        // The budget of the result: the old curve gone, every piece (the first too) in.
        let size = |w: &Wire| w.pts.len().saturating_add(w.fit.len());
        let kept = self.wires.iter().enumerate().filter(|(i, _)| *i != wi);
        let count = kept.clone().count().saturating_add(new_wires.len());
        let points = kept.map(|(_, w)| size(w)).chain(new_wires.iter().map(size)).fold(0usize, usize::saturating_add);
        if count > crate::link::MAX_LINK_ENTITIES || points > 1_000_000 {
            return Err(SketchError::Invalid("3D curves exceed the stored geometry budget".into()));
        }
        self.wires.splice(wi..=wi, new_wires);
        self.wire_constraints = constraints;
        // A blend on the curve's end follows the last piece, which has that end now.
        self.move_blend_ends(id, crate::wire_blend::WireEnd::End, &last);
        self.validate_wire_constraints()?;
        Ok(ids)
    }
}

/// Places closer than this to a curve's end or to each other are one place (mm), as for Break on
/// the sketch plane.
pub(crate) const BREAK_GAP: f64 = 1e-6;

/// The point of the polyline `pts` that lies over `q` on `plane`: the nearest to `q` once both
/// are seen along the plane's normal. An affine projection keeps a segment's parameter, so the
/// point is found on the segment in 3D at the parameter found on its shadow. With `refuse_past`,
/// a place over the line past the first or last segment's outer end is `None`.
pub(crate) fn over_plane_point(pts: &[Vec3], plane: &Plane, q: Vec2, refuse_past: bool) -> Option<Vec3> {
    if let [only] = pts {
        return Some(*only);
    }
    let last = pts.len().saturating_sub(2);
    let mut best: Option<(f64, Vec3, bool)> = None;
    for (i, seg) in pts.windows(2).enumerate() {
        let (a, b) = (*seg.first()?, *seg.get(1)?);
        let (a2, b2) = (plane.to_local(a), plane.to_local(b));
        let d = b2 - a2;
        let raw = if d.len2() > 1e-24 { (q - a2).dot(d) / d.len2() } else { 0.0 };
        // Over the line past the curve's start or end, as Break on the sketch plane refuses.
        let past = refuse_past && ((i == 0 && raw < -1e-9) || (i == last && raw > 1.0 + 1e-9));
        let t = raw.clamp(0.0, 1.0);
        let gap = (a2 + d * t).dist(q);
        if best.is_none_or(|(g, _, _)| gap < g) {
            best = Some((gap, a + (b - a) * t, past));
        }
    }
    best.and_then(|(_, p, past)| (!past).then_some(p))
}

/// The point of the exact arc that lies over `q` on `plane`, found near `near`, the point over
/// it on the arc's samples `pts`: the cut is made on the circle, not on a chord of it. The search
/// may leave the arc's ends by up to a sample spacing, so a place over the circle past an end
/// comes back past it, for [`Sketch::break_drawn_wire`] to refuse or take to the end.
pub(crate) fn over_plane_arc_point(arc: &WireArc, plane: &Plane, q: Vec2, near: Vec3, pts: &[Vec3]) -> Vec3 {
    use std::f64::consts::TAU;
    let u = arc.start - arc.center;
    let e = arc.normal.cross(u);
    let angle = |p: Vec3| {
        let v = p - arc.center;
        let a = u.cross(v).dot(arc.normal).det_atan2(u.dot(v));
        if a < 0.0 { a + TAU } else { a }
    };
    let at = |t: f64| arc.center + u * t.det_cos() + e * t.det_sin();
    let sweep = angle(arc.end);
    let guess = angle(near).min(sweep);
    // The true point is within a sample spacing of the one on the samples.
    let step = pts.windows(2).filter_map(|s| Some(s.first()?.dist(*s.get(1)?))).fold(0.0, f64::max);
    let reach = if arc.radius > 1e-12 { (2.0 * step / arc.radius).min(std::f64::consts::PI) } else { 0.0 };
    // Within half a turn of the arc's middle, so an angle past an end stays on that side.
    let (mut lo, mut hi) = ((guess - reach).max(sweep / 2.0 - std::f64::consts::PI), (guess + reach).min(sweep / 2.0 + std::f64::consts::PI));
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return near;
    }
    let gap = |t: f64| plane.to_local(at(t)).dist(q);
    let g = (5f64.sqrt() - 1.0) / 2.0;
    for _ in 0..80 {
        let (m1, m2) = (hi - (hi - lo) * g, lo + (hi - lo) * g);
        if gap(m1) < gap(m2) {
            hi = m2;
        } else {
            lo = m1;
        }
    }
    let t = (lo + hi) / 2.0;
    if gap(t) <= gap(guess) { at(t) } else { near }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use cad_values::Vec2;

    use super::*;

    #[test]
    fn drawn_ids_fit_the_saved_wire_byte_limit() {
        let mut sk = Sketch::new();
        let space = WireSpace::Component;
        let name = "ü".repeat(256);
        let too_long = format!("{name}x");
        sk.add_drawn_wire_in_with_id(&[Vec3::ZERO, Vec3::X], space, Some(&name)).unwrap();
        sk.validate_wires().unwrap();
        let before = sk.clone();
        assert!(sk.add_drawn_wire_in_with_id(&[Vec3::X, Vec3::Y], space, Some(&too_long)).is_err());
        assert!(sk.add_drawn_arc_in_with_id(&[Vec3::X, Vec3::Y, -Vec3::X], space, Some(&too_long)).is_err());
        assert_eq!(sk, before);
    }

    #[test]
    fn named_wires_survive_reopening_and_reserve_their_ids() {
        let mut sk = Sketch::new();
        let line = [Vec3::ZERO, Vec3::X];
        let arc = [Vec3::X, Vec3::Y, -Vec3::X];
        let space = WireSpace::Component;
        sk.add_drawn_wire_in_with_id(&line, space, Some("post")).unwrap();
        sk.add_drawn_arc_in_with_id(&arc, space, Some("w1")).unwrap();
        let mut reopened: Sketch = serde_json::from_slice(&serde_json::to_vec(&sk).unwrap()).unwrap();
        assert_eq!(reopened.wires[reopened.wire_index("post").unwrap()].fit, line);
        assert!(reopened.wires[reopened.wire_index("w1").unwrap()].arc.is_some());
        assert!(reopened.add_drawn_wire_in_with_id(&line, space, Some("origin")).is_err());
        assert!(reopened.add_drawn_arc_in_with_id(&arc, space, Some("post")).is_err());
        assert_eq!(reopened.add_drawn_wire_in(&line, space).unwrap(), "w2");
    }

    #[test]
    fn wire_space_defaults_and_preserves_detached_provenance() {
        let mut sk = Sketch::new();
        let id = sk.add_drawn_wire(&[Vec3::new(1.0, 2.0, 3.0)]).unwrap();
        assert_eq!(sk.wires[0].space, WireSpace::World);
        let mut raw = serde_json::to_value(&sk.wires[0]).unwrap();
        raw.as_object_mut().unwrap().remove("space");
        assert_eq!(serde_json::from_value::<Wire>(raw).unwrap().space, WireSpace::World);
        let link = sk
            .add_link_with_wires(
                LinkKind::Include,
                LinkSource::Edge { body: "Missing".into(), at: Vec3::ZERO },
                &[],
                &[vec![Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, 4.0)]],
            )
            .unwrap();
        sk.set_link_lost(&link, true);
        let wire = sk.wires.iter().find(|w| w.link.as_deref() == Some(&link)).unwrap();
        assert_eq!(sk.legacy_wire_space(wire), WireSpace::Component);
        let wid = wire.id.clone();
        sk.break_link(&link).unwrap();
        let wire = sk.wires.iter().find(|w| w.id == wid).unwrap();
        assert_eq!(wire.space, WireSpace::Component);
        assert_eq!(sk.legacy_wire_space(wire), WireSpace::World);
        assert_eq!(sk.wires.iter().find(|w| w.id == id).unwrap().space, WireSpace::World);
    }

    /// The curves of an offset's link by the piece of its source each comes from (#34046): two of
    /// the picked source's own, w1 and w2, one of the edge N, w3, and one of the edge M, w4.
    /// - N gone, M keeps w4, though it comes third now, and w3 is not given to another.
    /// - One of the source's own gone, w2 goes, and the curve of a new piece L gets a new id.
    /// - Nothing left of the source's own, or nothing of any piece the link had: refused, and the
    ///   sketch is as it was.
    ///
    /// A link saved before has no pieces: every curve is the source's own, kept by its place.
    #[test]
    fn a_links_wires_keep_their_ids_with_the_piece_they_come_from() {
        let mut sk = Sketch::new();
        let source = LinkSource::Edge { body: "B".into(), at: Vec3::ZERO };
        let wire = |x: f64| vec![Vec3::new(x, 0.0, 0.0), Vec3::new(x, 0.0, 1.0)];
        let link = sk.add_link_with_wires(LinkKind::Include, source, &[], &[wire(0.0), wire(1.0), wire(2.0), wire(3.0)]).unwrap();
        let held = |sk: &Sketch| sk.wires.iter().map(|w| (w.id.clone(), w.pts[0].x, w.source.piece.clone())).collect::<Vec<_>>();
        let row = |id: &str, x: f64, piece: &str| (id.to_string(), x, piece.to_string());
        let refresh = |sk: &mut Sketch, xs: &[f64], pieces: &[&str]| {
            let wires: Vec<_> = xs.iter().map(|x| wire(*x)).collect();
            sk.refresh_link_wires(&link, &wires, &names(pieces), &vec![Vec::new(); xs.len()], &[])
        };
        let mut saved_before = sk.clone();
        refresh(&mut saved_before, &[5.0, 6.0, 7.0], &["", "", "N"]).unwrap();
        assert_eq!(held(&saved_before), [row("w1", 5.0, ""), row("w2", 6.0, ""), row("w5", 7.0, "N")]);

        sk.set_link_wire_sources(&link, &names(&["", "", "N", "M"])).unwrap();
        let made = sk.clone();
        refresh(&mut sk, &[0.0, 1.0, 3.0], &["", "", "M"]).unwrap();
        assert_eq!(held(&sk), [row("w1", 0.0, ""), row("w2", 1.0, ""), row("w4", 3.0, "M")]);
        refresh(&mut sk, &[0.0, 3.0, 4.0], &["", "M", "L"]).unwrap();
        assert_eq!(held(&sk), [row("w1", 0.0, ""), row("w4", 3.0, "M"), row("w5", 4.0, "L")]);
        // the pieces are saved with the sketch
        let read: Sketch = serde_json::from_value(serde_json::to_value(&sk).unwrap()).unwrap();
        assert_eq!(held(&read), held(&sk));

        let mut sk = made.clone();
        for pieces in [["N", "M"], ["L", "K"]] {
            assert!(refresh(&mut sk, &[8.0, 9.0], &pieces).is_err());
            assert_eq!(sk, made);
        }
    }

    /// A link with one curve a piece of `pieces`, at x = 0, 1 and so on, under w1, w2 and so on.
    fn link_of_pieces(pieces: &[&str]) -> (Sketch, String) {
        let mut sk = Sketch::new();
        let source = LinkSource::Edge { body: "B".into(), at: Vec3::ZERO };
        let link = sk.add_link_with_wires(LinkKind::Include, source, &[], &at_xs(pieces.len())).unwrap();
        sk.set_link_wire_sources(&link, &names(pieces)).unwrap();
        (sk, link)
    }

    fn at_xs(n: usize) -> Vec<Vec<Vec3>> {
        (0..n).map(|k| vec![Vec3::new(k as f64, 0.0, 0.0), Vec3::new(k as f64, 0.0, 1.0)]).collect()
    }

    /// Curves of these pieces, not known where along them, as in a design saved before that was kept.
    fn names(pieces: &[&str]) -> Vec<WireSource> {
        pieces.iter().map(|piece| WireSource { piece: (*piece).into(), spans: Vec::new() }).collect()
    }

    /// Curves each of `piece`, 100 long, from and to these shares of it.
    fn along(piece: &str, at: &[[f64; 2]]) -> Vec<WireSource> {
        at.iter().map(|span| WireSource { piece: piece.into(), spans: vec![of_100(*span)] }).collect()
    }

    fn of_100([from, to]: [f64; 2]) -> [f64; 3] {
        [100.0 * from, 100.0 * to, 100.0]
    }

    fn ids(sk: &Sketch) -> Vec<&str> {
        sk.wires.iter().map(|w| w.id.as_str()).collect()
    }

    /// A sketch read from a file without the `w` counter has w1 of the picked source and w2 of the
    /// edge F. Read again with a curve of M between them, M's is new and F keeps w2: the count from
    /// nothing passes w1 and w2, both held, and gives w3.
    #[test]
    fn a_new_wires_id_is_not_one_a_later_wire_keeps() {
        let (sk, link) = link_of_pieces(&["", "F"]);
        let mut saved = serde_json::to_value(&sk).unwrap();
        saved.as_object_mut().unwrap().remove("counters").unwrap();
        let mut sk: Sketch = serde_json::from_value(saved).unwrap();
        sk.refresh_link_wires(&link, &at_xs(3), &names(&["", "M", "F"]), &vec![Vec::new(); 3], &[]).unwrap();
        assert_eq!(ids(&sk), ["w1", "w3", "w2"]);
        sk.validate_wires().unwrap();
    }

    /// With no `w` id left, a curve of a new piece M has none to take: the refresh is refused and
    /// the sketch is as it was, the exact curves of the wires it holds too. Curves of the pieces it
    /// has need no new id and are taken.
    #[test]
    fn a_refresh_with_no_id_left_changes_nothing() {
        let (mut sk, link) = link_of_pieces(&["", "F"]);
        let line = solidcraft_kernel::api::record::brep::Curve::Line { start: [0.0; 3], end: [0.0, 0.0, 1.0] };
        let exact = vec![vec![WireCurve { curve: line, interval: [0.0, 1.0] }]; 2];
        sk.set_link_wire_curves(&link, &exact).unwrap();
        let mut saved = serde_json::to_value(&sk).unwrap();
        saved["counters"]["w"] = u64::MAX.into();
        let mut sk: Sketch = serde_json::from_value(saved).unwrap();
        let held = sk.clone();
        let e = sk.refresh_link_wires(&link, &at_xs(2), &names(&["", "M"]), &exact, &[]).unwrap_err();
        assert!(e.to_string().contains("exhausted"), "{e}");
        assert_eq!(sk, held);
        sk.refresh_link_wires(&link, &at_xs(2), &names(&["", "F"]), &exact, &[]).unwrap();
        assert_eq!(sk, held);
    }

    /// The curves of one piece keep their ids by where they lie along it (#34046), whichever piece
    /// it is, the pick's own too: `was` had w1, w2 and so on, read again as `now`.
    /// - The first of two gone, the second keeps w2, and w1 is not given to it. So with one that
    ///   comes back where the other was, and one that is gone while the other parts in two, which
    ///   keeps w2 at the place it was.
    /// - A gap that moves, past where it was too, or closes, or opens another, leaves the curves
    ///   beside it theirs; a new one gets a new id.
    /// - Those that become one are the longest's, wherever that is among them, and of two as long the
    ///   first's; the others' ids go. One that becomes several is the longest of them.
    /// - What is left between two that each shared a sixth of it is neither's, nor is one that has
    ///   half of each. A curve between two gaps goes on while they move it by less than half its
    ///   length, and past that cannot be told from one of the last curve's: it goes, and the two at
    ///   the ends, which can, stay.
    /// - The one across a ring's start, [0.8, 1] and [0, 0.2], is the last, and goes on as that.
    #[test]
    fn the_curves_of_one_piece_keep_their_ids_by_where_they_lie_along_it() {
        let read = |piece: &str, was: &[WireSource], now: &[WireSource]| {
            let (mut sk, link) = link_of_pieces(&vec![piece; was.len()]);
            sk.set_link_wire_sources(&link, was).unwrap();
            sk.refresh_link_wires(&link, &at_xs(now.len()), now, &vec![Vec::new(); now.len()], &[]).unwrap();
            assert!(sk.wires.iter().map(|w| &w.source).eq(now));
            ids(&sk).join(" ")
        };
        let two = [[0.0, 0.4], [0.6, 1.0]];
        let three = [[0.0, 0.2], [0.3, 0.5], [0.6, 1.0]];
        let cases: [(&[[f64; 2]], &[[f64; 2]], &str); 21] = [
            (&two, &two[1..], "w2"),
            (&two, &two[..1], "w1"),
            (&two[1..], &two[..1], "w2"),
            (&two, &[[0.6, 0.75], [0.85, 1.0]], "w3 w2"),
            (&two, &[[0.0, 0.1], [0.3, 1.0]], "w1 w2"),
            (&two, &[[0.0, 0.85], [0.95, 1.0]], "w1 w2"),
            (&two, &[[0.0, 1.0]], "w1"),
            (&[[0.0, 1.0]], &two, "w1 w2"),
            (&[[0.0, 0.01], [0.02, 0.97], [0.98, 1.0]], &[[0.0, 1.0]], "w2"),
            (&[[0.0, 0.1], [0.1, 0.2], [0.2, 1.0]], &[[0.0, 1.0]], "w3"),
            (&[[0.0, 0.6], [0.6, 0.7], [0.7, 1.0]], &[[0.01, 0.99]], "w1"),
            // the longest by 0.03 mm in 50, whichever way the places are told
            (&[[0.0, 0.4997], [0.5, 1.0]], &[[0.0, 1.0]], "w2"),
            (&[[0.0, 0.1], [0.1, 0.5], [0.6, 0.9], [0.9, 1.0]], &[[0.0, 0.5], [0.6, 1.0]], "w2 w3"),
            (&[[0.0, 1.0]], &[[0.0, 0.2], [0.3, 1.0]], "w2 w1"),
            (&two, &[[0.0, 0.4], [0.6, 0.7], [0.8, 1.0]], "w1 w3 w2"),
            (&two, &[[0.35, 0.65]], "w3"),
            (&two, &[[0.2, 0.8]], "w3"),
            (&three, &[[0.0, 0.2], [0.6, 1.0]], "w1 w3"),
            (&three, &[[0.0, 0.29], [0.39, 0.59], [0.69, 1.0]], "w1 w2 w3"),
            (&three, &[[0.0, 0.55], [0.65, 0.75], [0.85, 1.0]], "w1 w4 w3"),
            (&three, &[[0.0, 0.1], [0.15, 0.2], [0.3, 0.5], [0.6, 1.0]], "w1 w4 w2 w3"),
        ];
        for piece in ["", "N"] {
            for (was, now, ids) in cases {
                assert_eq!(read(piece, &along(piece, was), &along(piece, now)), ids, "{was:?} {now:?}");
            }
            let ring = |near: &[[f64; 2]], across: [[f64; 2]; 2]| {
                let mut all = along(piece, near);
                all.push(WireSource { piece: piece.into(), spans: across.map(of_100).to_vec() });
                all
            };
            let was = ring(&[[0.3, 0.7]], [[0.8, 1.0], [0.0, 0.2]]);
            assert_eq!(read(piece, &was, &ring(&[], [[0.75, 1.0], [0.0, 0.1]])), "w2");
            // both gaps turned back by 0.12 of it, one past the start: each shares 0.18 of 0.3
            let was = along(piece, &[[0.1, 0.4], [0.6, 0.9]]);
            assert_eq!(read(piece, &was, &ring(&[[0.48, 0.78]], [[0.98, 1.0], [0.0, 0.28]])), "w2 w1");
            // 110 long with gaps at 20 to 30, 50 to 60 and 80 to 90, made 160 long at its end or at
            // its start: the gaps stay where they were from the other, and every curve is still there
            let at = |whole: f64, by: f64, ends: [f64; 2]| {
                let spans = [[ends[0], 20.0 + by], [30.0 + by, 50.0 + by], [60.0 + by, 80.0 + by], [90.0 + by, ends[1]]];
                spans.map(|[from, to]| WireSource { piece: piece.into(), spans: vec![[from, to, whole]] })
            };
            let was = at(110.0, 0.0, [0.0, 110.0]);
            assert_eq!(read(piece, &was, &at(160.0, 0.0, [0.0, 160.0])), "w1 w2 w3 w4");
            assert_eq!(read(piece, &was, &at(160.0, 50.0, [0.0, 160.0])), "w1 w2 w3 w4");
            // longer at its end with the second gone: by its share the one at 60 to 80 is the second,
            // by its distance from the start the third, so it is neither's
            let less = [0, 2, 3].map(|k| at(160.0, 0.0, [0.0, 160.0])[k].clone());
            assert_eq!(read(piece, &was, &less), "w1 w5 w4");
            // not known where: by their order, as before
            assert_eq!(read(piece, &names(&[piece, piece]), &along(piece, &two[1..])), "w1");
        }
    }

    /// One curve is joined from the edges B and C and names B, another is of the edge M. Read again with
    /// the names in another order (a pasted body), the first names C: it keeps w1, whichever way round B
    /// is read now, and M's keeps w2.
    /// - A curve of B elsewhere along it is not the one that was.
    /// - Two that share the edge B between them, the first 40 and the last 40 of its 100 long, are told
    ///   apart by where they lie along it, in either order.
    /// - Where no pieces are said, or B is in none of them, the ids go: refused where none is left.
    #[test]
    fn a_joined_curve_keeps_its_id_when_it_names_another_of_its_pieces() {
        let on = |pieces: &[(&str, [f64; 2])]| pieces.iter().map(|(piece, at)| ((*piece).to_string(), vec![of_100(*at)])).collect::<WirePieces>();
        let read = |was: &[WireSource], now: &[WireSource], pieces: &[WirePieces]| {
            let (mut sk, link) = link_of_pieces(&vec!["B"; was.len()]);
            sk.set_link_wire_sources(&link, was).unwrap();
            let refreshed = sk.refresh_link_wires(&link, &at_xs(now.len()), now, &vec![Vec::new(); now.len()], pieces);
            refreshed.map(|()| ids(&sk).join(" "))
        };
        let one = |piece: &str, at: [f64; 2]| along(piece, &[at]).remove(0);
        let was = [one("B", [0.0, 1.0]), one("M", [0.0, 1.0])];
        let now = [one("C", [0.0, 1.0]), one("M", [0.0, 1.0])];
        for b in [[0.0, 1.0], [1.0, 0.0]] {
            let pieces = [on(&[("B", b), ("C", [0.0, 1.0])]), on(&[("M", [0.0, 1.0])])];
            assert_eq!(read(&was, &now, &pieces).unwrap(), "w1 w2");
        }
        let elsewhere = [on(&[("B", [0.0, 0.3]), ("C", [0.0, 1.0])]), on(&[("M", [0.0, 1.0])])];
        assert_eq!(read(&[one("B", [0.5, 1.0]), was[1].clone()], &now, &elsewhere).unwrap(), "w3 w2");
        assert_eq!(read(&was, &now, &[]).unwrap(), "w3 w2");

        let was = along("B", &[[0.0, 0.4], [0.6, 1.0]]);
        let (first, second) = (on(&[("B", [0.0, 0.4]), ("C", [0.0, 1.0])]), on(&[("B", [0.6, 1.0]), ("D", [0.0, 1.0])]));
        let (c, d) = (one("C", [0.0, 1.0]), one("D", [0.0, 1.0]));
        assert_eq!(read(&was, &[c.clone(), d.clone()], &[first.clone(), second.clone()]).unwrap(), "w1 w2");
        assert_eq!(read(&was, &[d.clone(), c.clone()], &[second.clone(), first.clone()]).unwrap(), "w2 w1");
        // one still names B, the other not
        assert_eq!(read(&was, &[c.clone(), one("B", [0.6, 1.0])], &[first, on(&[("B", [0.6, 1.0])])]).unwrap(), "w1 w2");
        assert!(read(&was, &[c.clone(), d.clone()], &[on(&[("C", [0.0, 1.0])]), on(&[("D", [0.0, 1.0])])]).is_err());
        assert!(read(&was, &[c, d], &[]).is_err());
    }

    /// Curves of the pick (w1), of B, 10 long (w2), and of C, 100 long (w3). Read again, those of B and C
    /// are one with one of a piece none of them named, A, which comes first by name: it has 10 mm of
    /// w2 and 100 of w3, and is w3. The same with B the longer, w2, and of two as long the first's.
    /// With a further curve of D and B, w2 of B, lost to w3 at the first, is looked for there: it is at
    /// its own place along B, or, at another, new.
    #[test]
    fn a_curve_joined_from_several_goes_on_as_the_longest_of_them() {
        let on = |piece: &str, at: [f64; 2], whole: f64| (piece.to_string(), vec![[at[0], at[1], whole]]);
        let read = |b: f64, c: f64, more: &[WirePieces]| {
            let (mut sk, link) = link_of_pieces(&["", "B", "C"]);
            let source = |(piece, spans): (String, Vec<[f64; 3]>)| WireSource { piece, spans };
            let was = [on("", [0.0, 50.0], 50.0), on("B", [0.0, b], b), on("C", [0.0, c], c)].map(source);
            sk.set_link_wire_sources(&link, &was).unwrap();
            let mut pieces = vec![
                WirePieces::from([on("", [0.0, 50.0], 50.0)]),
                WirePieces::from([on("A", [0.0, 5.0], 5.0), on("B", [0.0, b], b), on("C", [0.0, c], c)]),
            ];
            pieces.extend_from_slice(more);
            let now: Vec<_> = pieces.iter().filter_map(|on| on.iter().next()).map(|(piece, spans)| source((piece.clone(), spans.clone()))).collect();
            sk.refresh_link_wires(&link, &at_xs(now.len()), &now, &vec![Vec::new(); now.len()], &pieces).unwrap();
            ids(&sk).join(" ")
        };
        assert_eq!(read(10.0, 100.0, &[]), "w1 w3");
        assert_eq!(read(100.0, 10.0, &[]), "w1 w2");
        assert_eq!(read(10.0, 10.0, &[]), "w1 w2");
        let further = |at: [f64; 2]| [WirePieces::from([on("AD", [0.0, 5.0], 5.0), on("B", at, 10.0)])];
        assert_eq!(read(10.0, 100.0, &further([0.0, 9.0])), "w1 w3 w2");
        let (mut sk, link) = link_of_pieces(&["", "B", "C"]);
        let of_b = WireSource { piece: "B".into(), spans: vec![[0.0, 2.0, 10.0]] };
        let of_c = WireSource { piece: "C".into(), spans: vec![[0.0, 100.0, 100.0]] };
        sk.set_link_wire_sources(&link, &[WireSource::default(), of_b, of_c]).unwrap();
        let pieces = [
            WirePieces::from([(String::new(), Vec::new())]),
            WirePieces::from([on("A", [0.0, 5.0], 5.0), on("B", [0.0, 2.0], 10.0), on("C", [0.0, 100.0], 100.0)]),
            WirePieces::from([on("AD", [0.0, 5.0], 5.0), on("B", [6.0, 9.0], 10.0)]),
        ];
        let now = names(&["", "A", "AD"]);
        sk.refresh_link_wires(&link, &at_xs(3), &now, &vec![Vec::new(); 3], &pieces).unwrap();
        assert_eq!(ids(&sk), ["w1", "w3", "w4"]);
    }

    /// The offset of an edge along x, from x = 0 to 60, is stored in three curves, w1 from 0 to 8, w2 from 12
    /// to 30 and w3 from 34 to 60. The first is cut away where it was, so what is read before an edit is
    /// the other two, w2 and w3; the edit makes the offset at another distance.
    /// - The first is there again: it is w1. The same where the edge has since been cut back to x = -10
    ///   at its start or to 70 at its end, longer by 10: w2 and w3 say how the places are told now.
    /// - The new curve is where none was, from 9 to 11: it is new. So where the edge now starts at
    ///   x = 10 and it runs from 10 to 11.5, though its share of the edge is within w1's.
    /// - The curve was there before the edit too, told to be another then: it stays that one.
    /// - Where the stored curves don't say where along the edge they are (a design saved before): by
    ///   their order, w1, where all three are there again; one that comes after w2 and w3 is new.
    #[test]
    fn an_edit_gives_an_id_back_to_the_curve_that_is_there_again() {
        let stored = [[0.0, 8.0], [12.0, 30.0], [34.0, 60.0]];
        let rest = [[12.0, 30.0], [34.0, 60.0]];
        let with = |more: [f64; 2]| vec![more, rest[0], rest[1]];
        let cases: [(bool, [f64; 2], Vec<[f64; 2]>, Vec<[f64; 2]>, &str); 8] = [
            (true, [0.0, 60.0], rest.to_vec(), with([0.0, 8.0]), "w1 w2 w3"),
            (true, [-10.0, 60.0], rest.to_vec(), with([0.0, 8.0]), "w1 w2 w3"),
            (true, [0.0, 70.0], rest.to_vec(), with([0.0, 8.0]), "w1 w2 w3"),
            (true, [0.0, 60.0], rest.to_vec(), with([9.0, 11.0]), "w4 w2 w3"),
            (true, [10.0, 60.0], rest.to_vec(), with([10.0, 11.5]), "w4 w2 w3"),
            (true, [0.0, 60.0], vec![[12.0, 30.0], [34.0, 44.0], [48.0, 60.0]], vec![[12.0, 30.0], [34.0, 44.0], [48.0, 60.0]], "w2 w4 w3"),
            (false, [0.0, 60.0], rest.to_vec(), with([0.0, 8.0]), "w1 w2 w3"),
            (false, [0.0, 60.0], rest.to_vec(), vec![rest[0], rest[1], [62.0, 70.0]], "w2 w3 w4"),
        ];
        for (says, [start, end], before, after, kept) in cases {
            let place = |[from, to]: [f64; 2]| vec![[from - start, to - start, end - start]];
            let source = |at: &[[f64; 2]]| at.iter().map(|at| WireSource { piece: String::new(), spans: place(*at) }).collect::<Vec<_>>();
            let pieces = |at: &[[f64; 2]]| at.iter().map(|at| WirePieces::from([("E".to_string(), place(*at))])).collect::<Vec<_>>();
            let mut sk = Sketch::new();
            let edge = LinkSource::Edge { body: "B".into(), at: Vec3::ZERO };
            let link = sk.add_link_with_wires(LinkKind::Include, edge, &[], &on_x(&stored)).unwrap();
            sk.set_link_wire_sources(&link, &if says { of_60(&stored) } else { names(&["", "", ""]) }).unwrap();
            let held = sk.wires.clone();
            let was: Vec<_> = held.iter().map(|w| WirePieces::from([("E".to_string(), w.source.spans.clone())])).collect();
            assert_eq!(sk.reread_link_wires(&link, &on_x(&before), &source(&before), &pieces(&before)).unwrap(), Reread::There);
            let read: Vec<String> = ids(&sk).into_iter().map(String::from).collect();
            let moved: Vec<Vec<Vec3>> = on_x(&after).into_iter().map(|w| w.into_iter().map(|p| p + Vec3::Y * 4.0).collect()).collect();
            sk.set_link_wires_from(&link, &moved, &source(&after), &pieces(&after)).unwrap();
            sk.regain_link_wires(&link, &held, &was, &pieces(&after), &read);
            assert_eq!(ids(&sk).join(" "), kept, "{says} {start} {end} {after:?}");
            sk.validate_wires().unwrap();
        }
    }

    /// A pick made anew gives a curve joined from two pieces the id of the longer one, in mm, not of
    /// the larger share of its own piece: all of B is 10 long, all of A 100.
    #[test]
    fn a_curve_picked_anew_over_two_pieces_goes_on_as_the_longer() {
        let all = |piece: &str, long: f64| (piece.to_string(), vec![[0.0, long, long]]);
        for order in [["B", "A"], ["A", "B"]] {
            let (mut sk, link) = link_of_pieces(&order);
            let was = order.map(|piece| WirePieces::from([all(piece, if piece == "A" { 100.0 } else { 10.0 })]));
            let now = WirePieces::from([all("A", 100.0), all("B", 10.0)]);
            sk.set_link_wires_repicked(&link, &at_xs(1), &names(&[""]), &was, &[now], Reread::There).unwrap();
            assert_eq!(ids(&sk), [if order[0] == "A" { "w1" } else { "w2" }]);
        }
    }

    /// A design saved before curves said where they lie has the offset of an edge along x in pieces,
    /// w1, w2 and so on, from and to these x. Read again:
    /// - as many curves or more go by their order, wherever they are, as they did then;
    /// - fewer, by where the pieces are: one that covers them all is the longest one's, and with one
    ///   of two pieces gone the other keeps its id, at the same places and with the edge read either
    ///   way round;
    /// - fewer with the model changed too (all of it 50 away, the edge a tenth longer): by the
    ///   pieces' lengths and gaps, the same.
    /// - The three pieces of a ring, the last across its start, are the longest one's too.
    #[test]
    fn curves_saved_without_their_places_go_on_as_the_longest_piece_of_each() {
        let line = |[from, to]: [f64; 2], y: f64| (0..=4).map(|k| Vec3::new(from + (to - from) * f64::from(k) / 4.0, y, 0.0)).collect::<Vec<_>>();
        let saved = |wires: &[Vec<Vec3>]| {
            let mut sk = Sketch::new();
            let source = LinkSource::Edge { body: "B".into(), at: Vec3::ZERO };
            let link = sk.add_link_with_wires(LinkKind::Include, source, &[], wires).unwrap();
            assert!(sk.wires.iter().all(|w| w.source.is_empty()));
            (sk, link)
        };
        let short_long_short = [[0.0, 0.1], [0.5, 19.5], [19.8, 20.0]];
        let cases: [(&[[f64; 2]], &[[f64; 2]], &str); 7] = [
            (&short_long_short, &[[0.0, 20.0]], "w2"),
            (&[[0.0, 1.0], [1.5, 3.0], [3.5, 20.0]], &[[0.0, 20.0]], "w3"),
            (&[[0.0, 12.0], [12.5, 20.0]], &[[0.0, 20.0]], "w1"),
            (&[[0.0, 6.0], [10.0, 20.0]], &[[0.0, 6.0]], "w1"),
            (&[[0.0, 6.0], [10.0, 20.0]], &[[10.0, 20.0]], "w2"),
            (&[[0.0, 0.1], [0.5, 6.0], [10.0, 20.0]], &[[0.0, 6.0], [10.0, 20.0]], "w2 w3"),
            (&short_long_short, &[[0.0, 4.0], [5.0, 14.0], [15.0, 19.0], [19.5, 20.0]], "w1 w2 w3 w4"),
        ];
        for (was, now, kept) in cases {
            for (away, longer) in [(0.0, 1.0), (50.0, 1.0), (50.0, 1.1)] {
                for back in [false, true] {
                    let (mut sk, link) = saved(&was.iter().map(|at| line(*at, 0.0)).collect::<Vec<_>>());
                    let whole = 20.0 * longer;
                    let span = |[from, to]: [f64; 2]| {
                        let [from, to] = [from * longer, to * longer];
                        if back { [whole - from, whole - to, whole] } else { [from, to, whole] }
                    };
                    let sources: Vec<_> = now.iter().map(|at| WireSource { piece: String::new(), spans: vec![span(*at)] }).collect();
                    let wires: Vec<_> = now.iter().map(|at| line(at.map(|x| x * longer), away)).collect();
                    sk.refresh_link_wires(&link, &wires, &sources, &vec![Vec::new(); now.len()], &[]).unwrap();
                    assert_eq!(ids(&sk).join(" "), kept, "{was:?} {now:?} {away} {longer} {back}");
                    // from here on they say where they lie, and keep their ids by that
                    sk.refresh_link_wires(&link, &wires, &sources, &vec![Vec::new(); now.len()], &[]).unwrap();
                    assert_eq!(ids(&sk).join(" "), kept);
                }
            }
        }
        // one that lies where it did keeps its id, though the other is found nowhere
        let (mut sk, link) = saved(&[[40.0, 60.0], [70.0, 80.0], [90.0, 100.0]].map(|at| line(at, 0.0)));
        let now = [[0.0, 10.0], [40.0, 60.0]];
        let sources = now.map(|[from, to]| WireSource { piece: String::new(), spans: vec![[from, to, 100.0]] });
        sk.refresh_link_wires(&link, &now.map(|at| line(at, 0.0)), &sources, &[Vec::new(), Vec::new()], &[]).unwrap();
        assert_eq!(ids(&sk), ["w4", "w1"]);
        // the curves of a link that says nothing of where they lie stay in order
        let (mut sk, link) = saved(&[[0.0, 10.0], [10.0, 20.0], [20.0, 30.0]].map(|at| line(at, 0.0)));
        sk.set_link_wires(&link, &[[10.0, 20.0], [20.0, 30.0]].map(|at| line(at, 0.0))).unwrap();
        assert_eq!(ids(&sk), ["w1", "w2"]);
        let arc = |from: f64, to: f64| -> Vec<Vec3> {
            (0..=90)
                .map(|k| (from + (to - from) * f64::from(k) / 90.0).to_radians())
                .map(|a| Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), 0.0))
                .collect()
        };
        let (mut sk, link) = saved(&[arc(30.0, 60.0), arc(65.0, 100.0), arc(105.0, 385.0)]);
        let round = 20.0 * std::f64::consts::PI;
        let source = WireSource { piece: String::new(), spans: vec![[0.0, round, round]] };
        sk.refresh_link_wires(&link, &[arc(0.0, 360.0)], &[source], &[Vec::new()], &[]).unwrap();
        assert_eq!(ids(&sk), ["w3"]);
    }

    /// Picked anew, two curves of one piece are told apart the same way. The edge A runs on along B,
    /// cut into two (w2, w3). Picked on B with the first of them gone, the second is still w3, though
    /// it is the pick's now, and w2 is not given to it, nor to the one of a piece D the link had
    /// none of: B is still there. A's is w1.
    #[test]
    fn a_link_picked_anew_tells_the_curves_of_one_piece_by_where_they_lie() {
        let at = |piece: &str, span: [f64; 2]| WirePieces::from([(piece.to_string(), vec![of_100(span)])]);
        let was = [at("A", [0.0, 1.0]), at("B", [0.0, 0.4]), at("B", [0.6, 1.0])];
        let (made, link) = link_of_pieces(&["", "B", "B"]);
        let mut sk = made.clone();
        sk.set_link_wires_repicked(&link, &at_xs(2), &names(&["", "A"]), &was, &[was[2].clone(), was[0].clone()], Reread::There).unwrap();
        assert_eq!(ids(&sk), ["w3", "w1"]);
        let mut sk = made.clone();
        let now = [was[2].clone(), was[0].clone(), at("D", [0.0, 1.0])];
        sk.set_link_wires_repicked(&link, &at_xs(3), &names(&["", "A", "D"]), &was, &now, Reread::There).unwrap();
        assert_eq!(ids(&sk), ["w3", "w1", "w4"]);
    }

    /// An edge read from its other end, 100 long, w1 from it 0 to 30 at x = 0 and w2 50 to 100 at
    /// x = 1. Its face turned over, or the edge's other face picked: the curves are where they were,
    /// at 100 to 70 and 50 to 0, which without the curves' places would read as w2 and w1. The edge's
    /// curve made anew the other way round: they come in the other order, at 100 to 50 and 30 to 0.
    /// The same for a piece the source runs on along, picked anew, and with the first gone.
    #[test]
    fn curves_of_an_edge_read_from_its_other_end_keep_their_ids() {
        let source = |piece: &str, [from, to]: [f64; 2]| WireSource { piece: piece.into(), spans: vec![[from, to, 100.0]] };
        let [first, second] = [0, 1].map(|k| at_xs(2)[k].clone());
        for piece in ["", "N"] {
            let (mut made, link) = link_of_pieces(&[piece, piece]);
            let was = [source(piece, [0.0, 30.0]), source(piece, [50.0, 100.0])];
            made.set_link_wire_sources(&link, &was).unwrap();
            let over = [source(piece, [100.0, 70.0]), source(piece, [50.0, 0.0])];
            let anew = [source(piece, [100.0, 50.0]), source(piece, [30.0, 0.0])];
            let both = [first.clone(), second.clone()];
            let swapped = [second.clone(), first.clone()];
            for (wires, now, kept) in [
                (&both[..], &over[..], "w1 w2"),
                (&swapped[..], &anew[..], "w2 w1"),
                (&both[1..], &over[1..], "w2"),
                (&swapped[..1], &anew[..1], "w2"),
            ] {
                let mut sk = made.clone();
                sk.refresh_link_wires(&link, wires, now, &vec![Vec::new(); now.len()], &[]).unwrap();
                assert_eq!(ids(&sk).join(" "), kept, "{now:?}");
                // what is saved is what was read, and comes back so
                assert!(sk.wires.iter().map(|w| &w.source).eq(now));
                let read: Sketch = serde_json::from_value(serde_json::to_value(&sk).unwrap()).unwrap();
                assert_eq!(read.wires, sk.wires);
                let on = |all: &[WireSource]| all.iter().map(|s| WirePieces::from([("E".to_string(), s.spans.clone())])).collect::<Vec<_>>();
                let mut sk = made.clone();
                sk.set_link_wires_repicked(&link, wires, now, &on(&was), &on(now), Reread::There).unwrap();
                assert_eq!(ids(&sk).join(" "), kept, "{now:?}");
            }
        }
    }

    /// Lines along x from and to these.
    fn on_x(at: &[[f64; 2]]) -> Vec<Vec<Vec3>> {
        at.iter().map(|[from, to]| vec![Vec3::new(*from, 0.0, 0.0), Vec3::new(*to, 0.0, 0.0)]).collect()
    }

    /// Curves of the pick, 60 long, from and to these mm of it.
    fn of_60(at: &[[f64; 2]]) -> Vec<WireSource> {
        at.iter().map(|[from, to]| WireSource { piece: String::new(), spans: vec![[*from, *to, 60.0]] }).collect()
    }

    /// The offset of an edge along x, 60 long, is in three curves, w1 from 0 to 8, w2 from 12 to 30 and
    /// w3 from 34 to 60, and frozen; then the model loses the first and parts the last at 44 to 48.
    /// Read again there are three as before, and told by their places in the list each id would go to
    /// the next curve. They go by where the curves lie: w2 to 12 to 30, w3 to 48 to 60, the longer of
    /// the two in its place, and w1 goes.
    /// - The same with a short curve lost before a long one, 2 away, and a short one come after it: a
    ///   short curve beside the end of a long one is not in its place.
    /// - Moved 50 away as well none lies where one did: they go by where along the edge they say they
    ///   are, the same; not where they don't say (a design saved before), and nothing is changed then.
    /// - A single curve of all the edge moved so is still that one; of a part of it, not known to be.
    #[test]
    fn a_frozen_links_curves_are_read_again_by_where_they_lie() {
        let was = [[0.0, 8.0], [12.0, 30.0], [34.0, 60.0]];
        let now = [[12.0, 30.0], [34.0, 44.0], [48.0, 60.0]];
        let frozen = |at: &[[f64; 2]], sources: &[WireSource]| {
            let mut sk = Sketch::new();
            let source = LinkSource::Edge { body: "B".into(), at: Vec3::ZERO };
            let link = sk.add_link_with_wires(LinkKind::Include, source, &[], &on_x(at)).unwrap();
            sk.set_link_wire_sources(&link, sources).unwrap();
            (sk, link)
        };
        let moved = |at: &[[f64; 2]]| on_x(at).into_iter().map(|w| w.into_iter().map(|p| p + Vec3::Y * 50.0).collect()).collect::<Vec<Vec<Vec3>>>();
        for sources in [of_60(&was), names(&["", "", ""])] {
            let (mut sk, link) = frozen(&was, &sources);
            assert_eq!(sk.reread_link_wires(&link, &on_x(&now), &of_60(&now), &[]).unwrap(), Reread::There);
            assert_eq!(ids(&sk), ["w2", "w4", "w3"]);
            assert!(sk.wires.iter().map(|w| w.source.clone()).eq(of_60(&now)));
        }
        let (long, then) = ([[0.0, 3.0], [5.0, 1000.0]], [[5.0, 1000.0], [1002.0, 1005.0]]);
        let (mut sk, link) = frozen(&long, &names(&["", ""]));
        assert_eq!(sk.reread_link_wires(&link, &on_x(&then), &names(&["", ""]), &[]).unwrap(), Reread::There);
        assert_eq!(ids(&sk), ["w2", "w3"]);

        let (mut sk, link) = frozen(&was, &of_60(&was));
        assert_eq!(sk.reread_link_wires(&link, &moved(&now), &of_60(&now), &[]).unwrap(), Reread::Along);
        assert_eq!(ids(&sk), ["w2", "w4", "w3"]);
        let (mut sk, link) = frozen(&was, &names(&["", "", ""]));
        let held = sk.clone();
        assert_eq!(sk.reread_link_wires(&link, &moved(&now), &of_60(&now), &[]).unwrap(), Reread::Nowhere);
        assert_eq!(sk, held);
        for (at, found) in [([0.0, 60.0], Reread::Along), ([40.0, 60.0], Reread::Nowhere)] {
            let (mut sk, link) = frozen(&[at], &names(&[""]));
            assert_eq!(sk.reread_link_wires(&link, &moved(&[at]), &of_60(&[at]), &[]).unwrap(), found);
            assert_eq!(ids(&sk), ["w1"]);
        }
    }

    /// The offset round a slot 300 long, cut at the slot's ends, is its two sides, w1 at y = 0 and w2 at
    /// y = 2, nearer each other than a hundredth of their length (3). Read again:
    /// - w1's side gone and the other in two, x from 0 to 130 and 150 to 300: the longer is w2, and
    ///   neither is w1. So with the other whole, and with all of it moved by 0.5 towards w1's.
    /// - Of a link with the side at y = 2 alone, and the other one come before it: the one there is w1.
    /// - Both parted, each part is its own side's.
    #[test]
    fn of_two_curves_side_by_side_the_nearer_is_the_one_that_was_there() {
        let sides = |at: &[[f64; 3]]| at.iter().map(|[y, from, to]| vec![Vec3::new(*from, *y, 0.0), Vec3::new(*to, *y, 0.0)]).collect::<Vec<_>>();
        let both = [[0.0, 0.0, 300.0], [2.0, 0.0, 300.0]];
        let cases: [(&[[f64; 3]], &[[f64; 3]], &str); 5] = [
            (&both, &[[2.0, 0.0, 130.0], [2.0, 150.0, 300.0]], "w3 w2"),
            (&both, &both[1..], "w2"),
            (&both, &[[1.5, 0.0, 300.0]], "w2"),
            (&both[1..], &both, "w2 w1"),
            (&both, &[[0.0, 0.0, 130.0], [0.0, 150.0, 300.0], [2.0, 0.0, 200.0], [2.0, 250.0, 300.0]], "w3 w1 w2 w4"),
        ];
        for (was, now, kept) in cases {
            let mut sk = Sketch::new();
            let source = LinkSource::Edge { body: "B".into(), at: Vec3::ZERO };
            let link = sk.add_link_with_wires(LinkKind::Include, source, &[], &sides(was)).unwrap();
            let sources = vec![WireSource::default(); now.len()];
            assert_eq!(sk.reread_link_wires(&link, &sides(now), &sources, &[]).unwrap(), Reread::There);
            assert_eq!(ids(&sk).join(" "), kept, "{was:?} {now:?}");
        }
    }

    /// A link on the edge A in two curves, w1 and w2, picked on the edge B. Known to be A's, they go on
    /// in order. Told only by where along what the link reads now they say they are, A may be another
    /// edge than theirs: neither goes on to B's.
    #[test]
    fn curves_not_known_to_be_of_an_edge_dont_go_on_in_order() {
        for (how, kept) in [(Reread::There, ["w1", "w2"]), (Reread::Along, ["w3", "w4"])] {
            let (mut sk, link) = link_of_pieces(&["", ""]);
            sk.set_link_wires_repicked(&link, &at_xs(2), &names(&["", ""]), &pieces(&["A", "A"]), &pieces(&["B", "B"]), how).unwrap();
            assert_eq!(ids(&sk), kept);
        }
    }

    /// An offset picked anew though what it had can't be read, in the three curves of
    /// [`a_frozen_links_curves_are_read_again_by_where_they_lie`]:
    /// - its new curves at the places of w2 and w3 are those, and one elsewhere is new;
    /// - nowhere near, with the source gone, three laid out as they were keep their ids, and three
    ///   others or two of them don't: nothing says which is which. With the source there but none of
    ///   them its own any more, none does;
    /// - one curve is the link's one curve wherever the link is pointed, but not where the source is
    ///   there and has lost it;
    /// - curves of the edge N the source ran on along go by where along it they were, and with one of
    ///   it only and its place not known, by that.
    #[test]
    fn a_link_that_cant_be_read_gives_its_ids_only_to_curves_known_to_be_the_same() {
        let was = [[0.0, 8.0], [12.0, 30.0], [34.0, 60.0]];
        let far = |at: &[[f64; 2]]| at.iter().map(|[from, to]| [from + 500.0, to + 500.0]).collect::<Vec<_>>();
        let picked = |held: &[[f64; 2]], said: &[WireSource], now: &[[f64; 2]], of: &[WireSource], gone: bool| {
            let mut sk = Sketch::new();
            let source = LinkSource::Edge { body: "B".into(), at: Vec3::ZERO };
            let link = sk.add_link_with_wires(LinkKind::Include, source, &[], &on_x(held)).unwrap();
            sk.set_link_wire_sources(&link, said).unwrap();
            let pieces: Vec<WirePieces> = of.iter().map(|s| WirePieces::from([(s.piece.clone(), s.spans.clone())])).collect();
            sk.set_link_wires_unread(&link, &on_x(now), of, &pieces, gone).unwrap();
            ids(&sk).join(" ")
        };
        let on = |piece: &str, at: &[[f64; 2]]| {
            at.iter().map(|[from, to]| WireSource { piece: piece.into(), spans: vec![[*from, *to, 60.0]] }).collect::<Vec<_>>()
        };
        let own = |at: &[[f64; 2]]| on("", at);
        let new = |at: &[[f64; 2]]| on("E", at);
        let there = [[12.0, 30.0], [34.0, 60.0], [90.0, 99.0]];
        for gone in [true, false] {
            assert_eq!(picked(&was, &own(&was), &there, &new(&there), gone), "w2 w3 w4", "{gone}");
        }
        let others = [[0.0, 20.0], [22.0, 30.0], [34.0, 60.0]];
        for (now, gone, kept) in
            [(&was[..], true, "w1 w2 w3"), (&was[..], false, "w4 w5 w6"), (&others[..], true, "w4 w5 w6"), (&was[1..], true, "w4 w5")]
        {
            assert_eq!(picked(&was, &own(&was), &far(now), &new(now), gone), kept, "{now:?} {gone}");
        }
        for (gone, kept) in [(true, "w1"), (false, "w2")] {
            assert_eq!(picked(&was[..1], &own(&was[..1]), &far(&was[1..2]), &new(&was[1..2]), gone), kept);
        }
        // N's first gone and one come after the other
        let now = [[12.0, 30.0], [40.0, 48.0]];
        assert_eq!(picked(&was[..2], &on("N", &was[..2]), &far(&now), &on("N", &now), false), "w2 w3");
        assert_eq!(picked(&was[..1], &names(&["N"]), &far(&now[..1]), &on("N", &now[..1]), false), "w1");
        assert_eq!(picked(&was[..2], &names(&["N", "N"]), &far(&now), &on("N", &now), true), "w3 w4");
    }

    /// An empty list says each wire comes from the source itself, whatever it said before.
    #[test]
    fn wires_said_to_come_from_nothing_else_come_from_the_source_itself() {
        let (mut sk, link) = link_of_pieces(&["", "F"]);
        sk.set_link_wire_sources(&link, &[]).unwrap();
        assert!(sk.wires.iter().all(|w| w.source.is_empty()));
        assert!(sk.set_link_wire_sources(&link, &names(&["F"])).is_err());
    }

    /// The pieces of each wire, one letter each, not known where along them.
    fn pieces(wires: &[&str]) -> Vec<WirePieces> {
        wires.iter().map(|w| w.chars().map(|piece| (piece.to_string(), Vec::new())).collect()).collect()
    }

    /// A link picked on the edge A that runs on along B and C (w1, w2, w3), picked anew:
    /// - on B, all three still there: each curve keeps its id, though B's now comes first and says
    ///   no piece and A's says A. By what the curves say alone B's takes w1 and w2 goes;
    /// - on B with A gone: w2 is B's and w3 is C's, and w1 goes;
    /// - on D, which runs on along E: none of the pieces is there, so the ids go on in order;
    /// - on D, which runs on along B: B's keeps w2, and D's has the pick's id, w1;
    /// - on B, now joined with C: the curve has as much of w2 as of w3, and is w2; A's is w1.
    ///
    /// With nothing known of the curves but what they say, B's and C's are found still. The third may
    /// be A's or that of an edge past C: nothing says it is the one the pick had, and w1 goes.
    #[test]
    fn a_link_picked_anew_keeps_the_ids_of_the_curves_still_there() {
        let (made, link) = link_of_pieces(&["", "B", "C"]);
        let repicked = |known: &[&str], sources: &[&str], now: &[&str]| {
            let mut sk = made.clone();
            let (wires, said) = (at_xs(now.len()), names(sources));
            if known.is_empty() {
                sk.set_link_wires_unread(&link, &wires, &said, &pieces(now), true).unwrap();
            } else {
                sk.set_link_wires_repicked(&link, &wires, &said, &pieces(known), &pieces(now), Reread::There).unwrap();
            }
            assert!(sk.wires.iter().map(|w| w.source.piece.as_str()).eq(sources.iter().copied()));
            ids(&sk).join(" ")
        };
        let known = ["A", "B", "C"];
        assert_eq!(repicked(&known, &["", "A", "C"], &["B", "A", "C"]), "w2 w1 w3");
        assert_eq!(repicked(&known, &["", "C"], &["B", "C"]), "w2 w3");
        assert_eq!(repicked(&known, &["", "E"], &["D", "E"]), "w1 w2");
        assert_eq!(repicked(&known, &["", "B"], &["D", "B"]), "w1 w2");
        assert_eq!(repicked(&known, &["B", ""], &["B", "D"]), "w2 w1");
        assert_eq!(repicked(&known, &["", "A"], &["BC", "A"]), "w2 w1");
        assert_eq!(repicked(&[], &["", "A", "C"], &["B", "A", "C"]), "w2 w4 w3");
        let mut sk = made.clone();
        sk.set_link_wires_from(&link, &at_xs(3), &names(&["", "A", "C"]), &[]).unwrap();
        assert_eq!(ids(&sk), ["w1", "w4", "w3"]);
    }

    /// Curves joined from several pieces say one of them only, so what they say can be another
    /// curve's after a new pick: they are told by all their pieces.
    /// - The chain F, K, S cut inside S, picked on S: w1 is F, K and the near part of S, w2 the far
    ///   part, both the pick's. Picked on F, w2's says S, as w1's could.
    /// - The same chain cut inside K, picked on F: w1 is F and the near part of K, w2 the far part
    ///   and S, and says K. Picked on S, w1's says K.
    #[test]
    fn a_link_picked_anew_tells_joined_curves_by_all_their_pieces() {
        let (mut sk, link) = link_of_pieces(&["", ""]);
        sk.set_link_wires_repicked(&link, &at_xs(2), &names(&["", "S"]), &pieces(&["FKS", "S"]), &pieces(&["FKS", "S"]), Reread::There).unwrap();
        assert_eq!(ids(&sk), ["w1", "w2"]);
        let (mut sk, link) = link_of_pieces(&["", "K"]);
        sk.set_link_wires_repicked(&link, &at_xs(2), &names(&["", "K"]), &pieces(&["FK", "KS"]), &pieces(&["KS", "FK"]), Reread::There).unwrap();
        assert_eq!(ids(&sk), ["w2", "w1"]);
    }

    #[test]
    fn wire_space_invalid_producers_and_move_are_atomic() {
        let mut sk = Sketch::new();
        let wire = sk.add_drawn_wire_in(&[Vec3::ZERO, Vec3::Z], WireSpace::Component).unwrap();
        sk.add_drawn_wire(&[Vec3::ZERO]).unwrap();
        assert_eq!(sk.move_drawn_point(&wire, 0, Vec3::X).unwrap(), 1);
        assert_eq!(sk.wires[1].fit[0], Vec3::ZERO);
        let before = sk.clone();
        assert!(sk.move_drawn_point(&wire, 0, Vec3::Z).is_err());
        assert_eq!(sk, before);
        assert!(sk.add_link_with_wires(LinkKind::Include, LinkSource::Origin, &[], &[vec![Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0)]]).is_err());
        assert_eq!(sk, before);
        assert!(sk.add_link_with_wires(LinkKind::Include, LinkSource::Origin, &[], &[vec![Vec3::ZERO; MAX_WIRE_POINTS + 1]]).is_err());
        assert_eq!(sk, before);
        sk.validate_wires().unwrap();
    }

    /// Through points around a circle that end where they start, the spline turns as smoothly at
    /// the closing point as everywhere else; an open one keeps its mirrored end tangents.
    #[test]
    fn a_closed_spline_is_smooth_where_it_closes() {
        let ring: Vec<Vec3> =
            (0..=12).map(|k| f64::from(k) * std::f64::consts::TAU / 12.0).map(|a| Vec3::new(a.det_cos(), a.det_sin(), 0.0)).collect();
        let pts = fit_polyline(&ring);
        let dir = |a: Vec3, b: Vec3| (b - a).normalized().unwrap();
        let n = pts.len();
        let (start, end) = (dir(pts[0], pts[1]), dir(pts[n - 2], pts[n - 1]));
        let mid = |i: usize| dir(pts[i - 1], pts[i]).dot(dir(pts[i], pts[i + 1]));
        assert!(
            start.dot(end) >= mid(solidcraft_geom::catmull_rom::SPAN_SAMPLES) - 1e-9,
            "turn at the close {}, at a fit point {}",
            start.dot(end),
            mid(solidcraft_geom::catmull_rom::SPAN_SAMPLES)
        );
        let open = fit_polyline(&ring[..12]);
        assert_eq!(open.first(), ring.first());
        assert_eq!(open.last(), ring.get(11));
    }

    #[test]
    fn an_arc_from_three_points_is_exact() {
        // A quarter circle of radius 10 in the XY plane: 0° through 45° to 90°.
        let arc = arc_from_3_points(
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(5.0 * std::f64::consts::SQRT_2, 5.0 * std::f64::consts::SQRT_2, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
        )
        .unwrap();
        assert!((arc.radius - 10.0).abs() < 1e-9, "radius {}", arc.radius);
        assert!(arc.center.dist(Vec3::ZERO) < 1e-9, "centre {:?}", arc.center);
        assert!((arc_sweep(&arc) - std::f64::consts::FRAC_PI_2).abs() < 1e-9, "sweep {}", arc_sweep(&arc));
        // A tilted plane: the same arc lifted onto a 45° plane keeps its radius and sweep.
        let n = std::f64::consts::FRAC_PI_4;
        let up = Vec3::new(0.0, n.det_sin(), n.det_cos());
        let right = Vec3::new(1.0, 0.0, 0.0);
        let at = |a: f64| up * (10.0 * a.det_sin()) + right * (10.0 * a.det_cos());
        let tilted = arc_from_3_points(at(0.0), at(std::f64::consts::FRAC_PI_4), at(std::f64::consts::FRAC_PI_2)).unwrap();
        assert!((tilted.radius - 10.0).abs() < 1e-9);
        assert!((arc_sweep(&tilted) - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        assert!(tilted.normal.dot(up.cross(right).normalized().unwrap()).abs() > 1.0 - 1e-9);
    }

    #[test]
    fn an_arc_refuses_degenerate_and_hostile_points() {
        // Collinear, coincident and out-of-range defining points never build an arc.
        assert!(arc_from_3_points(Vec3::ZERO, Vec3::X, Vec3::X * 2.0).is_none());
        assert!(arc_from_3_points(Vec3::ZERO, Vec3::ZERO, Vec3::Y).is_none());
        assert!(arc_from_3_points(Vec3::ZERO, Vec3::new(1e-12, 0.0, 0.0), Vec3::Y).is_none());
        let mut sk = Sketch::new();
        assert!(sk.add_drawn_arc_in(&[Vec3::ZERO, Vec3::X, Vec3::X * 2.0], WireSpace::World).is_err());
        assert!(sk.add_drawn_arc_in(&[Vec3::ZERO, Vec3::X], WireSpace::World).is_err());
        assert!(sk.add_drawn_arc_in(&[Vec3::ZERO, Vec3::new(1e100, 0.0, 0.0), Vec3::Y], WireSpace::World).is_err());
        assert!(sk.add_drawn_arc_in(&[Vec3::ZERO, Vec3::new(f64::NAN, 1.0, 0.0), Vec3::Y], WireSpace::World).is_err());
        assert!(sk.wires.is_empty());
    }

    #[test]
    fn an_arc_wire_stores_fit_points_samples_and_survives_a_round_trip() {
        let mut sk = Sketch::new();
        let id =
            sk.add_drawn_arc_in(&[Vec3::new(10.0, 0.0, 5.0), Vec3::new(0.0, 10.0, 5.0), Vec3::new(-10.0, 0.0, 5.0)], WireSpace::Component).unwrap();
        let w = sk.wires.iter().find(|w| w.id == id).unwrap();
        assert_eq!(w.fit.len(), 3);
        assert!(w.arc.is_some());
        assert!(w.pts.len() >= 3);
        assert_eq!(w.pts.first(), w.fit.first());
        assert_eq!(w.pts.last(), w.fit.get(2));
        // Every sample sits on the circle.
        let arc = w.arc.unwrap();
        assert!(w.pts.iter().all(|p| (arc.center.dist(*p) - arc.radius).abs() < 1e-6));
        sk.validate_wires().unwrap();
        let raw = serde_json::to_value(w).unwrap();
        assert_eq!(serde_json::from_value::<Wire>(raw).unwrap(), *w);
    }

    #[test]
    fn moving_an_arc_point_rebuilds_it_and_refuses_collinear() {
        let mut sk = Sketch::new();
        let id = sk.add_drawn_arc_in(&[Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(-10.0, 0.0, 0.0)], WireSpace::World).unwrap();
        // Pull the through point onto the chord: collinear, refused, and nothing changed.
        let before = sk.clone();
        assert!(sk.move_drawn_point(&id, 1, Vec3::ZERO).is_err());
        assert_eq!(sk, before);
        // Pull it off again: the arc follows and stays exact.
        sk.move_drawn_point(&id, 1, Vec3::new(0.0, 5.0, 0.0)).unwrap();
        let w = sk.wires.iter().find(|w| w.id == id).unwrap();
        assert_eq!(w.fit[1], Vec3::new(0.0, 5.0, 0.0));
        let arc = w.arc.unwrap();
        assert!(w.pts.iter().all(|p| (arc.center.dist(*p) - arc.radius).abs() < 1e-6));
        sk.validate_wires().unwrap();
    }

    /// Five control points off any one plane, for the control point spline tests.
    fn five() -> [Vec3; 5] {
        [Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 5.0), Vec3::new(30.0, 25.0, -10.0), Vec3::new(50.0, 0.0, 15.0), Vec3::new(60.0, -20.0, 40.0)]
    }

    #[test]
    fn a_control_spline_touches_only_its_end_control_points() {
        // Four control points of a cubic are one Bézier: its middle is (P0 + 3 P1 + 3 P2 + P3) / 8.
        let c = five();
        let pts = control_polyline(&c[..4], 3);
        assert_eq!(pts.len(), CONTROL_SPAN_SAMPLES + 1);
        assert_eq!((pts.first(), pts.last()), (c.first(), c.get(3)));
        let mid = (c[0] + c[1] * 3.0 + c[2] * 3.0 + c[3]) * 0.125;
        assert!(pts[CONTROL_SPAN_SAMPLES / 2].dist(mid) < 1e-12, "{:?} is not {mid:?}", pts[CONTROL_SPAN_SAMPLES / 2]);
        // The inner control points pull the curve; it does not pass through them.
        assert!(pts.iter().all(|p| p.dist(c[1]) > 1.0 && p.dist(c[2]) > 1.0));
        // Three control points of a cubic are a quadratic Bézier: its middle is (P0 + 2 P1 + P2) / 4.
        let quadratic = control_polyline(&c[..3], 3);
        assert_eq!(quadratic.len(), CONTROL_SPAN_SAMPLES + 1);
        assert!(quadratic[CONTROL_SPAN_SAMPLES / 2].dist((c[0] + c[1] * 2.0 + c[2]) * 0.25) < 1e-12);
    }

    #[test]
    fn a_control_spline_of_two_spans_joins_them_where_the_knot_says() {
        // Five control points of a cubic: knots 0 0 0 0 ½ 1 1 1 1. Inserting ½ twice more (or
        // the blossom f(½, ½, ½)) puts the joint of the two spans at (P1 + 2 P2 + P3) / 4.
        let c = five();
        let pts = control_polyline(&c, 3);
        assert_eq!(pts.len(), 2 * CONTROL_SPAN_SAMPLES + 1);
        assert_eq!((pts.first(), pts.last()), (c.first(), c.last()));
        let joint = (c[1] + c[2] * 2.0 + c[3]) * 0.25;
        assert!(pts[CONTROL_SPAN_SAMPLES].dist(joint) < 1e-12, "{:?} is not {joint:?}", pts[CONTROL_SPAN_SAMPLES]);
        let Some(WireCurve { curve: solidcraft_kernel::api::record::brep::Curve::Spline { knots, points }, interval }) = control_curve(&c, 3) else {
            panic!("a control spline is a record spline")
        };
        assert_eq!(knots, vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0]);
        assert_eq!(points, c.map(|p| [p.x, p.y, p.z]).to_vec());
        assert_eq!(interval, [0.0, 1.0]);
    }

    #[test]
    fn a_control_spline_in_a_plane_is_the_planar_control_spline() {
        // The same control points on the sketch plane, by the planar spline's own evaluation.
        let flat: Vec<Vec2> = (0..9).map(|i| Vec2::new(10.0 * f64::from(i), [0.0, 12.0, -7.0, 20.0, 3.0][i as usize % 5])).collect();
        let lifted: Vec<Vec3> = flat.iter().map(|p| Vec3::new(p.x, p.y, 4.0)).collect();
        for degree in [1u8, 2, 3, 5] {
            let pts = control_polyline(&lifted, degree);
            let planar = crate::curves::spline_polyline(&flat, true, degree);
            assert_eq!(pts.len(), planar.len(), "degree {degree}");
            for (p, q) in pts.iter().zip(&planar) {
                assert!(p.dist(Vec3::new(q.x, q.y, 4.0)) < 1e-11, "degree {degree}: {p:?} is not {q:?}");
            }
        }
    }

    #[test]
    fn a_control_wire_keeps_its_control_points_through_a_move_and_a_round_trip() {
        let mut sk = Sketch::new();
        let c = five();
        let id = sk.add_drawn_control_in(&c, 3, WireSpace::Component).unwrap();
        let w = sk.wires.iter().find(|w| w.id == id).unwrap().clone();
        assert_eq!(w.fit, c.to_vec());
        assert_eq!(w.control, Some(WireControl { degree: 3 }));
        assert_eq!(w.pts, control_polyline(&c, 3));
        assert!(w.arc.is_none() && w.control_curve().is_some());
        sk.validate_wires().unwrap();
        let raw = serde_json::to_value(&w).unwrap();
        assert_eq!(raw["control"], serde_json::json!({"degree": 3}));
        assert_eq!(serde_json::from_value::<Wire>(raw).unwrap(), w);
        // A fit-point curve saves no such field, and a design from before it reads as one.
        let fit = sk.add_drawn_wire_in(&c, WireSpace::Component).unwrap();
        let mut raw = serde_json::to_value(sk.wires.iter().find(|w| w.id == fit).unwrap()).unwrap();
        assert!(raw.get("control").is_none());
        raw.as_object_mut().unwrap().remove("arc");
        assert_eq!(serde_json::from_value::<Wire>(raw).unwrap().control, None);
        // Dragging a control point: the curve is still the spline over the control points, and
        // the fit-point curve that shares the place moves with it (curves drawn end to end).
        let to = Vec3::new(30.0, 40.0, 0.0);
        assert_eq!(sk.move_drawn_point(&id, 2, to).unwrap(), 2);
        let moved = sk.wires.iter().find(|w| w.id == id).unwrap();
        let mut want = c;
        want[2] = to;
        assert_eq!(moved.fit, want.to_vec());
        assert_eq!(moved.pts, control_polyline(&want, 3));
        assert_ne!(moved.pts, fit_polyline(&want));
        assert_eq!(moved.control, Some(WireControl { degree: 3 }));
        sk.validate_wires().unwrap();
    }

    #[test]
    fn a_control_spline_refuses_hostile_points_and_leaves_the_sketch_alone() {
        let mut sk = Sketch::new();
        let c = five();
        let before = sk.clone();
        // Two control points are a line; a degree of 0 or above the exact pieces' is no spline.
        assert!(sk.add_drawn_control_in(&c[..2], 3, WireSpace::World).is_err());
        assert!(sk.add_drawn_control_in(&c, 0, WireSpace::World).is_err());
        assert!(sk.add_drawn_control_in(&c, 10, WireSpace::World).is_err());
        assert!(sk.add_drawn_control_in(&[Vec3::X; 3], 3, WireSpace::World).is_err());
        assert!(sk.add_drawn_control_in(&[c[0], Vec3::new(f64::NAN, 0.0, 0.0), c[2]], 3, WireSpace::World).is_err());
        assert!(sk.add_drawn_control_in(&[c[0], Vec3::new(1e100, 0.0, 0.0), c[2]], 3, WireSpace::World).is_err());
        let many: Vec<Vec3> = (0..=MAX_FIT_POINTS).map(|i| Vec3::new(i as f64, 0.0, 0.0)).collect();
        assert!(sk.add_drawn_control_in(&many, 3, WireSpace::World).is_err());
        assert_eq!(sk, before);
        assert!(control_polyline(&[], 3).is_empty() && control_curve(&c[..1], 3).is_none() && control_curve(&c, 0).is_none());
        // A control point dragged onto its neighbour is refused, and nothing changed.
        let id = sk.add_drawn_control_in(&c, 3, WireSpace::World).unwrap();
        let before = sk.clone();
        assert!(sk.move_drawn_point(&id, 1, c[2]).is_err());
        assert_eq!(sk, before);
    }

    #[test]
    fn a_saved_control_spline_that_cannot_be_one_is_refused() {
        let mut sk = Sketch::new();
        sk.add_drawn_control_in(&five(), 3, WireSpace::World).unwrap();
        sk.validate_wires().unwrap();
        let broken = |change: &dyn Fn(&mut Wire)| {
            let mut bad = sk.clone();
            change(&mut bad.wires[0]);
            bad.validate_wires().is_err()
        };
        assert!(broken(&|w| w.control = Some(WireControl { degree: 0 })));
        assert!(broken(&|w| w.control = Some(WireControl { degree: 10 })));
        assert!(broken(&|w| w.fit.truncate(2)));
        assert!(broken(&|w| w.link = Some("j1".into())));
        assert!(broken(&|w| w.arc = arc_from_3_points(Vec3::X, Vec3::Y, Vec3::Z)));
        assert!(broken(&|w| w.exact = w.control_curve().into_iter().collect()));
    }

    #[test]
    fn a_saved_arc_that_lies_about_its_circle_is_refused() {
        let mut sk = Sketch::new();
        sk.add_drawn_arc_in(&[Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 10.0, 0.0), Vec3::new(-10.0, 0.0, 0.0)], WireSpace::World).unwrap();
        sk.wires[0].arc.as_mut().unwrap().radius = 1.0; // claims a circle its ends are not on
        assert!(sk.validate_wires().is_err());
    }
}
