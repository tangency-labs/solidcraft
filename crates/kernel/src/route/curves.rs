//! The router's curves and fitting, as `solidcraft_kernel::curves`: free curves queried, fit and
//! control splines checked and fitted, pcurves evaluated, point lists matched. Each calls scx
//! (`scx_curve`, `scx_nurbs`, `scx_planar`) directly.

use solidcraft_math::det::DetMath as _;
use std::sync::Arc;

use scx_curve::{Curve, Curve2, Property, Zero};
use scx_num::budget::Budget;
use scx_num::domain::ParamDomain;
use scx_num::extent1d::Extent1d;
use scx_num::frame::{Frame, Sense};
use scx_num::units::{Length, Resolution};
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, UnitVec3, Vec3 as XVec3};
use scx_nurbs::{Approach, KnotVector, NurbsCurve};
use scx_planar::spline::Closure;
use solidcraft_values::{Plane, Seg2, Vec2, Vec3};

pub use scx_curve::cubic::{CubicPiece, CubicStanding};
pub use scx_curve::planar_closest::PlanarClosest;
pub use scx_curve::{Foot, RayNearest};
pub use scx_nurbs::fit::FitSplineBounds;
/// The round of the corner between two 3D lines: where the arc leaves each, its middle and the
/// length it takes off each; or why the lines have no corner to round.
pub use scx_planar::wire3d::{CornerRefusal, round_corner};
pub use solidcraft_kernel_api::curves::{CurveRefused, CurveSample};

/// Where two free curves cross ([`crossings`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    /// The first curve's parameter there.
    pub a: f64,
    /// The second curve's parameter there.
    pub b: f64,
    /// The first curve's point there.
    pub on_a: [f64; 3],
    /// The second curve's point there.
    pub on_b: [f64; 3],
}

/// Where a curve meets a plane ([`plane_section`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PlaneSection {
    /// The curve lies in the plane over the whole interval.
    InPlane,
    /// The curve meets the plane at isolated points and over parts of its interval, or misses it.
    Meets {
        /// The isolated intersections, in curve order and in the plane's coordinates.
        points: Vec<Vec2>,
        /// The parts of the curve lying in the plane, in curve order.
        in_plane: Vec<PlanePart>,
    },
}

/// A part of a curve lying in a plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanePart {
    /// The part's interval in the curve's parameter.
    pub interval: [f64; 2],
    /// The curve's points at the two ends of `interval`.
    pub ends: [Vec3; 2],
    /// Where the part touches the plane ([`touch`]). It need not be the middle: scx promises that the
    /// part is within its zone of the plane everywhere, not that it is all of the curve that is.
    pub touch: Vec3,
}

/// A planar B-spline (unweighted, in a plane), for repeated calls.
pub type Spline = NurbsCurve<2>;

/// scx's refusal, in its words.
fn refused(e: impl std::fmt::Display) -> CurveRefused {
    CurveRefused(e.to_string())
}

/// The work budget and stop of one scx call.
fn work() -> (crate::scx::WorkBudget, crate::scx::CallStop) {
    (crate::scx::budget(), crate::scx::call_stop())
}

/// How near two points are one point for a free curve's queries (mm): scx's default zone.
const ZONE: f64 = scx_num::consts::ZONE_DEFAULT;

fn p3(v: Vec3) -> Point3 {
    Point3::new(v.x, v.y, v.z)
}

fn x3(v: Vec3) -> XVec3 {
    XVec3::new(v.x, v.y, v.z)
}

fn v3(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn arr(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn p2(v: Vec2) -> Point2 {
    Point2::new(v.x, v.y)
}

/// `[a, b]` as an extent, refused unless finite and in order.
fn extent(i: [f64; 2]) -> Result<Extent1d, CurveRefused> {
    Extent1d::new(i[0], i[1]).ok_or_else(|| refused(format!("the interval [{}, {}] is not finite and in order", i[0], i[1])))
}

/// The curve's own range: a bounded domain, or one period of a closed one. `None` for an
/// unbounded curve (a line).
fn own_range(curve: &Curve) -> Option<Extent1d> {
    match curve.domain() {
        ParamDomain::Bounded(e) => Some(e),
        ParamDomain::Periodic { period, base, .. } => Extent1d::new(base, base + period),
        _ => None,
    }
}

/// `interval`, or the curve's own range.
fn range_of(curve: &Curve, interval: Option<[f64; 2]>) -> Result<Extent1d, CurveRefused> {
    match interval {
        Some(i) => extent(i),
        None => own_range(curve).ok_or_else(|| refused("a curve with no ends needs an interval")),
    }
}

/// The plane's normal.
fn normal(plane: &Plane) -> Result<UnitVec3, CurveRefused> {
    UnitVec3::checked(x3(plane.x).cross(x3(plane.y))).ok_or_else(|| refused("the plane has no normal"))
}

/// `q` in the plane's coordinates.
fn in_plane(plane: &Plane, q: Point3) -> Vec2 {
    let d = q - p3(plane.origin);
    Vec2::new(d.dot(x3(plane.x)), d.dot(x3(plane.y)))
}

/// Where `curve` over `over` lies in or crosses `plane`.
fn plane_zeros(curve: &Curve, over: Extent1d, plane: &Plane) -> Result<Vec<Zero>, CurveRefused> {
    let prop = Property::Plane { origin: p3(plane.origin), normal: normal(plane)? };
    let (mut budget, stop) = work();
    curve.property_zeros(over, prop, ZONE, &mut budget, &stop).map_err(refused)
}

/// Where each piece (a curve over its interval) crosses `plane`, in the plane's coordinates; a
/// point two pieces share is given once.
pub fn piece_plane_crossings(pieces: &[(&Curve, [f64; 2])], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused> {
    let mut out: Vec<Vec2> = Vec::new();
    for (curve, interval) in pieces {
        for p in plane_crossings(curve, *interval, plane)? {
            let seen = out.last().is_some_and(|q: &Vec2| (q.x - p.x).det_hypot(q.y - p.y) <= ZONE);
            if !seen {
                out.push(p);
            }
        }
    }
    Ok(out)
}

/// Where `curve` over `interval` meets `plane`: lying in it, or its isolated points and parts.
pub fn plane_section(curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<PlaneSection, CurveRefused> {
    let over = extent(interval)?;
    let zeros = plane_zeros(curve, over, plane)?;
    if let [Zero::Along(e)] = zeros[..]
        && e.min() <= over.min()
        && e.max() >= over.max()
    {
        return Ok(PlaneSection::InPlane);
    }
    let mut points = Vec::new();
    let mut parts = Vec::new();
    for z in zeros {
        match z {
            Zero::At(t) | Zero::Near(t) => points.push(in_plane(plane, curve.point(t))),
            Zero::Along(e) => parts.push(PlanePart {
                interval: [e.min(), e.max()],
                ends: [v3(curve.point(e.min())), v3(curve.point(e.max()))],
                touch: touch(curve, e, plane)?,
            }),
        }
    }
    Ok(PlaneSection::Meets { points, in_plane: parts })
}

/// Where `curve` over `part`, a stretch within the zone of `plane`, touches it: where it runs level
/// with the plane, else where it crosses it, else the nearer end of the stretch. Of several, the
/// nearest to the plane.
fn touch(curve: &Curve, part: Extent1d, plane: &Plane) -> Result<Vec3, CurveRefused> {
    use solidcraft_geom::prelude::*;
    /// How near level (the cosine to the normal) and how near the plane (mm) the place is found: on
    /// a circle of radius `r` the one leaves it `r * 1e-9` along the curve.
    const FINE: f64 = 1e-9;
    let normal = normal(plane)?;
    let origin = p3(plane.origin);
    let off = |t: f64| plane.height(v3(curve.point(t))).abs();
    let nearest = |places: Vec<f64>| places.into_iter().min_by(|a, b| off(*a).total_cmp(&off(*b)));
    for prop in [Property::Across(normal), Property::Plane { origin, normal }] {
        let (mut budget, stop) = work();
        let zeros = curve.property_zeros(part, prop, FINE, &mut budget, &stop).map_err(refused)?;
        if let Some(t) = nearest(zeros.iter().flat_map(|z| [z.start(), z.end()]).collect()) {
            return Ok(v3(curve.point(t)));
        }
    }
    let t = if off(part.max()) < off(part.min()) { part.max() } else { part.min() };
    Ok(v3(curve.point(t)))
}

/// The point of `curve` nearest `p` over its own range; `None` where the solve finds none.
/// `_tolerance` is scx's own: the foot is its solve's.
pub fn closest_point(curve: &Curve, p: [f64; 3], _tolerance: f64) -> Result<Option<Foot>, CurveRefused> {
    let (mut budget, stop) = work();
    let range = own_range(curve);
    let q = Point3::new(p[0], p[1], p[2]);
    match curve.invert_within(q, range.as_ref(), &mut budget, &stop) {
        Ok(inv) => Ok(Some(*inv.foot())),
        Err(e) => Err(refused(e)),
    }
}

/// The isolated points where `curve` over `interval` crosses `plane`, in the plane's
/// coordinates.
pub fn plane_crossings(curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused> {
    let zeros = plane_zeros(curve, extent(interval)?, plane)?;
    Ok(zeros
        .into_iter()
        .filter_map(|z| match z {
            Zero::At(t) | Zero::Near(t) => Some(in_plane(plane, curve.point(t))),
            Zero::Along(_) => None,
        })
        .collect())
}

/// The isolated points where `curve` over `interval` meets the plane through `origin` square to
/// `normal`: how far along the interval (0 to 1) and the point.
pub(crate) fn plane_parameters(curve: &Curve, interval: [f64; 2], origin: Vec3, normal: Vec3) -> Result<Vec<(f64, Vec3)>, CurveRefused> {
    let normal = UnitVec3::checked(x3(normal)).ok_or_else(|| refused("the plane has no normal"))?;
    let over = extent(interval)?;
    let (mut budget, stop) = work();
    let prop = Property::Plane { origin: p3(origin), normal };
    let zeros = curve.property_zeros(over, prop, ZONE, &mut budget, &stop).map_err(refused)?;
    let share = |t: f64| (t - over.min()) / over.length();
    Ok(zeros
        .into_iter()
        .filter_map(|z| match z {
            Zero::At(t) | Zero::Near(t) => Some((share(t), v3(curve.point(t)))),
            Zero::Along(_) => None,
        })
        .collect())
}

/// Where `a` and `b`, each over its own range, cross within `tolerance`: in space, or as seen
/// along the direction `along` (a meet reported at the middle of the parameters that hold it).
pub fn crossings(a: &Curve, b: &Curve, along: Option<[f64; 3]>, tolerance: f64) -> Result<Vec<Crossing>, CurveRefused> {
    let ra = own_range(a).ok_or_else(|| refused("a curve with no ends"))?;
    let rb = own_range(b).ok_or_else(|| refused("a curve with no ends"))?;
    if let Some(d) = along {
        let d = XVec3::new(d[0], d[1], d[2]).normalized().ok_or_else(|| refused("a view direction that is not one"))?;
        let res = Resolution::new(Length::from_mm(tolerance)).ok_or_else(|| refused("a tolerance that is not above 0"))?;
        let seen = crate::scx::with_cx(|cx| scx_hlr::crossings_along(a, ra, b, rb, d, res, cx)).map_err(refused)?;
        let middle = |t: [f64; 2]| 0.5 * (t[0] + t[1]);
        return Ok(seen.meets.into_iter().map(|m| Crossing { a: middle(m.a), b: middle(m.b), on_a: arr(m.on_a), on_b: arr(m.on_b) }).collect());
    }
    let (mut budget, stop) = work();
    let met = a.meetings(ra, b, rb, tolerance, &mut budget, &stop).map_err(refused)?;
    Ok(met
        .meets
        .into_iter()
        .filter_map(|m| match m {
            scx_curve::Meeting::Point { t: [s, t], .. } => Some(Crossing { a: s, b: t, on_a: arr(a.point(s)), on_b: arr(b.point(t)) }),
            scx_curve::Meeting::Overlap { .. } => None,
        })
        .collect())
}

/// `a` followed by `b` as one NURBS curve, their meeting ends within `tolerance`.
pub fn join_curves(a: &Curve, b: &Curve, tolerance: f64) -> Result<Curve, CurveRefused> {
    let form = |c: &Curve| -> Result<NurbsCurve<3>, CurveRefused> {
        let range = own_range(c).ok_or_else(|| refused("a curve with no ends"))?;
        c.nurbs_over(range).map_err(refused)
    };
    let joined = form(a)?.joined(&form(b)?, tolerance).map_err(refused)?;
    Ok(Curve::Nurbs(Arc::new(joined)))
}

/// The cubic Bézier through `points` as pieces a model keeps, each with its standing.
pub fn cubic_pieces(points: [[f64; 3]; 4]) -> Result<Vec<CubicPiece>, CurveRefused> {
    let (mut budget, stop) = work();
    let pts = points.map(|p| Point3::new(p[0], p[1], p[2]));
    scx_curve::cubic_pieces(pts, Resolution::DEFAULT, &mut budget, &stop).map_err(refused)
}

/// The circle from `points[0]` through `points[1]` to `points[2]`, its frame's x towards
/// `points[0]` and turning towards `points[1]`.
pub fn arc_through(points: [[f64; 3]; 3]) -> Result<Curve, CurveRefused> {
    let [s, t, e] = points.map(|p| Point3::new(p[0], p[1], p[2]));
    let (centre, radius) = scx_sketch::wire::arc_through(s, t, e).ok_or_else(|| refused("the three points lie on a line"))?;
    let z = (t - s).cross(e - s);
    let frame = Frame::new(centre, z, s - centre).ok_or_else(|| refused("the arc has no plane"))?;
    let circle = scx_curve::Circle::new(frame, Length::from_mm(radius), Sense::Forward).map_err(refused)?;
    Ok(Curve::Circle(circle))
}

/// The angle at which the circle `arc` (as [`arc_through`] makes it, `t = 0` at its first point)
/// reaches `end`, in `(0, 2π]`; `None` for a curve that is not a circle or a point at its centre.
pub fn arc_end(arc: &Curve, end: [f64; 3]) -> Option<f64> {
    let Curve::Circle(c) = arc else { return None };
    let f = c.frame();
    let d = Point3::new(end[0], end[1], end[2]) - f.origin();
    let (x, y) = (d.dot(f.x().as_vec()), d.dot(f.y().as_vec()) * c.sense().sign());
    if x == 0.0 && y == 0.0 {
        return None;
    }
    let t = y.det_atan2(x).rem_euclid(std::f64::consts::TAU);
    Some(if t == 0.0 { std::f64::consts::TAU } else { t })
}

/// The point of the arc of circle `arc` from angle 0 to `end` nearest the half-line from `origin`
/// along `direction`, within `tol`: its angle, point and distance. Only the arc is searched,
/// never the rest of its circle. `Err` names what scx refused.
pub fn arc_nearest_ray(arc: &Curve, end: f64, origin: [f64; 3], direction: [f64; 3], tol: f64) -> Result<(f64, [f64; 3], f64), String> {
    let over = Extent1d::new(0.0, end).ok_or("an arc with no extent")?;
    let o = Point3::new(origin[0], origin[1], origin[2]);
    let d = XVec3::new(direction[0], direction[1], direction[2]);
    let ray = scx_curve::Line::new(o, d).map_err(|e| format!("{e:?}"))?;
    let tol = if tol.is_finite() && tol > 0.0 { tol } else { ZONE };
    let (mut budget, stop) = work();
    let r = arc.nearest_to_ray(over, &ray, tol, &mut budget, &stop).map_err(|e| format!("{e:?}"))?;
    Ok((r.at, [r.point.x, r.point.y, r.point.z], r.distance))
}

/// The point of `curve` nearest the ray from `origin` along `direction`, within `tolerance`;
/// `None` for a curve with no ends.
pub fn closest_to_ray(curve: &Curve, origin: [f64; 3], direction: [f64; 3], tolerance: f64) -> Result<Option<RayNearest>, CurveRefused> {
    let Some(range) = own_range(curve) else { return Ok(None) };
    let ray =
        scx_curve::Line::new(Point3::new(origin[0], origin[1], origin[2]), XVec3::new(direction[0], direction[1], direction[2])).map_err(refused)?;
    let tol = if tolerance.is_finite() && tolerance > 0.0 { tolerance } else { ZONE };
    let (mut budget, stop) = work();
    curve.nearest_to_ray(range, &ray, tol, &mut budget, &stop).map(Some).map_err(refused)
}

/// The interval of an edge on its own curve. An scx curve has one parameter, so the interval
/// is the one given; `_nurbs` is not read. `None` for an interval that is not finite and in
/// order.
pub fn curve_interval(_curve: &Curve, _nurbs: Option<&Curve>, interval: [f64; 2]) -> Option<[f64; 2]> {
    Extent1d::new(interval[0], interval[1]).map(|e| [e.min(), e.max()])
}

/// The interval of `edge` of `body` on its curve; `None` for a collapsed or missing edge.
pub fn edge_curve_interval(body: &scx_brep::Brep, edge: scx_brep::EdgeId) -> Option<[f64; 2]> {
    match body.edge(edge)?.shape() {
        scx_brep::EdgeShape::Curve { interval, .. } => Some([interval.min(), interval.max()]),
        scx_brep::EdgeShape::Collapsed => None,
    }
}

/// The point of `curve` at parameter `t`. `None` where `t` is not finite or the curve does not
/// evaluate there.
pub fn curve_point(curve: &Curve, t: f64) -> Option<Vec3> {
    if !t.is_finite() {
        return None;
    }
    let p = curve.point(t);
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then(|| v3(p))
}

/// How much of a curve [`curve_at`] reads at a parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveOrder {
    /// The point only.
    Point,
    /// The point and the first derivative along the curve's own parameter.
    Velocity,
    /// The point, unit tangent and curvature vector ([`CurveAt::Jet`]); at a spline's knot, of
    /// the knot span that starts there.
    Jet,
    /// As [`CurveOrder::Jet`], but at a spline's knot of the knot span that ends there: the curve
    /// arriving at the parameter, for a piece of it that ends there.
    JetBelow,
}

/// A curve at one parameter ([`curve_at`]), as far as the [`CurveOrder`] asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CurveAt {
    /// The point.
    Point(Vec3),
    /// The point and the first derivative along the curve's parameter.
    Velocity {
        /// The point.
        point: Vec3,
        /// The first derivative.
        first: Vec3,
    },
    /// The curve's differential geometry.
    Jet {
        /// The point.
        point: Vec3,
        /// The unit tangent, along the curve's parameter.
        tangent: Vec3,
        /// The curvature vector `κ N`, 1/mm: towards the centre of curvature, its length the
        /// curvature; zero where the curve is straight.
        curvature: Vec3,
    },
}

impl CurveAt {
    /// The point, whatever the order.
    pub fn point(&self) -> Vec3 {
        match *self {
            CurveAt::Point(point) | CurveAt::Velocity { point, .. } | CurveAt::Jet { point, .. } => point,
        }
    }
}

/// `curve` at parameter `t`, as far as `order` asks (scx's [`Curve::jet`]). `None` where it has no
/// such value: `t` is not finite, or the tangent vanishes there.
///
/// # Errors
/// None: scx reads every curve it holds (the `Result` is main's signature).
pub fn curve_at(curve: &Curve, t: f64, order: CurveOrder) -> Result<Option<CurveAt>, CurveRefused> {
    let Some(point) = curve_point(curve, t) else { return Ok(None) };
    let out = |v: XVec3| Vec3::new(v.x, v.y, v.z);
    let side = if order == CurveOrder::JetBelow { Approach::Below } else { Approach::Above };
    let [d1, d2] = curve.jet::<2>(t, side).d;
    Ok(match order {
        CurveOrder::Point => Some(CurveAt::Point(point)),
        CurveOrder::Velocity => d1.is_finite().then(|| CurveAt::Velocity { point, first: out(d1) }),
        CurveOrder::Jet | CurveOrder::JetBelow => {
            let s2 = d1.dot(d1);
            if !s2.is_finite() || s2 <= 0.0 {
                return Ok(None);
            }
            // Of `d2`, the part square to the curve over the speed squared (as `scx_bodyq::edge_comb`).
            let curvature = d1.cross(d2).cross(d1) * (1.0 / (s2 * s2));
            curvature.is_finite().then(|| CurveAt::Jet { point, tangent: out(d1 * (1.0 / s2.sqrt())), curvature: out(curvature) })
        }
    })
}

/// How closely an arc length is bracketed (mm).
const LENGTH_WIDTH: f64 = 1e-9;

/// Arc length of `curve` over `interval` (or its own range when `None`), within scx's certified
/// bracket. Where the bracket is as narrow as asked ([`LENGTH_WIDTH`]) it is its middle. Where
/// scx returns it wider ([`scx_nurbs::length::Short`]: its pieces ran out, or rounding stops the
/// halving, as for an ellipse, whose bracket stays near 1e-7 wide), its middle can be that far
/// off. Then the length is integrated (Gauss–Legendre, [`gauss_length`]) on ever finer pieces
/// until two runs agree within [`LENGTH_WIDTH`], and taken when it lies inside the bracket;
/// otherwise the bracket's middle stands.
pub fn arc_length(curve: &Curve, interval: Option<[f64; 2]>) -> Result<f64, CurveRefused> {
    let range = range_of(curve, interval)?;
    let b = curve.length_bracket(range, LENGTH_WIDTH).map_err(refused)?;
    let middle = 0.5 * (b.lower + b.upper);
    if b.short.is_none() {
        return Ok(middle);
    }
    let within = |l: f64| l.is_finite() && b.lower <= l && l <= b.upper;
    let mut last = gauss_length(curve, range.min(), range.max(), 16);
    for pieces in [32, 64, 128, 256, 512] {
        let next = gauss_length(curve, range.min(), range.max(), pieces);
        if (next - last).abs() <= LENGTH_WIDTH && within(next) {
            return Ok(next);
        }
        last = next;
    }
    Ok(middle)
}

/// The length of `curve` from `a` to `b`: its speed integrated by the 8-point Gauss–Legendre
/// rule on `pieces` equal pieces, summed exactly ([`f64`] partial sums kept apart by piece).
fn gauss_length(curve: &Curve, a: f64, b: f64, pieces: u32) -> f64 {
    let step = (b - a) / f64::from(pieces);
    let half = 0.5 * step;
    let mut total = 0.0;
    let mut carry = 0.0;
    for k in 0..pieces {
        let mid = a + step * (f64::from(k) + 0.5);
        let piece: f64 = crate::point_path::GAUSS_8
            .iter()
            .map(|(x, w)| {
                let [d] = curve.jet::<1>(mid + half * x, Approach::Above).d;
                w * half * d.length()
            })
            .sum();
        // Kahan: many small pieces of a long curve.
        let y = piece - carry;
        let t = total + y;
        carry = (t - total) - y;
        total = t;
    }
    total
}

/// Sample `curve` over `interval` (or its own range when `None`) at `distance` arc length from
/// its start (or from its end when `from_end` is `true`).
pub fn point_at_arc_length(curve: &Curve, interval: Option<[f64; 2]>, from_end: bool, distance: f64) -> Result<CurveSample, CurveRefused> {
    use scx_nurbs::arc_length::AtLength;
    let over = range_of(curve, interval)?;
    let (start, length) = if from_end { (over.max(), -distance) } else { (over.min(), distance) };
    let (parameter, past_end) = match curve.parameter_at_length(over, start, length, LENGTH_WIDTH).map_err(refused)? {
        AtLength::Reached { param, .. } => (param, false),
        AtLength::PastEnd { param, .. } => (param, true),
    };
    let side = if from_end { Approach::Below } else { Approach::Above };
    let tangent = curve.tangent_dir(parameter, side).map(|u| [u.x, u.y, u.z]);
    Ok(CurveSample { parameter, point: arr(curve.point(parameter)), tangent, past_end })
}

/// `curve`'s arc length over `interval` (or its natural range when `None`) and the point halfway
/// along it, as [`arc_length`] and [`point_at_arc_length`] give them; `None` where either refuses,
/// the length is not finite and positive, or the point is not finite.
pub fn length_and_midpoint(curve: &Curve, interval: Option<[f64; 2]>) -> Option<(f64, [f64; 3])> {
    let length = arc_length(curve, interval).ok()?;
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let mid = point_at_arc_length(curve, interval, false, 0.5 * length).ok()?.point;
    mid.iter().all(|c| c.is_finite()).then_some((length, mid))
}

/// Exact length of the whole ellipse about `center` in the plane of unit `normal`, its major axis
/// running to `major_end` and its minor radius `minor_radius` ([`arc_length`] over a full turn of
/// scx's ellipse), so a caller measures one without naming the kernel's curve types.
pub fn ellipse_length_in_plane(center: [f64; 3], major_end: [f64; 3], normal: [f64; 3], minor_radius: f64) -> Result<f64, CurveRefused> {
    let ellipse = ellipse_in_plane(center, major_end, normal, minor_radius)?;
    arc_length(&ellipse, Some([0.0, std::f64::consts::TAU]))
}

/// The whole ellipse about `center` with its major axis to `major_end`, in the plane square to
/// `normal`, of minor radius `minor_radius` (`scx_curve::Ellipse` in that frame): the curve
/// [`ellipse_length_in_plane`] measures, for [`ellipse_closest`].
///
/// # Errors
/// A centre, normal or major axis that gives no frame; scx's refusal of the radii.
pub fn ellipse_in_plane(center: [f64; 3], major_end: [f64; 3], normal: [f64; 3], minor_radius: f64) -> Result<Curve, CurveRefused> {
    let c = Point3::new(center[0], center[1], center[2]);
    let major = Point3::new(major_end[0], major_end[1], major_end[2]) - c;
    let frame = Frame::new(c, XVec3::new(normal[0], normal[1], normal[2]), major)
        .ok_or_else(|| CurveRefused("the ellipse's centre, normal or major axis is not usable".into()))?;
    let ellipse = scx_curve::Ellipse::new(frame, Length::from_mm(major.length()), Length::from_mm(minor_radius), Sense::Forward).map_err(refused)?;
    Ok(Curve::Ellipse(ellipse))
}

/// What an ellipse is measured against ([`ellipse_closest`]).
#[derive(Clone, Debug, PartialEq)]
pub enum EllipseTarget {
    /// A point.
    Point {
        /// The point.
        point: [f64; 3],
    },
    /// The segment between two points.
    Segment {
        /// One end.
        start: [f64; 3],
        /// The other end.
        end: [f64; 3],
    },
    /// A circle (`angle` a full turn) or a circular arc: from `center + radius * start`,
    /// `angle` radians round `normal` by the right hand.
    Arc {
        /// Its centre.
        center: [f64; 3],
        /// The normal of its plane.
        normal: [f64; 3],
        /// The direction from the centre to its start, perpendicular to `normal`.
        start: [f64; 3],
        /// Its radius.
        radius: f64,
        /// How far round it runs, in radians, in `(0, 2π]`.
        angle: f64,
    },
    /// A plane that runs on for ever.
    Plane {
        /// A point on it.
        point: [f64; 3],
        /// Its normal.
        normal: [f64; 3],
    },
    /// Another whole ellipse (or circle).
    Ellipse {
        /// The ellipse.
        curve: Curve,
    },
}

/// The closest points of an ellipse, over a range of its parameter, and an [`EllipseTarget`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EllipseClosest {
    /// The ellipse's parameter at `on_ellipse` (radians), within the range asked.
    pub parameter: f64,
    /// The point on the ellipse.
    pub on_ellipse: [f64; 3],
    /// The point on the target.
    pub on_target: [f64; 3],
    /// The distance between the two.
    pub distance: f64,
    /// Whether the answer is proved closest.
    pub certified: bool,
    /// How much lower than `distance` the true closest distance could be.
    pub gap: f64,
}

/// The closest points of `ellipse` over `range` of its parameter and `target`, with whether they
/// are proved closest ([`EllipseClosest::certified`]) and how much lower the true distance could
/// be ([`EllipseClosest::gap`]).
///
/// # Errors
/// Unported: scx has no certified ellipse-to-target distance the adapter calls yet.
pub fn ellipse_closest(ellipse: &Curve, range: [f64; 2], target: &EllipseTarget) -> Result<EllipseClosest, CurveRefused> {
    let _ = (ellipse, range, target);
    Err(CurveRefused(
        crate::scx::gaps::unported(
            crate::scx::gaps::Gap::Helper,
            "the certified closest points of an ellipse and a point, line, arc, plane or ellipse",
        )
        .to_string(),
    ))
}

/// What a fit spline of cubic `pieces` certifies against the points `near` its fit points.
pub fn fit_spline_bounds(pieces: &[[[f64; 3]; 4]], near: &[(usize, [f64; 3])]) -> Result<FitSplineBounds, CurveRefused> {
    scx_nurbs::fit::fit_spline_bounds(pieces, near).map_err(refused)
}

fn closure(periodic: bool) -> Closure {
    if periodic { Closure::Closed } else { Closure::Open }
}

fn points2(p: &[Vec2]) -> Vec<Point2> {
    p.iter().map(|&q| p2(q)).collect()
}

/// Splines through `p` (closed when `periodic`), each at most `limit` points.
pub fn fit_splines(p: &[Vec2], periodic: bool, limit: usize) -> Result<Vec<Spline>, CurveRefused> {
    scx_planar::control_spline::fit_splines(&points2(p), closure(periodic), limit).map_err(refused)
}

/// The control spline of `points` with `degree`, `knots` (empty: clamped uniform) and
/// `weights` (empty: all one).
fn control_spline(points: &[Vec2], degree: usize, knots: &[f64], weights: &[f64]) -> Result<Spline, CurveRefused> {
    if knots.is_empty() {
        return scx_planar::control_spline::uniform_spline(&points2(points), degree).map_err(refused);
    }
    let kv = KnotVector::new(degree, knots.to_vec()).map_err(refused)?;
    let weights = (!weights.is_empty()).then(|| weights.to_vec());
    NurbsCurve::new(kv, points.iter().map(|q| [q.x, q.y]).collect(), weights).map_err(refused)
}

/// Whether `n` control points of `degree` with explicit clamped `knots` and positive `weights`
/// make a spline, at most `limit` points.
pub fn check_control(n: usize, degree: usize, knots: &[f64], weights: &[f64], limit: usize) -> Result<(), CurveRefused> {
    let spline = control_spline(&vec![Vec2::new(0.0, 0.0); n], degree, knots, weights)?;
    scx_planar::control_spline::check_control(&spline, limit).map_err(refused)
}

/// Control points with their weights as homogeneous points `[x w, y w, 0, w]`, normalised by the
/// largest weight without changing the curve.
pub fn homogeneous_controls(p: &[Vec2], weights: &[f64]) -> Result<Vec<[f64; 4]>, CurveRefused> {
    if (!weights.is_empty() && weights.len() != p.len())
        || p.iter().any(|q| !(q.x.is_finite() && q.y.is_finite()))
        || weights.iter().any(|w| !w.is_finite() || *w <= 0.0)
    {
        return Err(refused("invalid points or weights"));
    }
    let max = weights.iter().copied().reduce(f64::max).unwrap_or(1.0);
    Ok(p.iter()
        .enumerate()
        .map(|(i, q)| {
            let w = weights.get(i).copied().unwrap_or(1.0) / max;
            [q.x * w, q.y * w, 0.0, w]
        })
        .collect())
}

/// A spline's knots and weights for its reversed curve, its knot spacings kept exactly.
pub fn reversed_metadata(knots: &[f64], weights: &[f64]) -> (Vec<f64>, Vec<f64>) {
    (knots.iter().rev().map(|k| -k).collect(), weights.iter().rev().copied().collect())
}

/// The point or certified complete line a control spline's image is, to `roundoff`; `None`
/// for a planar curve.
pub fn linear_image(p: &[Vec2], degree: usize, knots: &[f64], weights: &[f64], roundoff: f64) -> Result<Option<[Vec2; 2]>, CurveRefused> {
    let spline = control_spline(p, degree, knots, weights)?;
    let image = scx_planar::control_spline::linear_image(&spline, roundoff).map_err(refused)?;
    Ok(image.map(|[a, b]| [Vec2::new(a.x, a.y), Vec2::new(b.x, b.y)]))
}

/// Whether `p` closes, with distinct samples and regular chords, as a cyclic fit needs: scx's
/// closed fit (`scx_planar::spline::fit_beziers`), which checks this first, run and its pieces
/// dropped. It also refuses a closed fit whose system is ill-conditioned.
pub fn check_periodic(p: &[Vec2]) -> Result<(), CurveRefused> {
    scx_planar::spline::fit_beziers(&points2(p), Closure::Closed).map(|_| ()).map_err(refused)
}

/// The cubic Bézier pieces of the spline through `p` (closed when `periodic`).
pub fn fit_beziers(p: &[Vec2], periodic: bool) -> Result<Vec<[Vec2; 4]>, CurveRefused> {
    let pieces = scx_planar::spline::fit_beziers(&points2(p), closure(periodic)).map_err(refused)?;
    Ok(pieces.into_iter().map(|piece| piece.map(|q| Vec2::new(q.x, q.y))).collect())
}

/// The natural fit's Hermite pieces through `p`: per span its start, end, and the derivatives
/// there in span-parameter units. Read off scx's open fit (`scx_planar::spline::fit_beziers`),
/// whose Bézier pieces are `[a, a + t0 / 3, b - t1 / 3, b]`: the derivatives come back to within
/// a rounding of scx's own.
pub fn natural_spans(p: &[Vec2]) -> Result<Vec<(Vec2, Vec2, Vec2, Vec2)>, CurveRefused> {
    let pieces = scx_planar::spline::fit_beziers(&points2(p), Closure::Open).map_err(refused)?;
    let v = |q: Point2| Vec2::new(q.x, q.y);
    Ok(pieces
        .into_iter()
        .map(|[a, c1, c2, b]| {
            let t0 = Vec2::new(3.0 * (c1.x - a.x), 3.0 * (c1.y - a.y));
            let t1 = Vec2::new(3.0 * (b.x - c2.x), 3.0 * (b.y - c2.y));
            (v(a), v(b), t0, t1)
        })
        .collect())
}

/// Exact closest point on a non-rational planar B-spline, with its active basis and unit left
/// normal; `None` for rational splines or invalid inputs.
#[must_use]
pub fn bspline_closest(ctrl: &[Vec2], degree: u8, periodic: bool, knots: Option<&[f64]>, weights: Option<&[f64]>, q: Vec2) -> Option<PlanarClosest> {
    use scx_curve::planar_closest::SplineKnots;
    let knots = match (knots, periodic) {
        (Some(k), _) => SplineKnots::Given(k),
        (None, true) => SplineKnots::ClosedUniform,
        (None, false) => SplineKnots::OpenUniform,
    };
    let pts: Vec<[f64; 2]> = ctrl.iter().map(|c| [c.x, c.y]).collect();
    let (mut budget, stop) = work();
    scx_curve::planar_closest::bspline_closest(&pts, usize::from(degree), knots, weights, [q.x, q.y], &mut budget, &stop).ok()
}

/// Sketch segment `seg` as scx's planar segment, in its own coordinates; `None` for a segment
/// scx does not read (a zero or non-finite arc, a conic weight it refuses).
pub(crate) fn planar_segment(seg: &Seg2) -> Option<scx_planar::Segment> {
    use scx_planar::Segment;
    let sense = |ccw: bool| if ccw { Sense::Forward } else { Sense::Reversed };
    Some(match *seg {
        Seg2::Line { a, b } => Segment::line(p2(a), p2(b)),
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.is_finite() && sweep != 0.0) {
                return None;
            }
            let at = |a: f64| Point2::new(center.x + radius * a.det_cos(), center.y + radius * a.det_sin());
            if (sweep.abs() - std::f64::consts::TAU).abs() <= 1e-9 {
                let seam = scx_num::vector2d::Vec2::new(start.det_cos(), start.det_sin()).normalized()?;
                Segment::circle_from(p2(center), radius, seam, sense(sweep > 0.0))
            } else {
                Segment::arc(p2(center), at(start), at(start + sweep), sense(sweep > 0.0))
            }
        }
        Seg2::Cubic { p0, p1, p2: c2, p3: c3 } => Segment::cubic(p2(p0), p2(p1), p2(c2), p2(c3)),
        Seg2::Conic { a, apex, b, w } => Segment::conic(p2(a), p2(apex), p2(b), w)?,
        Seg2::Bezier { n, p } => crate::scx::ops::bezier(n, &p, p2).ok()?,
    })
}

/// Where two planar pieces meet ([`planar_meets`]): each piece's own parameter there (the one
/// `Seg2Geom::point_at` reads: a line's or a Bézier's, an arc's fraction of its sweep) and the
/// point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanarMeet {
    /// The first piece's parameter.
    pub a: f64,
    /// The second piece's parameter.
    pub b: f64,
    /// The point, on the first piece.
    pub at: Vec2,
}

/// Every meet of two planar pieces, and whether they share a stretch ([`planar_meets`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanarMeets {
    /// The isolated meets: crossings, touches and shared ends.
    pub meets: Vec<PlanarMeet>,
    /// Whether the pieces run together somewhere (no meet is given for that stretch).
    pub overlap: bool,
}

/// One part of a piece as scx's exact crossing reads it, and how its parameter maps back.
enum CrossPart {
    /// The piece itself, parameter for parameter.
    Whole(scx_planar::Curve2),
    /// Part `k` of `n` equal parts of an arc, as its conic.
    ArcPart { curve: scx_planar::Curve2, k: usize, n: usize, centre: Vec2, start: f64, step: f64 },
    /// A cubic, crossed against another cubic as a curve in space.
    Cubic([Vec2; 4]),
}

fn cross_parts(seg: &Seg2) -> Option<Vec<CrossPart>> {
    use scx_planar::Curve2 as C;
    Some(match *seg {
        Seg2::Line { a, b } => vec![CrossPart::Whole(C::Line { start: p2(a), end: p2(b) })],
        Seg2::Cubic { p0, p1, p2: c2, p3 } => vec![CrossPart::Cubic([p0, p1, c2, p3])],
        Seg2::Conic { a, apex, b, w } => vec![CrossPart::Whole(C::Conic { start: p2(a), apex: p2(apex), end: p2(b), weight: w })],
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.is_finite() && sweep != 0.0) {
                return None;
            }
            // Parts of at most a quarter turn, each the conic of weight cos(h) on its half-angle h.
            let n = ((sweep.abs() / std::f64::consts::FRAC_PI_2).ceil() as usize).max(1);
            let step = sweep / n as f64;
            let h = 0.5 * step;
            let at = |a: f64| Point2::new(center.x + radius * a.det_cos(), center.y + radius * a.det_sin());
            (0..n)
                .map(|k| {
                    let a0 = start + step * k as f64;
                    let mid = a0 + h;
                    let reach = radius / h.det_cos();
                    let apex = Point2::new(center.x + reach * mid.det_cos(), center.y + reach * mid.det_sin());
                    let curve = C::Conic { start: at(a0), apex, end: at(a0 + step), weight: h.abs().det_cos() };
                    CrossPart::ArcPart { curve, k, n, centre: center, start, step }
                })
                .collect()
        }
        Seg2::Bezier { .. } => return None,
    })
}

impl CrossPart {
    fn planar(&self) -> scx_planar::Curve2 {
        match self {
            CrossPart::Whole(c) | CrossPart::ArcPart { curve: c, .. } => c.clone(),
            CrossPart::Cubic(p) => scx_planar::Curve2::Bezier { points: p.iter().map(|q| p2(*q)).collect(), weights: vec![1.0; 4] },
        }
    }

    /// The piece's parameter at this part's parameter `t`, where the point `at` is.
    fn piece_param(&self, t: f64, at: Vec2) -> f64 {
        match *self {
            CrossPart::Whole(_) | CrossPart::Cubic(_) => t.clamp(0.0, 1.0),
            CrossPart::ArcPart { k, n, centre, start, step, .. } => {
                // The angle from the part's start to the point, read in the arc's sense.
                let a0 = start + step * k as f64;
                let u = Vec2::new(a0.det_cos(), a0.det_sin());
                let d = at - centre;
                let turned = (u.x * d.y - u.y * d.x).det_atan2(u.x * d.x + u.y * d.y);
                ((k as f64 + (turned / step).clamp(0.0, 1.0)) / n as f64).clamp(0.0, 1.0)
            }
        }
    }
}

/// The cubic as a curve in space, on `[0, 1]`.
fn cubic_curve(p: &[Vec2; 4]) -> Result<Curve, CurveRefused> {
    let knots = KnotVector::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).map_err(refused)?;
    let points = p.iter().map(|q| [q.x, q.y, 0.0]).collect();
    Ok(Curve::Nurbs(Arc::new(NurbsCurve::new(knots, points, None).map_err(refused)?)))
}

/// Every meet of the planar pieces `a` and `b` on their bounded ranges, and whether they share a
/// stretch, from scx's exact crossings (`scx_planar::crossings`: lines, conic and circular arcs,
/// and Béziers against any of those and each other, certified; scx CBX1, PF4894). Two cubics on
/// one line, which those leave pending (`Pending::BezierPair`), meet where scx's curve meetings
/// say (`Curve::meetings`, within the zone). A meet that is a cluster is given at the middle of
/// the parameters holding it.
pub fn planar_meets(a: &Seg2, b: &Seg2) -> Result<PlanarMeets, CurveRefused> {
    if let Some(found) = arcs_of_one_circle(a, b) {
        return Ok(found);
    }
    let (pa, pb) =
        (cross_parts(a).ok_or_else(|| refused("a piece scx does not cross"))?, cross_parts(b).ok_or_else(|| refused("a piece scx does not cross"))?);
    let res = Resolution::DEFAULT;
    let (mut budget, stop) = work();
    let mut out = PlanarMeets::default();
    let middle = |t: [f64; 2]| 0.5 * (t[0] + t[1]);
    for x in &pa {
        for y in &pb {
            let found = match scx_planar::crossings(&x.planar(), &y.planar(), res, &mut budget, &stop) {
                Ok(found) => found,
                // Two cubics lying on one line, which scx's certified crossings leave pending
                // (`Pending::BezierPair`): they meet where scx's curve meetings say.
                Err(scx_planar::CrossError::Pending(scx_planar::Pending::BezierPair)) => {
                    let (CrossPart::Cubic(p), CrossPart::Cubic(q)) = (x, y) else {
                        return Err(refused("scx's crossings left a pair pending that is not two cubics"));
                    };
                    cubics_on_one_line(p, q, &mut out, &mut budget, &stop)?;
                    continue;
                }
                Err(e) => return Err(refused(e)),
            };
            out.overlap |= !found.overlaps.is_empty();
            for m in found.meets {
                let at = Vec2::new(m.at.x, m.at.y);
                out.meets.push(PlanarMeet { a: x.piece_param(middle(m.a), at), b: y.piece_param(middle(m.b), at), at });
            }
        }
    }
    Ok(out)
}

/// Two cubics on one line, which scx's certified crossings leave pending: where scx's curve
/// meetings say they meet (`Curve::meetings`, within the zone), and whether they share a stretch.
fn cubics_on_one_line(
    p: &[Vec2; 4],
    q: &[Vec2; 4],
    out: &mut PlanarMeets,
    budget: &mut crate::scx::WorkBudget,
    stop: &crate::scx::CallStop,
) -> Result<(), CurveRefused> {
    let (cp, cq) = (cubic_curve(p)?, cubic_curve(q)?);
    let unit = extent([0.0, 1.0])?;
    let met = cp.meetings(unit, &cq, unit, ZONE, budget, stop).map_err(refused)?;
    for m in met.meets {
        match m {
            scx_curve::Meeting::Point { t: [s, t], .. } => {
                let at = cp.point(s);
                out.meets.push(PlanarMeet { a: s.clamp(0.0, 1.0), b: t.clamp(0.0, 1.0), at: Vec2::new(at.x, at.y) });
            }
            scx_curve::Meeting::Overlap { .. } => out.overlap = true,
        }
    }
    Ok(())
}

/// Two arcs of one circle (centres and radii within the zone), which an implicit crossing cannot
/// part (each lies on the other's conic): they meet where an end of one lies on the other, and
/// share a stretch where the middle of either lies on the other. `None` for any other pair.
fn arcs_of_one_circle(a: &Seg2, b: &Seg2) -> Option<PlanarMeets> {
    let (Seg2::Arc { center: ca, radius: ra, start: sa, sweep: wa }, Seg2::Arc { center: cb, radius: rb, start: sb, sweep: wb }) = (*a, *b) else {
        return None;
    };
    if (ca.x - cb.x).det_hypot(ca.y - cb.y) > ZONE || (ra - rb).abs() > ZONE {
        return None;
    }
    // The fraction of an arc's sweep at angle `t`, if the angle is on it (within the zone's angle).
    let on = |start: f64, sweep: f64, radius: f64, t: f64| -> Option<f64> {
        let slack = ZONE / radius.max(ZONE);
        let along = if sweep > 0.0 { (t - start).rem_euclid(std::f64::consts::TAU) } else { (start - t).rem_euclid(std::f64::consts::TAU) };
        let along = if along > std::f64::consts::TAU - slack { along - std::f64::consts::TAU } else { along };
        (along >= -slack && along <= sweep.abs() + slack).then(|| (along / sweep.abs()).clamp(0.0, 1.0))
    };
    let overlap =
        on(sb, wb, rb, sa + 0.5 * wa).is_some_and(|f| f > 0.0 && f < 1.0) || on(sa, wa, ra, sb + 0.5 * wb).is_some_and(|f| f > 0.0 && f < 1.0);
    let mut out = PlanarMeets { meets: Vec::new(), overlap };
    let point = |t: f64| Vec2::new(ca.x + ra * t.det_cos(), ca.y + ra * t.det_sin());
    for (ta, angle) in [(0.0, sa), (1.0, sa + wa)] {
        if let Some(tb) = on(sb, wb, rb, angle) {
            out.meets.push(PlanarMeet { a: ta, b: tb, at: point(angle) });
        }
    }
    for (tb, angle) in [(0.0, sb), (1.0, sb + wb)] {
        if let Some(ta) = on(sa, wa, ra, angle) {
            out.meets.push(PlanarMeet { a: ta, b: tb, at: point(angle) });
        }
    }
    Some(out)
}

/// How many times the closed loops `segs` (pieces end to end, in any number of loops) wind about
/// `p` counter-clockwise, by scx's winding number; `None` where it is not decided (`p` within
/// the resolution of a piece) or a piece is one scx does not read.
pub fn planar_winding(segs: &[Seg2], p: Vec2) -> Option<i64> {
    let segments: Option<Vec<scx_planar::Segment>> = segs.iter().map(planar_segment).collect();
    scx_planar::loop_winding(&segments?, p2(p))
}

/// Exact squared distance from `q` to the axis-aligned box of `seg`'s control points (a lower
/// bound on its squared distance from `seg`); 0 for a segment scx does not read.
#[must_use]
pub fn seg_ctrl_aabb_dist2(seg: &Seg2, q: Vec2) -> f64 {
    planar_segment(seg).map_or(0.0, |s| scx_planar::segment_control_box_dist2(&s, p2(q)))
}

/// Whether `new` are `old` in order, each within `within`, spending at most `work` steps. False
/// includes an ambiguous match and exhausted work; it never means the two are equal.
pub fn ordered_nearby_points(old: &[Vec2], new: &[Vec2], within: f64, work: usize) -> Result<bool, CurveRefused> {
    use scx_planar::point_identity::{Identity, PointIdentityError};
    let mut budget = Budget::new(u64::try_from(work).unwrap_or(u64::MAX));
    match scx_planar::point_identity::ordered_nearby_points(&points2(old), &points2(new), within, &mut budget) {
        Ok(found) => Ok(found == Identity::Same),
        Err(PointIdentityError::Exhausted { .. }) => Ok(false),
        Err(e) => Err(refused(e)),
    }
}

/// The point of pcurve `c` at `t`; `None` outside its domain or not finite.
pub fn pcurve_eval(c: &Curve2, t: f64) -> Option<[f64; 2]> {
    if !t.is_finite() {
        return None;
    }
    if let ParamDomain::Bounded(e) = c.domain()
        && !(e.min() <= t && t <= e.max())
    {
        return None;
    }
    let p = c.point(t);
    (p.x.is_finite() && p.y.is_finite()).then_some([p.x, p.y])
}

/// Sketch segment `seg` placed in space on `plane` (sketch x, y and zero) as an scx curve, a
/// line or free-form piece over `[0, 1]`, an arc as its circle; `None` for a zero-sweep arc, a
/// conic whose weight is not finite and positive, or a Bézier of a degree scx does not hold.
///
/// # Errors
/// scx's refusal of the placed curve, in its words.
pub fn seg_curve(seg: &Seg2, plane: &Plane) -> Result<Option<Curve>, CurveRefused> {
    let at = |q: Vec2| plane.origin + plane.x * q.x + plane.y * q.y;
    let place = |q: Vec2| {
        let w = at(q);
        [w.x, w.y, w.z]
    };
    let bezier = |pts: Vec<[f64; 3]>, weights: Option<Vec<f64>>| -> Result<Option<Curve>, CurveRefused> {
        let d = pts.len().saturating_sub(1);
        let mut knots = vec![0.0; d + 1];
        knots.extend(std::iter::repeat_n(1.0, d + 1));
        let kv = KnotVector::new(d, knots).map_err(refused)?;
        Ok(Some(Curve::Nurbs(Arc::new(NurbsCurve::new(kv, pts, weights).map_err(refused)?))))
    };
    match *seg {
        Seg2::Line { a, b } => Ok(Some(Curve::Line(scx_curve::Line::through(p3(at(a)), p3(at(b))).map_err(refused)?))),
        Seg2::Arc { center, radius, start, sweep } => {
            if sweep == 0.0 || !sweep.is_finite() {
                return Ok(None);
            }
            let z = x3(plane.x).cross(x3(plane.y));
            let z = if sweep > 0.0 { z } else { -z };
            let x = plane.x * start.det_cos() + plane.y * start.det_sin();
            let frame = Frame::new(p3(at(center)), z, x3(x)).ok_or_else(|| refused("the arc's plane has no frame"))?;
            Ok(Some(Curve::Circle(scx_curve::Circle::new(frame, Length::from_mm(radius), Sense::Forward).map_err(refused)?)))
        }
        Seg2::Cubic { p0, p1, p2: c2, p3: c3 } => bezier(vec![place(p0), place(p1), place(c2), place(c3)], None),
        Seg2::Conic { a, apex, b, w } => {
            if !(w.is_finite() && w > 0.0) {
                return Ok(None);
            }
            bezier(vec![place(a), place(apex), place(b)], Some(vec![1.0, w, 1.0]))
        }
        Seg2::Bezier { n, p } => {
            if n == 0 || usize::from(n) >= p.len() {
                return Ok(None);
            }
            bezier(p.iter().take(usize::from(n) + 1).map(|&q| place(q)).collect(), None)
        }
    }
}

/// The highest degree scx holds a spline of.
#[must_use]
pub fn spline_max_degree() -> usize {
    scx_nurbs::MAX_DEGREE
}

/// The planar spline of `degree`, `knots` and `control` points; scx's own checks only.
///
/// # Errors
/// scx's refusal of the degree, knots or points.
pub fn spline(degree: usize, knots: &[f64], control: &[[f64; 2]]) -> Result<Spline, CurveRefused> {
    let (knots, control) = without_surplus_end_knots(degree, knots, control);
    let kv = KnotVector::new(degree, knots.to_vec()).map_err(refused)?;
    NurbsCurve::new(kv, control.to_vec(), None).map_err(refused)
}

/// `knots` and `control` without the end knots that stand more than `degree + 1` times (a curve
/// clamped over ends already repeated), each with the control point whose basis function is zero
/// on the whole range: the same curve, evaluated from the same knot values, which scx's knot
/// vector takes (it refuses an end multiplicity past `degree + 1`; the pin's checked none).
fn without_surplus_end_knots<'a>(degree: usize, mut knots: &'a [f64], mut control: &'a [[f64; 2]]) -> (&'a [f64], &'a [[f64; 2]]) {
    // Each drop keeps `knots.len() == control.len() + degree + 1` and at least degree + 1 points;
    // inputs of other lengths go to scx as given, to be refused there.
    if knots.len() != control.len() + degree + 1 {
        return (knots, control);
    }
    while control.len() > degree + 1 && knots.len() > degree + 2 && knots.get(degree + 1) == knots.get(degree) {
        knots = knots.get(1..).unwrap_or(knots);
        control = control.get(1..).unwrap_or(control);
    }
    while control.len() > degree + 1 && knots.len() > degree + 2 {
        let n = knots.len();
        if knots.get(n - degree - 2) != knots.get(n - degree - 1) {
            break;
        }
        knots = knots.get(..n - 1).unwrap_or(knots);
        control = control.get(..control.len() - 1).unwrap_or(control);
    }
    (knots, control)
}

/// Planar Bézier `pieces` of one degree, each starting where the one before ends, joined into
/// one spline (each piece over the knot width that keeps the speed through its joint, as the
/// pin's `sweep::join_profile_pieces`: `scx_make::loft::joined_pieces`; the same curve) with the
/// joints it does not need taken out, each point within `tolerance` of where it was
/// (`scx_nurbs::NurbsCurve::without_smooth_joints`).
///
/// # Errors
/// No pieces, pieces of different degrees, and scx's refusal of the spline or the tolerance.
pub fn join_bezier_pieces(pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Result<Spline, CurveRefused> {
    let Some(first) = pieces.first() else { return Err(refused("no pieces to join")) };
    let degree = first.len().saturating_sub(1);
    if degree == 0 || pieces.iter().any(|p| p.len() != degree + 1) {
        return Err(refused("the pieces are not all Bézier spans of one degree"));
    }
    // Each piece over the width that keeps the speed through its joint (the pin's
    // `sweep::join_profile_pieces`, scx `loft::joined_pieces`), so a smooth joint comes out.
    let unit = KnotVector::new(degree, [vec![0.0; degree + 1], vec![1.0; degree + 1]].concat()).map_err(refused)?;
    let placed = pieces
        .iter()
        .map(|p| NurbsCurve::new(unit.clone(), p.iter().map(|q| [q[0], q[1], 0.0]).collect(), None).map_err(refused))
        .collect::<Result<Vec<NurbsCurve<3>>, _>>()?;
    let joined = scx_make::loft::joined_pieces(&placed, tolerance).map_err(refused)?;
    let flat = spline(degree, joined.knots(), &joined.points().iter().map(|q| [q[0], q[1]]).collect::<Vec<_>>())?;
    flat.without_smooth_joints(tolerance).map(|r| r.curve).map_err(refused)
}

/// Loose planar Bézier `pieces` of one degree sorted into the chains that run on smoothly
/// (`scx_nurbs::bezier_chain::chains`: ends within `tolerance`, tangents within about a
/// microradian, never round a corner), each chain joined as [`join_bezier_pieces`] joins it.
/// Each chain is its pieces in order, each with whether it runs backwards, and its curve.
#[must_use]
pub fn join_bezier_chains(pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Vec<(Vec<(usize, bool)>, Result<Spline, CurveRefused>)> {
    scx_nurbs::bezier_chain::chains(pieces, tolerance)
        .into_iter()
        .map(|chain| {
            let run: Vec<Vec<[f64; 2]>> = chain
                .iter()
                .filter_map(|m| pieces.get(m.piece).map(|p| if m.backwards { p.iter().rev().copied().collect() } else { p.clone() }))
                .collect();
            let curve = join_bezier_pieces(&run, tolerance);
            (chain.into_iter().map(|m| (m.piece, m.backwards)).collect(), curve)
        })
        .collect()
}

/// The spline's degree.
#[must_use]
pub fn spline_degree(s: &Spline) -> usize {
    s.degree()
}

/// The spline's knots.
#[must_use]
pub fn spline_knots(s: &Spline) -> Vec<f64> {
    s.knots().to_vec()
}

/// The spline's control points.
#[must_use]
pub fn spline_control(s: &Spline) -> Vec<[f64; 2]> {
    s.points().to_vec()
}

fn side(from_left: bool) -> Approach {
    if from_left { Approach::Above } else { Approach::Below }
}

/// The spline's point at `u` (`from_left`: at a knot, the span that starts there rather than the
/// one that ends there).
///
/// # Errors
/// scx's refusal: `u` not finite.
pub fn spline_point(s: &Spline, u: f64, from_left: bool) -> Result<[f64; 2], CurveRefused> {
    s.point(u, side(from_left)).map_err(refused)
}

/// The derivatives of the spline at `u`, orders 0 (the point) to `order`.
///
/// # Errors
/// scx's refusal: `u` not finite, or an order past its largest.
pub fn spline_derivatives(s: &Spline, u: f64, order: usize, from_left: bool) -> Result<Vec<[f64; 2]>, CurveRefused> {
    let a = side(from_left);
    let all: Vec<[f64; 2]> = match order {
        0 => s.derivs::<1>(u, a).map(|d| d.to_vec()),
        1 => s.derivs::<2>(u, a).map(|d| d.to_vec()),
        2 => s.derivs::<3>(u, a).map(|d| d.to_vec()),
        3 => s.derivs::<4>(u, a).map(|d| d.to_vec()),
        4 => s.derivs::<5>(u, a).map(|d| d.to_vec()),
        _ => s.derivs::<{ scx_nurbs::MAX_ORDER + 1 }>(u, a).map(|d| d.to_vec()),
    }
    .map_err(refused)?;
    if order >= all.len() {
        return Err(refused(format!("a derivative of order {order} is past the largest, {}", all.len() - 1)));
    }
    Ok(all.into_iter().take(order + 1).collect())
}

/// The knot span of `degree` that `knots` hold `u` in (the end spans for a parameter at or past an
/// end); `None` where the knots are not a knot vector or too few for the degree.
#[must_use]
pub fn knot_span(degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<usize> {
    KnotVector::new(degree, knots.to_vec()).ok()?.span(u, side(from_left)).ok()
}

/// The knot span of `u` and the `degree + 1` basis functions not zero on it; `None` where scx
/// refuses.
#[must_use]
pub fn basis_functions(degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<(usize, Vec<f64>)> {
    let b = KnotVector::new(degree, knots.to_vec()).ok()?.basis(u, side(from_left)).ok()?;
    Some((b.span(), b.values().to_vec()))
}

/// How far apart two splines of the same domain are at the same parameter, at most: a certified
/// bound, every rounding counted.
///
/// # Errors
/// scx's refusal: different domains, a bound past the floating range.
pub fn spline_distance_bound(a: &Spline, b: &Spline) -> Result<f64, CurveRefused> {
    scx_nurbs::deviation::distance(a, b).map_err(refused)
}

/// The spline's polynomial pieces between knots, each a Bezier spline, in order.
///
/// # Errors
/// scx's refusal of a split.
pub fn spline_bezier_pieces(s: &Spline) -> Result<Vec<Spline>, CurveRefused> {
    let d = s.domain();
    let cuts: Vec<f64> = s.knots().iter().copied().filter(|&k| k > d.min() && k < d.max()).fold(Vec::new(), |mut v, k| {
        if v.last() != Some(&k) {
            v.push(k);
        }
        v
    });
    let mut rest = s.clamped().map_err(refused)?;
    let mut out = Vec::with_capacity(cuts.len() + 1);
    for u in cuts {
        let (a, b) = rest.split(u).map_err(refused)?;
        out.push(a);
        rest = b;
    }
    out.push(rest);
    Ok(out)
}

/// The spline over `range` only, each end held `degree + 1` times by the knots.
///
/// # Errors
/// scx's refusal of the bounds.
pub fn spline_clamped(s: &Spline, range: [f64; 2]) -> Result<Spline, CurveRefused> {
    s.trimmed(extent(range)?).map_err(refused)
}

/// The spline cut at `u` into the part before and the part after.
///
/// # Errors
/// scx's refusal of `u`.
pub fn spline_split(s: &Spline, u: f64) -> Result<(Spline, Spline), CurveRefused> {
    s.split(u).map_err(refused)
}

/// The spline reduced by one degree, whatever it moves; `None` where scx gives none.
#[must_use]
pub fn spline_degree_reduced(s: &Spline) -> Option<Spline> {
    s.reduce_degree_once(f64::MAX).ok().flatten().map(|r| r.curve)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_line_runs_between_its_ends() {
        let seg = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(3.0, 4.0) };
        let c = seg_curve(&seg, &Plane::XY).unwrap().unwrap();
        let end = curve_point(&c, 1.0).unwrap();
        assert!((end.x - 3.0).abs() < 1e-12 && (end.y - 4.0).abs() < 1e-12);
        let zero = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 2.0, start: 0.0, sweep: 0.0 };
        assert_eq!(seg_curve(&zero, &Plane::XY), Ok(None));
    }

    /// A circle of radius 30 in a plane that touches it at angle 0, over turns that start at, before
    /// and past that place: the stretch scx gives there lies on one side of it or on both, and the
    /// touch is the place itself each time.
    #[test]
    fn a_circle_touches_a_plane_at_one_place_wherever_its_turn_starts() {
        use solidcraft_geom::prelude::*;
        let circle = seg_curve(&Seg2::Arc { center: Vec2::ZERO, radius: 30.0, start: 0.0, sweep: 1.0 }, &Plane::XY).unwrap().unwrap();
        let wall = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        for from in [0.0, -std::f64::consts::PI, 1.0, -0.0004] {
            let PlaneSection::Meets { points, in_plane } = plane_section(&circle, [from, from + std::f64::consts::TAU], &wall).unwrap() else {
                panic!("from {from}: in the plane")
            };
            assert!(points.len() + in_plane.len() > 0, "from {from}: missed");
            for part in &in_plane {
                assert!((part.touch - Vec3::new(30.0, 0.0, 0.0)).len() < 1e-6, "from {from}: {part:?}");
            }
        }
    }

    #[test]
    fn a_cubic_spline_evaluates_and_splits() {
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let control = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]];
        let s = spline(3, &knots, &control).unwrap();
        assert_eq!(spline_derivatives(&s, 0.5, 1, true).unwrap(), vec![[2.0, 1.5], [4.5, 0.0]]);
        assert_eq!((spline_degree(&s), spline_knots(&s), spline_control(&s)), (3, knots.to_vec(), control.to_vec()));
        let uniform: Vec<f64> = (0..10).map(f64::from).collect();
        assert_eq!(knot_span(3, &uniform, 4.0, true), Some(4));
        assert_eq!(knot_span(3, &uniform, 4.0, false), Some(3));
        let (a, b) = spline_split(&s, 0.5).unwrap();
        assert_eq!(spline_bezier_pieces(&a).unwrap().len(), 1);
        assert_eq!(spline_point(&b, 0.75, true).unwrap(), spline_point(&s, 0.75, true).unwrap());
        assert!(spline_distance_bound(&s, &s).unwrap() < 1e-9);
        assert_eq!(spline_degree(&spline_degree_reduced(&s).unwrap()), 2);
    }

    #[test]
    fn an_arc_through_three_points_has_their_length() {
        let arc = arc_through([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]).unwrap();
        let len = arc_length(&arc, Some([0.0, std::f64::consts::PI])).unwrap();
        assert!((len - std::f64::consts::PI).abs() < 1e-9, "{len}");
        let near = closest_point(&arc, [0.0, 2.0, 0.0], 1e-9).unwrap().unwrap();
        assert!((near.distance - 1.0).abs() < 1e-9);
    }

    /// The unit half circle at its top: the point, its tangent along the turn, and its curvature
    /// vector of length 1 back towards the centre.
    #[test]
    fn a_curve_at_a_parameter_gives_its_tangent_and_curvature() {
        let arc = arc_through([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]]).unwrap();
        for order in [CurveOrder::Jet, CurveOrder::JetBelow] {
            let Some(CurveAt::Jet { point, tangent, curvature }) = curve_at(&arc, std::f64::consts::FRAC_PI_2, order).unwrap() else {
                panic!("{order:?}: no jet")
            };
            for (got, want) in [(point, [0.0, 1.0, 0.0]), (tangent, [-1.0, 0.0, 0.0]), (curvature, [0.0, -1.0, 0.0])] {
                assert!((got.x - want[0]).abs() < 1e-9 && (got.y - want[1]).abs() < 1e-9 && (got.z - want[2]).abs() < 1e-9, "{order:?}: {got:?}");
            }
        }
        assert_eq!(curve_at(&arc, f64::NAN, CurveOrder::Point).unwrap(), None);
    }
}

/// `curve` with the joints it runs through smoothly taken out, each point within `tolerance` of
/// where it was (`scx_nurbs::NurbsCurve::without_smooth_joints`): the same curve on fewer control
/// points. Refused for a curve that is not a clamped NURBS curve.
pub fn without_smooth_joints(curve: &Curve, tolerance: f64) -> Result<Curve, CurveRefused> {
    match curve {
        Curve::Nurbs(c) => c.without_smooth_joints(tolerance).map(|r| Curve::Nurbs(Arc::new(r.curve))).map_err(refused),
        _ => Err(refused("only a NURBS curve has joints to take out")),
    }
}

/// The elliptical arc a rational quadratic conic runs on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EllipseArc {
    /// The centre.
    pub center: Vec2,
    /// The major semi-axis, as a vector from the centre.
    pub major: Vec2,
    /// The minor semi-axis's length over the major's.
    pub ratio: f64,
    /// The starting parameter in radians.
    pub start: f64,
    /// The ending parameter in radians, keeping the direction.
    pub end: f64,
}

/// The elliptical arc the rational quadratic conic from `a` over `apex` to `b` with apex weight
/// `w` runs on (`scx_planar::conic_ellipse`), or `None` for a conic that is not an ellipse's arc
/// or whose ellipse is not read within rounding.
pub fn conic_ellipse_arc(a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<EllipseArc> {
    let p = |v: Vec2| Point2::new(v.x, v.y);
    let e = scx_planar::conic_ellipse(p(a), p(apex), p(b), w)?;
    Some(EllipseArc { center: Vec2::new(e.centre.x, e.centre.y), major: Vec2::new(e.major.x, e.major.y), ratio: e.ratio, start: e.start, end: e.end })
}
