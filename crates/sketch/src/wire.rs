//! 3D sketch curves (wires): polylines with explicit coordinates that a sketch carries besides its
//! planar geometry — included 3D edges, curves projected onto surfaces, intersection curves.
//! They are reference geometry: drawn and usable as paths, not part of profiles or the solver.

use cad_geom::det::DetMath;
use cad_values::{Plane, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use crate::link::{Link, LinkGeom, LinkKind, LinkSource};
use crate::model::{Result, Sketch, SketchError, in_range3, radius_in_range};
use crate::wire_blend::WireBlend;
use crate::wire_solve::{WireConstraint, WireConstraintKind, WirePoint};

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
                | LinkSource::WrappedOnFace { .. }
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
    /// A 3D blend curve's two curve ends and continuity (#34066): the blend is made again from
    /// them as they move ([`Sketch::follow_blends`]). Absent on every other curve, and on blends
    /// saved before it, which keep the shape they were made with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<WireBlend>,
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

/// The wire of before each wire to come is, by the sketch curves they are made of (`was` and `made`): the
/// ones of the same curves first, then those that share some. An outline of a text is never one of a
/// curve that has the outline's name for its id: how they run (`ran` and `runs`, where that is known)
/// tells them apart. None: a new one.
#[must_use]
pub fn kept_wires(was: &[Vec<String>], ran: &[crate::WrapRun], made: &[Vec<String>], runs: &[crate::WrapRun]) -> Vec<Option<usize>> {
    let of_text = |runs: &[crate::WrapRun], i: usize| runs.get(i).map(|run| run.along.is_empty());
    let alike = |i: usize, now: usize| of_text(ran, i).zip(of_text(runs, now)).is_none_or(|(then, now)| then == now);
    let mut kept = vec![None; made.len()];
    let mut taken = vec![false; was.len()];
    for whole in [true, false] {
        for (now, (slot, curves)) in kept.iter_mut().zip(made).enumerate().filter(|(_, (slot, _))| slot.is_none()) {
            let same = |then: &Vec<String>| if whole { then == curves } else { then.iter().any(|c| curves.contains(c)) };
            if let Some((i, (_, taken))) = was.iter().zip(&mut taken).enumerate().find(|(i, (then, taken))| !**taken && same(then) && alike(*i, now))
            {
                *taken = true;
                *slot = Some(i);
            }
        }
    }
    kept
}

/// Whether `id` has a character that references to a wire use, or that can't be typed in one.
fn unfit_for_wire(id: &str) -> bool {
    id.chars().any(|c| matches!(c, '.' | ':' | '@') || c.is_whitespace() || c.is_control())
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

    /// The ids the wires of link `id` keep when it is read again as `now`, one for each wire to
    /// come: in order, or for a wrapped sketch by the sketch curves each wire comes from, so an
    /// outline taken away leaves the others their ids. An outline drawn since then is named after the
    /// curve it starts from, so it is the same wire whatever is drawn after it, until the sketch
    /// is stored with its new ids; deleting that first curve before then renames it. Where another
    /// sketch is wrapped its curves are other curves, whatever their ids, and every wire is new. None:
    /// a new wire.
    pub fn kept_wire_ids(&self, id: &str, now: &LinkSource, count: usize) -> Vec<Option<String>> {
        let mut old: Vec<Option<String>> = self.link_wires(id).iter().map(|i| self.wires.get(*i).map(|w| w.id.clone())).collect();
        let (Some(LinkSource::WrappedOnFace { sketch: then, made: was, runs: ran, .. }), LinkSource::WrappedOnFace { sketch, made, runs, .. }) =
            (self.link(id).map(|l| &l.source), now)
        else {
            old.resize(count, None);
            return old;
        };
        let mut kept = vec![None; count];
        if then != sketch {
            return kept;
        }
        for (slot, i) in kept.iter_mut().zip(kept_wires(was, ran, made, runs)) {
            *slot = i.and_then(|i| old.get_mut(i)?.take());
        }
        let mut given: std::collections::HashSet<String> = kept.iter().flatten().cloned().collect();
        for (slot, curves) in kept.iter_mut().zip(made).filter(|(slot, _)| slot.is_none()) {
            // One that can't be a wire's, or that another wire has, is left out: it gets the next free id.
            let named = curves.first().map(|first| format!("{id}_{first}"));
            let free = |name: &String| name.len() <= MAX_WIRE_ID_BYTES && !unfit_for_wire(name) && !self.id_taken(name);
            *slot = named.filter(|name| free(name) && given.insert(name.clone()));
        }
        kept
    }

    /// The wires of link `id` read again, from `now`: they replace the ones it has, by
    /// [`Self::kept_wire_ids`] and with their exact curves `exact`, and `now` becomes the link's source
    /// if `store` says so. All of it or, refused, none: a wrap's source says which curves each wire
    /// comes from. Gives what [`Self::set_link_wires_as`] does.
    ///
    /// # Errors
    /// As [`Self::set_link_wires_as`], and where `exact` is not one list for each wire.
    pub fn reread_link_wires(
        &mut self,
        id: &str,
        now: &LinkSource,
        store: bool,
        wires: &[Vec<Vec3>],
        exact: &[Vec<WireCurve>],
    ) -> Result<Vec<String>> {
        if wires.len() != exact.len() {
            return Err(SketchError::Invalid(format!("link {id} has {} 3D curves, not {}", wires.len(), exact.len())));
        }
        let kept = self.kept_wire_ids(id, now, wires.len());
        let dropped = self.set_link_wires_as(id, wires, kept)?;
        self.set_link_wire_curves(id, exact)?;
        if store {
            self.set_link_source(id, now.clone());
        }
        Ok(dropped)
    }

    /// Replace a link's wires (ids are kept in order; extra wires get new ids). Gives what
    /// [`Self::set_link_wires_as`] does.
    pub fn set_link_wires(&mut self, id: &str, wires: &[Vec<Vec3>]) -> Result<Vec<String>> {
        let mut kept: Vec<Option<String>> = self.link_wires(id).iter().map(|i| self.wires.get(*i).map(|w| w.id.clone())).collect();
        kept.resize(wires.len(), None);
        self.set_link_wires_as(id, wires, kept)
    }

    /// Replace a link's wires, each with the id `kept` gives it ([`Self::kept_wire_ids`]), or a new
    /// one. The 3D constraints on a wire that is gone go with it, as they would name a curve the
    /// sketch no longer has; gives their ids. A refusal changes nothing.
    pub fn set_link_wires_as(&mut self, id: &str, wires: &[Vec<Vec3>], kept: Vec<Option<String>>) -> Result<Vec<String>> {
        if self.link(id).is_none() {
            return Err(SketchError::Unknown(id.into()));
        }
        let ws = clean_wires(wires)?;
        self.wire_budget(Some(id), ws.len(), ws.iter().map(Vec::len).sum())?;
        // A new id is none that is kept: the wires that keep theirs are still there to see.
        let ids = ws
            .iter()
            .zip(kept.into_iter().chain(std::iter::repeat(None)))
            .map(|(pts, kept)| kept.map_or_else(|| self.fresh(if pts.len() == 1 { "q" } else { "w" }), Ok))
            .collect::<Result<Vec<String>>>()?;
        let (old, others) = std::mem::take(&mut self.wires).into_iter().partition(|w| w.link.as_deref() == Some(id));
        self.wires = others;
        for (wid, pts) in ids.into_iter().zip(ws) {
            self.wires.push(Wire {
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
                blend: None,
            });
        }
        let now: std::collections::HashSet<&str> = self.wires.iter().map(|w| w.id.as_str()).collect();
        let gone: std::collections::HashSet<&str> = old.iter().map(|w: &Wire| w.id.as_str()).filter(|was| !now.contains(was)).collect();
        let on_gone = |c: &WireConstraint| c.kind.wires().iter().any(|wire| gone.contains(wire));
        let (dropped, left): (Vec<_>, Vec<_>) = std::mem::take(&mut self.wire_constraints).into_iter().partition(on_gone);
        self.wire_constraints = left;
        Ok(dropped.into_iter().map(|c| c.id).collect())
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
            if unfit_for_wire(id) {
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
        // A blend whose curve is gone stays where it is.
        for w in &mut self.wires {
            if w.blend.as_ref().is_some_and(|b| ids.contains(&b.a) || ids.contains(&b.b)) {
                w.blend = None;
            }
        }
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

    /// Sketch `sketch` wrapped on a face, one wire from each curve of `made`.
    fn wrap(sketch: u64, made: &[&str]) -> LinkSource {
        LinkSource::WrappedOnFace {
            sketch,
            curves: Vec::new(),
            body: "Bar".into(),
            at: Vec3::ZERO,
            place: Box::new(crate::WrapPlace {
                anchor: None,
                from: Vec2::ZERO,
                angle: 0.0,
                flip: false,
                sense: crate::WrapSense { up: Vec3::Z, side: crate::WrapSide::Front, inward: false },
            }),
            made: made.iter().map(|c| vec![(*c).to_string()]).collect(),
            runs: Vec::new(),
        }
    }

    /// A wrap's wires keep their ids by curve only while the same sketch is wrapped, and none gets a
    /// name longer than a saved wire's.
    #[test]
    fn a_wraps_wires_keep_their_ids_by_the_curves_of_one_sketch() {
        let long = "c".repeat(MAX_WIRE_ID_BYTES);
        let pts = [vec![Vec3::ZERO, Vec3::X], vec![Vec3::ZERO, Vec3::Y]];
        let mut sk = Sketch::new();
        let id = sk.add_link_with_wires(LinkKind::Include, wrap(1, &["c1", "c2"]), &[], &pts).unwrap();
        let was: Vec<Option<String>> = sk.wires.iter().map(|w| Some(w.id.clone())).collect();
        // The same sketch: `c2` keeps its wire, and `c3` is named after itself.
        let kept = sk.kept_wire_ids(&id, &wrap(1, &["c2", "c3"]), 2);
        assert_eq!(kept, [was[1].clone(), Some(format!("{id}_c3"))]);
        // Another sketch, whose `c2` is another curve: all new.
        assert_eq!(sk.kept_wire_ids(&id, &wrap(2, &["c2", "c3"]), 2), [None, None]);
        // Every curve drawn anew: none takes an old wire's id.
        let kept = sk.kept_wire_ids(&id, &wrap(1, &["c8", "c9"]), 2);
        assert_eq!(kept, [Some(format!("{id}_c8")), Some(format!("{id}_c9"))]);
        assert!(kept.iter().all(|now| !was.contains(now)));
        // A curve whose own id is as long as a wire's may be.
        let kept = sk.kept_wire_ids(&id, &wrap(1, &["c2", &long]), 2);
        assert_eq!(kept, [was[1].clone(), None]);
        sk.set_link_wires_as(&id, &pts, kept).unwrap();
        sk.validate_wires().unwrap();
        // One whose id would not read in `<wire>.start`.
        assert_eq!(sk.kept_wire_ids(&id, &wrap(1, &["c2", "a.b"]), 2)[1], None);
    }

    /// The first outline of text `j1` is called `j1_1`, and so may a curve be: they are two wires, and each
    /// stays the one it is.
    #[test]
    fn a_text_outline_and_a_curve_of_one_name_are_two_wires() {
        let runs = |source: LinkSource, texts: &[bool]| {
            let LinkSource::WrappedOnFace { sketch, curves, body, at, place, made, .. } = source else { panic!("a wrap") };
            let run =
                |(made, text): (&Vec<String>, &bool)| crate::WrapRun { along: if *text { Vec::new() } else { made.clone() }, ..Default::default() };
            let runs = made.iter().zip(texts).map(run).collect();
            LinkSource::WrappedOnFace { sketch, curves, body, at, place, made, runs }
        };
        let pts = |n: usize| -> Vec<Vec<Vec3>> { (0..n).map(|i| vec![Vec3::ZERO, Vec3::new(1.0, i as f64, 0.0)]).collect() };
        let none = |n: usize| vec![Vec::new(); n];
        let mut sk = Sketch::new();
        let id = sk.add_link_with_wires(LinkKind::Include, runs(wrap(1, &["c0"]), &[false]), &[], &pts(1)).unwrap();
        let now = runs(wrap(1, &["c0", "j1_1", "j1_1"]), &[false, true, false]);
        sk.reread_link_wires(&id, &now, true, &pts(3), &none(3)).unwrap();
        sk.validate_wires().unwrap();
        let ids: Vec<String> = sk.wires.iter().map(|w| w.id.clone()).collect();
        assert_eq!((ids.len(), &ids[1]), (3, &format!("{id}_j1_1")));
        // The text goes: the curve keeps its own wire.
        let left = runs(wrap(1, &["c0", "j1_1"]), &[false, false]);
        assert_eq!(sk.kept_wire_ids(&id, &left, 2), [Some(ids[0].clone()), Some(ids[2].clone())]);
        // Saved before it was known how they run, they are told by their order.
        sk.set_link_source(&id, wrap(1, &["c0", "j1_1", "j1_1"]));
        assert_eq!(sk.kept_wire_ids(&id, &now, 3), ids.into_iter().map(Some).collect::<Vec<_>>());
    }

    /// The way a wrap's 3D curve runs is told by the end that is left, whichever curve it is found from.
    #[test]
    fn a_wraps_wire_found_from_another_curve_keeps_its_ends() {
        let run = |along: &[&str], back: &[&str], closed: bool| crate::WrapRun {
            along: along.iter().map(ToString::to_string).collect(),
            back: back.iter().map(ToString::to_string).collect(),
            closed,
        };
        // c1 from A to B, c2 from C to B: from A to C. Without c1 it is found from C to B.
        let both = run(&["c1", "c2"], &["c2"], false);
        let left = run(&["c2"], &[], false);
        assert!(both.runs_against(&left) && !both.runs_against(&left.reversed()));
        assert_eq!(left.reversed(), run(&["c2"], &["c2"], false));
        // Without c2 it is found the way it ran, and with a curve drawn on at A too.
        assert!(!both.runs_against(&run(&["c1"], &[], false)));
        assert!(!both.runs_against(&run(&["c3", "c1", "c2"], &["c2"], false)));
        // The middle one of three goes and the others are joined end to end the other way: the start of a
        // is still an end, though c, which it is found from, runs as it did.
        let three = run(&["a", "b", "c"], &[], false);
        assert!(three.runs_against(&run(&["c", "e", "a"], &["a"], false)));
        // Both ends gone: the curve left says it.
        assert!(three.runs_against(&run(&["b"], &["b"], false)) && !three.runs_against(&run(&["b"], &[], false)));
        // A closed one that is opened: the point it started at is still its start.
        let round = run(&["a", "b", "c", "d"], &[], true);
        assert!(round.runs_against(&run(&["b", "c", "d"], &[], false)));
        assert!(!round.runs_against(&run(&["a", "b", "c"], &[], false)));
        assert!(round.runs_against(&run(&["d", "c", "b", "a"], &["a", "b", "c", "d"], true)));
        // It starts where it did, found from any of its curves; the first gone, where the last one ends,
        // whichever way that runs now; both gone, with the first left. An open one starts at its end.
        assert_eq!(round.starts_in(&run(&["c", "d", "a", "b"], &[], true)), 2);
        assert_eq!(round.starts_in(&round), 0);
        assert_eq!(round.starts_in(&run(&["c", "d", "e", "b"], &[], true)), 2);
        assert_eq!(round.starts_in(&run(&["b", "c", "e", "d"], &["d"], true)), 3);
        assert_eq!(round.starts_in(&run(&["e", "b", "c", "d"], &[], true)), 0);
        assert_eq!(round.starts_in(&run(&["e", "b", "c"], &[], true)), 1);
        assert_eq!(round.starts_in(&run(&["b", "a"], &[], false)), 0);
        assert_eq!(run(&[], &[], false).starts_in(&round), 0);
        // One made before it was saved, or a text's, keeps the way it is found.
        assert!(!run(&[], &[], false).runs_against(&left));
        // The sketch curve itself turned round: the wire stays.
        let mut turned = both.clone();
        assert!(turned.turn_curve("c2") && !turned.turn_curve("c9"));
        assert_eq!(turned, run(&["c1", "c2"], &[], false));
    }

    /// A wrap read again with one of its curves gone and another drawn: the gone wire's constraints go
    /// with it and are named, the others stay. Refused, it changes nothing, its source neither.
    #[test]
    fn a_retired_wire_takes_its_constraints_along() {
        let pts = [vec![Vec3::ZERO, Vec3::X], vec![Vec3::Z, Vec3::Y]];
        let mut sk = Sketch::new();
        let id = sk.add_link_with_wires(LinkKind::Include, wrap(1, &["c1", "c2"]), &[], &pts).unwrap();
        let was: Vec<String> = sk.wires.iter().map(|w| w.id.clone()).collect();
        let mut held = Vec::new();
        for (wire, start) in was.iter().zip([Vec3::ZERO, Vec3::Z]) {
            let drawn = sk.add_drawn_wire_in(&[start, start + Vec3::new(3.0, 3.0, 3.0)], WireSpace::Component).unwrap();
            let kind = WireConstraintKind::Coincident { a: WirePoint { wire: drawn, index: 0 }, b: WirePoint { wire: wire.clone(), index: 0 } };
            held.push(sk.add_wire_constraint(kind).unwrap());
        }
        let exact = [Vec::new(), Vec::new()];
        let before = sk.clone();
        let too_many = vec![pts[0].clone(); crate::link::MAX_LINK_ENTITIES + 1];
        assert!(sk.reread_link_wires(&id, &wrap(1, &["c2", "c3"]), true, &too_many, &vec![Vec::new(); too_many.len()]).is_err());
        assert!(sk.reread_link_wires(&id, &wrap(1, &["c2", "c3"]), true, &pts, &exact[..1]).is_err());
        assert_eq!(sk, before);

        assert_eq!(sk.reread_link_wires(&id, &wrap(1, &["c2", "c3"]), true, &pts, &exact).unwrap(), [held[0].clone()]);
        assert_eq!(sk.link(&id).unwrap().source, wrap(1, &["c2", "c3"]));
        assert_eq!(sk.wire_constraints.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), [held[1].clone()]);
        sk.validate_wire_constraints().unwrap();
        // Read without storing the source: the wires alone.
        assert!(sk.reread_link_wires(&id, &wrap(1, &["c2", "c3", "c4"]), false, &pts, &exact).unwrap().is_empty());
        assert_eq!(sk.link(&id).unwrap().source, wrap(1, &["c2", "c3"]));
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
