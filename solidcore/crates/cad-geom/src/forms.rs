//! The exact NURBS forms of analytic curves and surfaces (lines, circles, ellipses, cylinders,
//! cones, spheres, tori and placed revolutions), built the way SMLib holds its own, so that a
//! circle and every face it bounds share one parameterisation and their pcurves are exact by
//! construction (docs/native-brep.md, "Surfaces"). On plain numbers: a frame is its origin and
//! its x and y axes ([`Axes`]), a form its knots and homogeneous control points. The kernel
//! interface's `forms` reads the record's curves and surfaces into these and back.
//!
//! Angles are on rational quadratic quarter arcs laid on their frame's quarter grid: quarter `q`
//! runs from `q·π/2` to `(q+1)·π/2` from the frame's x axis, and the form parameter of an angle
//! `θ` in it is `q + u`, `u` the arc's own parameter (closed form, [`quarter_u`]). Every form on one
//! frame therefore has the same parameter at the same angle, whatever quarters it spans: a circle
//! edge's form and its cylinder's form agree along it, so its pcurve is a straight line in (u, v).
//! A form spans the quarters its interval needs (at most five for one turn), so an arc across the
//! frame's x axis has a form like any other. A curve's form of five is cut to its interval's ends
//! ([`cut_to`]): whole, it would run a quarter past one turn. A face of five would cover part of
//! its surface twice: its frame is turned about its axis first ([`turned`], [`turn_quarters`]),
//! so that it starts on a quarter line and its form spans four; a torus face's tube likewise
//! starts from its tube start ([`tube_start_turned`], [`tube_quarters`]).
//!
//! The quarter grid ([`quarter_of`], [`quarters`], [`params`], [`arcs`], [`arcs_between`]) is
//! public so that a kernel builds its own forms (a face that winds round its axis more than a
//! turn, say) on the same arcs, not on a copy of them.
//!
//! A circle or ellipse is the arcs (an ellipse scaled by its radii, which keeps it exact: its
//! parameter is the eccentric angle). A cylinder or cone is the arcs times a degree-1 line along the
//! axis; a sphere the arcs times arcs of latitude (from `−π/2` to `π/2`); a torus the arcs times
//! the arcs of its tube. A line is the degree-1 B-spline on its own parameter.
//!
//! Moved from SolidCraft's kernel services (`brep::form`) operation for operation: dot, cross and
//! length are [`crate::vector`]'s and normalizing is [`UnitVec3::new`]'s, which SolidCraft's tests
//! pin bit for bit to the maths the forms were written on.

use crate::UnitVec3;
use crate::det;
use cad_values::Vec3;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_8, PI, TAU};

/// A frame: its origin, its x axis and its y axis (z = x × y), not necessarily of unit length.
pub type Axes = [[f64; 3]; 3];

/// A rational B-spline curve: its knots and its homogeneous control points `[wx, wy, wz, w]`.
#[derive(Clone, Debug, PartialEq)]
pub struct RationalCurve {
    /// The knot vector.
    pub knots: Vec<f64>,
    /// The control points, each multiplied by its weight, and the weight.
    pub homogeneous: Vec<[f64; 4]>,
}

/// A rational B-spline surface: its knots in u and v and its homogeneous control net (rows along
/// u, each row's points along v).
#[derive(Clone, Debug, PartialEq)]
pub struct RationalSurface {
    /// The knot vector in u.
    pub u_knots: Vec<f64>,
    /// The knot vector in v.
    pub v_knots: Vec<f64>,
    /// The control net, each point multiplied by its weight, and the weight.
    pub homogeneous: Vec<Vec<[f64; 4]>>,
}

/// A surface round an axis, on its frame ([`Axes`], z the axis): its angle about the axis is
/// its first parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Round {
    /// A cylinder of `radius`; its second parameter the height along the axis.
    Cylinder {
        /// The radius.
        radius: f64,
    },
    /// A cone, `radius_at_origin` at the frame's origin, opening by `half_angle`; its second
    /// parameter the height along the axis.
    Cone {
        /// The radius at the frame's origin.
        radius_at_origin: f64,
        /// The angle between the axis and a line of the cone.
        half_angle: f64,
    },
    /// A sphere of `radius`; its second parameter the latitude.
    Sphere {
        /// The radius.
        radius: f64,
    },
    /// A torus; its second parameter the angle round its tube from `tube_start`.
    Torus {
        /// The radius of the ring the tube's centre runs on.
        major_radius: f64,
        /// The tube's radius.
        minor_radius: f64,
        /// The tube angle the tube's parameter starts from.
        tube_start: f64,
    },
}

/// The vector maths these forms take, on this crate's: the same operations, in the same order, as
/// the maths they were written on (`dot` and `len2` sum x, y, z in that order, `len` is the square
/// root of that sum, `normalized` divides by it above `1e-9`), so every form is bit-identical to
/// the one built before the move.
trait VecMaths {
    fn dot(self, o: Vec3) -> f64;
    fn cross(self, o: Vec3) -> Vec3;
    fn len(self) -> f64;
    fn normalized(self) -> Option<Vec3>;
}

impl VecMaths for Vec3 {
    fn dot(self, o: Vec3) -> f64 {
        crate::vector::dot(self.into(), o.into())
    }
    fn cross(self, o: Vec3) -> Vec3 {
        crate::vector::cross(self.into(), o.into()).into()
    }
    fn len(self) -> f64 {
        crate::vector::length(self.into())
    }
    fn normalized(self) -> Option<Vec3> {
        UnitVec3::new(self).map(UnitVec3::vec)
    }
}

/// Rounding room on an angle at a quarter's end.
const SLACK: f64 = 1e-12;

/// The pole tolerance of the B-spline curve check's test 15 (mm): a tenth of the zone tolerance
/// `SM_ZONE_TOL_3D` (1e-5 mm), computed as the check computes it. A span of a curve's form whose
/// control points all lie within it of the span's first is a pole inside the curve, which the
/// check reports ([`turn_quarters`]).
pub const POLE: f64 = 1.0e-5 / 10.0;

/// The quarter arc's parameter `u` in `[0, 1]` at angle `ψ` in `[0, π/2]` from its start: the
/// arc with ends `±π/4` from its bisector and middle weight `cos π/4` has
/// `tan((ψ − π/4)/2) = tan(π/8)(2u − 1)`.
fn quarter_u(psi: f64) -> f64 {
    0.5 * (1.0 + det::tan(0.5 * psi - FRAC_PI_8) / det::tan(FRAC_PI_8))
}

fn quarter_psi(u: f64) -> f64 {
    2.0 * (det::atan((2.0 * u - 1.0) * det::tan(FRAC_PI_8)) + FRAC_PI_8)
}

/// The quarter an angle lies in (an angle on a quarter's end lies in the one after it).
#[must_use]
pub fn quarter_of(theta: f64) -> f64 {
    (theta / FRAC_PI_2 + SLACK).floor()
}

/// The form parameter of angle `theta`: its quarter plus the arc's parameter there.
#[must_use]
pub fn param(theta: f64) -> f64 {
    let q = quarter_of(theta);
    q + quarter_u((theta - q * FRAC_PI_2).clamp(0.0, FRAC_PI_2))
}

/// The angle at form parameter `s`.
#[must_use]
pub fn angle(s: f64) -> f64 {
    let q = s.floor();
    q * FRAC_PI_2 + quarter_psi(s - q)
}

/// The most of its own width an interval may lose, or gain, at an end put on a quarter's end
/// ([`quarters`]): a face at least ten reaches wide has the whole reach.
const SNAPPED_SHARE: f64 = 0.1;

/// The quarters an angle interval needs: the first one and how many. An end within `reach` (an
/// angle) of a quarter's end is on it: a face whose boundary lies within its tolerance of a
/// quarter's end needs no part of the quarter past it. That is an allowance for how the boundary
/// was made, not for the face itself: an end is on the line only where that moves it by at most
/// [`SNAPPED_SHARE`] of the interval, so a face as narrow as its tolerance keeps the quarters it
/// lies in (with both its ends on one line none of it would be left). `None` for an interval that
/// is not finite, not increasing or more than one turn.
#[must_use]
pub fn quarters([a0, a1]: [f64; 2], reach: f64) -> Option<(f64, usize)> {
    if !(a0.is_finite() && a1.is_finite() && a1 > a0 && a1 - a0 <= TAU * (1.0 + 1e-9)) {
        return None;
    }
    let reach = reach.min(SNAPPED_SHARE * (a1 - a0));
    let (a0, a1) = (on_quarter_line(a0, reach), on_quarter_line(a1, reach));
    let q0 = quarter_of(a0);
    let q1 = (a1 / FRAC_PI_2 - SLACK).ceil();
    let n = (q1 - q0).max(1.0) as usize;
    (n <= 5).then_some((q0, n))
}

/// An angle within `reach` of a quarter's end, on it; another as it is.
#[must_use]
pub fn on_quarter_line(a: f64, reach: f64) -> f64 {
    let end = (a / FRAC_PI_2).round() * FRAC_PI_2;
    if (a - end).abs() <= reach { end } else { a }
}

/// A face's quarters along an angle direction and its domain there: a whole turn is exactly
/// four quarters from the one it starts in (the form closes on itself, so it is periodic and the
/// face's seam uses lie a period apart), a start within `reach` of a quarter's end starting on
/// it (a seam a rounding short of the quarter line its frame puts it on would otherwise start
/// the form a quarter early, and the seam's second use would lie a quarter past its end);
/// anything less the quarters it needs ([`quarters`], ends within `reach` of a quarter's end on
/// it).
fn face_quarters(a: [f64; 2], reach: f64) -> Option<((f64, usize), [f64; 2])> {
    if a[1] - a[0] >= TAU * (1.0 - 1e-9) {
        let q0 = quarter_of(on_quarter_line(a[0], reach));
        return Some(((q0, 4), [q0, q0 + 4.0]));
    }
    let grid = quarters(a, reach)?;
    Some((grid, params(a, grid)))
}

/// The form parameters of an angle interval on the quarters `quarters` chose for it (its ends kept
/// on them: an end within rounding past a quarter's end stays in that quarter).
#[must_use]
pub fn params([a0, a1]: [f64; 2], (q0, n): (f64, usize)) -> [f64; 2] {
    let end = q0 + n as f64;
    if q0.is_nan() || end.is_nan() || q0 > end {
        return [f64::NAN, f64::NAN];
    }
    [param(a0).clamp(q0, end), param(a1).clamp(q0, end)]
}

/// Knots and control points of arcs on the unit circle's plane: each point as `(cos, sin)`
/// factors with its weight.
pub type Arcs = (Vec<f64>, Vec<([f64; 2], f64)>);

/// Equal arcs from angle `a0` to `a1` (less than a turn), as few as keep each within a quarter:
/// their knot vector (0 at `a0`, one more at each arc's end) and control points (as
/// [`arcs`]). A form on them is not on the quarter grid: for a face whose angle range needs the
/// four quarters of a turn (or five) without being a turn, which on the grid would be a form that
/// closes on itself (or overlaps itself) around a face that does not.
#[must_use]
pub fn arcs_between(a0: f64, a1: f64) -> Option<Arcs> {
    let span = a1 - a0;
    if !(a0.is_finite() && span > 0.0 && span < TAU) {
        return None;
    }
    let n = ((span / FRAC_PI_2) - 1e-9).ceil().max(1.0) as usize;
    let phi = span / n as f64;
    let w = det::cos(0.5 * phi);
    let at = |a: f64| [det::cos(a), det::sin(a)];
    let mut pts = Vec::with_capacity(2 * n + 1);
    let mut knots = vec![0.0; 3];
    for k in 0..n {
        let start = a0 + phi * k as f64;
        if k == 0 {
            pts.push((at(start), 1.0));
        }
        let mid = at(start + 0.5 * phi);
        pts.push(([mid[0] / w, mid[1] / w], w));
        pts.push((at(start + phi), 1.0));
        let end = (k + 1) as f64;
        knots.extend(if k + 1 < n {
            vec![end; 2]
        } else {
            vec![end; 3]
        });
    }
    Some((knots, pts))
}

/// The arcs of a face's angle range `a` and its domain on them: the quarter grid's
/// ([`face_quarters`]), or with `own` and a range short of a turn, arcs of its own from its start
/// ([`arcs_between`], the domain all of them).
fn face_arcs(a: [f64; 2], reach: f64, own: bool) -> Option<(Arcs, [f64; 2])> {
    if own && a[1] - a[0] < TAU * (1.0 - 1e-9) {
        // Past each end by `reach` (while that stays short of a turn): the face's boundary, which
        // lies off the surface by as much, then stays on the form.
        let pad = reach
            .max(0.0)
            .min(0.25 * (TAU * (1.0 - 1e-9) - (a[1] - a[0])));
        let (a0, a1) = (a[0] - pad, a[1] + pad);
        let made = arcs_between(a0, a1)?;
        let n = made.0.last().copied()?;
        let phi = (a1 - a0) / n;
        // The form parameter at angle `t`: its arc, plus the arc's own parameter there (as
        // `quarter_u`, for an arc of `phi`).
        let at = |t: f64| {
            let k = ((t - a0) / phi).floor().clamp(0.0, n - 1.0);
            let psi = (t - a0 - k * phi).clamp(0.0, phi);
            k + 0.5 * (1.0 + det::tan(0.5 * psi - 0.25 * phi) / det::tan(0.25 * phi))
        };
        return Some((made, [at(a[0]), at(a[1])]));
    }
    let (grid, d) = face_quarters(a, reach)?;
    Some((arcs(grid.0, grid.1), d))
}

/// Quarter arcs from quarter `q0`, `n` of them: their knot vector (in form parameter) and their
/// control points (as `(cos, sin)` factors on the unit circle's plane) with weights.
#[must_use]
pub fn arcs(q0: f64, n: usize) -> Arcs {
    let at = |a: f64| [det::cos(a), det::sin(a)];
    let mut pts = Vec::with_capacity(2 * n + 1);
    let mut knots = vec![q0; 3];
    for k in 0..n {
        let q = q0 + k as f64;
        let (p, r) = (at(q * FRAC_PI_2), at((q + 1.0) * FRAC_PI_2));
        if k == 0 {
            pts.push((p, 1.0));
        }
        pts.push(([p[0] + r[0], p[1] + r[1]], FRAC_1_SQRT_2));
        pts.push((r, 1.0));
        knots.extend(if k + 1 < n {
            vec![q + 1.0; 2]
        } else {
            vec![q + 1.0; 3]
        });
    }
    (knots, pts)
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn hom(p: Vec3, w: f64) -> [f64; 4] {
    [p.x * w, p.y * w, p.z * w, w]
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The frame's origin and unit axes (z = x × y).
fn axes([origin, x_axis, y_axis]: &Axes) -> Option<(Vec3, Vec3, Vec3, Vec3)> {
    let (x, y) = (v3(*x_axis).normalized()?, v3(*y_axis).normalized()?);
    Some((v3(*origin), x, y, x.cross(y).normalized()?))
}

/// The NURBS form of the line from `start` to `end` (parameter 0 to 1) over `[t0, t1]`: its knots
/// and its two control points; the interval is the form's own.
#[must_use]
pub fn line(start: [f64; 3], end: [f64; 3], [t0, t1]: [f64; 2]) -> (Vec<f64>, Vec<[f64; 3]>) {
    let (a, d) = (v3(start), v3(end) - v3(start));
    let (p0, p1) = (a + d * t0, a + d * t1);
    (vec![t0, t0, t1, t1], vec![arr(p0), arr(p1)])
}

/// The furthest, in mm, that keeping a line by two points may move a point of its edge
/// ([`line_reach`]): under what a face's check takes for an edge beside its seam (1e-9).
pub const LINE_DRIFT: f64 = 1e-9;

/// How many times `direction` from `origin` a line's second point is to lie, for the line
/// `origin + t * direction` over the parameters `interval` to be kept by those two points: 1
/// where that keeps the edge within [`LINE_DRIFT`], else the greatest power of two that stays on
/// the edge's side of its furthest parameter.
///
/// The second point is rounded to the size of its coordinates, and the direction read back from
/// the two points is off by that rounding over their distance. One direction of 1 mm at 70,000 mm
/// from the origin loses 1e-11 of it, and an edge 100,000 mm long then ends 2e-7 mm beside where
/// it did: a cylinder's seam no longer lies on the cylinder. From a point as far off as the edge
/// is long, the end is off by a rounding or two. A power of two divides the edge's parameters
/// exactly.
#[must_use]
pub fn line_reach(origin: [f64; 3], direction: [f64; 3], [t0, t1]: [f64; 2]) -> f64 {
    let far = t0.abs().max(t1.abs());
    let lost = origin
        .iter()
        .zip(direction)
        .map(|(o, d)| ((o + d - o) - d).abs())
        .fold(0.0, f64::max);
    if !(far.is_finite() && lost * far > LINE_DRIFT) {
        return 1.0;
    }
    let mut reach = 1.0;
    while reach * 2.0 <= far {
        reach *= 2.0;
    }
    reach
}

/// The piece of the ellipse on `frame` with `radii` from `ends[0]` to `ends[1]`, the short way
/// (at most a quarter turn): one rational quadratic arc on the knots 0 and 1, built from its
/// ends. For an ellipse far larger than the piece (a plane almost along a cylinder's axis cuts
/// one more than 10⁹ mm long), whose centre, radii and whole quarters lie far outside the body:
/// no control point here is a difference of numbers that size.
///
/// With `h` half the angle between the ends and `e` the ellipse's point from its centre at the
/// angle half way, the arc's middle control point is `centre + e / cos h` and the middle of its
/// chord is `centre + e cos h`: they are `e sin² h / cos h` apart, and the middle weight is
/// `cos h`.
///
/// `None` for a frame without axes, radii that are not positive, or an arc that is empty or more
/// than a quarter turn.
#[must_use]
pub fn conic_piece(frame: &Axes, [rx, ry]: [f64; 2], ends: [[f64; 3]; 2]) -> Option<RationalCurve> {
    let (origin, x, y, _) = axes(frame)?;
    if !(rx > 0.0 && ry > 0.0) {
        return None;
    }
    let [a, b] = ends.map(v3);
    let [t0, t1] = [a, b].map(|p| det::atan2((p - origin).dot(y) / ry, (p - origin).dot(x) / rx));
    // the turn from one end to the other, within half a turn either way
    let turn = (t1 - t0 + PI).rem_euclid(TAU) - PI;
    let half = 0.5 * turn.abs();
    if !(half > 0.0 && half <= 0.5 * FRAC_PI_2) {
        return None;
    }
    let (sin_h, cos_h) = det::sin_cos(half);
    let (sin_m, cos_m) = det::sin_cos(t0 + 0.5 * turn);
    let out = x * (rx * cos_m) + y * (ry * sin_m);
    let middle = (a + b) * 0.5 + out * (sin_h * sin_h / cos_h);
    Some(RationalCurve {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![hom(a, 1.0), hom(middle, cos_h), hom(b, 1.0)],
    })
}

/// The NURBS form of the ellipse on `frame` with `radii` (x, y; a circle has two equal) over the
/// angle interval `t`, and the interval in the form's parameter; `None` for an arc of more than
/// one turn or a frame without axes. The form is the quarters of the frame's grid the arc needs;
/// where those are five (it starts inside a quarter and ends past the fourth quarter line on from
/// it), the first and the last are cut to the arc's ends ([`cut_to`]), so the form does not run
/// past one turn.
#[must_use]
pub fn conic(frame: &Axes, [rx, ry]: [f64; 2], t: [f64; 2]) -> Option<(RationalCurve, [f64; 2])> {
    let (o, x, y, _) = axes(frame)?;
    let grid = quarters(t, 0.0)?;
    let on = params(t, grid);
    let whole = arcs(grid.0, grid.1);
    let (knots, pts) = match grid.1 {
        5 => cut_to(&whole, on).unwrap_or(whole),
        _ => whole,
    };
    let homogeneous = pts
        .iter()
        .map(|([c, s], w)| hom(o + x * (rx * c) + y * (ry * s), *w))
        .collect();
    Some((RationalCurve { knots, homogeneous }, on))
}

/// Quarter arcs ([`arcs`]) with the first and the last cut to `[s0, s1]`, form parameters inside
/// those two arcs: the same curve at the same parameters, from `s0` to `s1` and no further. Five
/// whole quarters run a quarter past one turn, and a kernel takes a conic's form for at most one;
/// cut to an arc of at most one turn they are that arc. Each cut is the arc's blossom at its new
/// ends, in homogeneous coordinates. `None` where an end is not inside its arc.
#[must_use]
pub fn cut_to((knots, pts): &Arcs, [s0, s1]: [f64; 2]) -> Option<Arcs> {
    let (mut knots, mut pts) = (knots.clone(), pts.clone());
    let (k, n) = (knots.len(), pts.len());
    // Each new end as its own arc's parameter in [0, 1].
    let (a, b) = (s0 - knots.first()?, s1 - (knots.last()? - 1.0));
    if !(n >= 5 && (0.0..1.0).contains(&a) && b > 0.0 && b <= 1.0) {
        return None;
    }
    let blossom = |arc: &[([f64; 2], f64)], u: f64, v: f64| -> Option<([f64; 2], f64)> {
        let [([x0, y0], w0), ([x1, y1], w1), ([x2, y2], w2)] = arc else {
            return None;
        };
        let (c0, c1, c2) = (
            (1.0 - u) * (1.0 - v) * w0,
            ((1.0 - u) * v + u * (1.0 - v)) * w1,
            u * v * w2,
        );
        let w = c0 + c1 + c2;
        (w > 0.0).then(|| {
            (
                [
                    (c0 * x0 + c1 * x1 + c2 * x2) / w,
                    (c0 * y0 + c1 * y1 + c2 * y2) / w,
                ],
                w,
            )
        })
    };
    let (start, end) = (pts.get(..3)?, pts.get(n - 3..)?);
    let head = [blossom(start, a, a)?, blossom(start, a, 1.0)?];
    let tail = [blossom(end, 0.0, b)?, blossom(end, b, b)?];
    pts.splice(..2, head);
    pts.splice(n - 2.., tail);
    knots.get_mut(..3)?.fill(s0);
    knots.get_mut(k - 3..)?.fill(s1);
    Some((knots, pts))
}

/// The angles `tolerance` (mm) makes along a face's two directions ([`round_form`]): on the
/// widest circle of the face about the axis (over `v`, the height of a cylinder or cone), and on
/// a sphere's meridian or a torus's tube.
#[must_use]
pub fn reaches(s: &Round, v: [f64; 2], tolerance: f64) -> (f64, f64) {
    // The angle `tolerance` makes on a circle of `radius`.
    let reach = |radius: f64| {
        if tolerance > 0.0 && radius > 0.0 && radius.is_finite() {
            tolerance / radius
        } else {
            0.0
        }
    };
    let across = match s {
        Round::Sphere { radius } => reach(radius.abs()),
        Round::Torus { minor_radius, .. } => reach(minor_radius.abs()),
        Round::Cylinder { .. } | Round::Cone { .. } => 0.0,
    };
    (reach(widest_radius(s, v)), across)
}

/// The radius of the widest circle about the axis of a face of `s` over `v` (the height of a
/// cylinder or cone).
#[must_use]
pub fn widest_radius(s: &Round, v: [f64; 2]) -> f64 {
    match s {
        Round::Cylinder { radius } | Round::Sphere { radius } => radius.abs(),
        Round::Cone {
            radius_at_origin,
            half_angle,
        } => {
            let slope = det::tan(*half_angle);
            v.iter()
                .map(|h| (radius_at_origin + h * slope).abs())
                .fold(0.0, f64::max)
        }
        Round::Torus {
            major_radius,
            minor_radius,
            ..
        } => major_radius.abs() + minor_radius.abs(),
    }
}

/// How many quarters a face of `s` over `[u, v]` (its box on the surface's parameters, as for
/// [`round_form`]) spans about the axis on its frame's quarter grid: five when the face does not
/// start on a quarter line and more than three quarters are left to it. A face of less than one
/// turn then has a form past one turn (a NURBS that covers part of its surface twice); a whole
/// turn has a form of four quarters from the one it starts in, which ends short of the face's
/// seam, so the seam's second use lies off the form. [`turned`] puts its start on a quarter line.
/// A whole turn's start is on a quarter line only as its seam circle's is ([`conic`], no
/// tolerance reach): its seam is a whole-turn circle on the same grid, whose form needs a fifth
/// quarter whenever it starts off the line, however close.
///
/// A face short of a turn on four quarters has a form of a whole turn, which closes on itself:
/// its first quarter line and its last are one ruling, the form's seam. An end that lies within
/// the tolerance's reach of that seam and not on it ([`quarters`] puts it on the line) leaves the
/// face's boundary a sliver from the seam. Beside it (the end inside the four quarters), an edge
/// lies within the tolerance of the seam and not on it. Across it (the end outside), its arcs,
/// labelled on the face's frame, have forms of a fifth quarter cut to the arc ([`cut_to`]), whose
/// sliver span is that end's: when the span's chord on the face's widest circle is within the
/// check's pole tolerance ([`POLE`]), its control points coincide (a pole inside the curve), on
/// every circle of the face. Such a face counts five, as one that starts off a quarter line does,
/// and [`turned`] puts it on four quarters clear of the seam; a wider sliver across the seam keeps
/// its frame and its arcs' cut forms. An end within rounding of the line is on it. With no
/// tolerance, no end is put on a line it is off, so the count is the quarters the face needs.
#[must_use]
pub fn turn_quarters(s: &Round, [u, v]: [[f64; 2]; 2], tolerance: f64) -> Option<usize> {
    let whole = u[1] - u[0] >= TAU * (1.0 - 1e-9);
    let reach = if whole {
        0.0
    } else {
        reaches(s, v, tolerance).0
    };
    let (q0, n) = quarters(u, reach)?;
    if whole || n != 4 {
        return Some(n);
    }
    let widest = widest_radius(s, v);
    // An end put on the form's seam from a sliver off it: `out` is the side past the four
    // quarters.
    let off_seam = |a: f64, line: f64, out: f64| {
        let off = a - line * FRAC_PI_2;
        if on_quarter_line(a, reach) != line * FRAC_PI_2 || (off / FRAC_PI_2).abs() <= SLACK {
            false
        } else if off * out < 0.0 {
            true
        } else {
            2.0 * widest * det::sin(0.5 * off.abs()) <= POLE
        }
    };
    Some(
        if off_seam(u[0], q0, -1.0) || off_seam(u[1], q0 + 4.0, 1.0) {
            5
        } else {
            4
        },
    )
}

/// `frame` turned by `angle` about its own axis (its x and y axes turned right-handed about z): a
/// surface on it is the same surface, its angle parameter `angle` less at every point. `None` for
/// a frame without axes.
#[must_use]
pub fn turned(frame: &Axes, angle: f64) -> Option<Axes> {
    let (o, x, _, z) = axes(frame)?;
    let (sin, cos) = det::sin_cos(angle);
    let nx = x * cos + z.cross(x) * sin;
    let ny = z.cross(nx);
    Some([arr(o), arr(nx), arr(ny)])
}

/// `own` (a round surface's frame) turned about its own axis to share `reference`'s quarter grid
/// (its x axis aligned with `reference`'s x axis projected perpendicular to `own`'s axis), when
/// both are about the same axis (origin on `reference`'s axis, axes parallel or anti-parallel,
/// within `tol`). `None` for another axis.
#[must_use]
pub fn aligned_to_frame(own: &Axes, reference: &Axes, tol: f64) -> Option<Axes> {
    let (_, [shift, _]) = circle_on_frame(own, [0.0, 1.0], reference, tol)?;
    turned(own, -shift)
}

/// How many quarters a torus face over `[u, v]` (its box on the surface's parameters, as for
/// [`round_form`]) spans along its tube on the tube's quarter grid ([`turn_quarters`] for the
/// tube angle): five when the face does not start on a quarter line of the tube and more than
/// three quarters are left to it. [`tube_start_turned`] puts its start on one. `None` for another
/// surface.
#[must_use]
pub fn tube_quarters(s: &Round, [_, v]: [[f64; 2]; 2], tolerance: f64) -> Option<usize> {
    if !matches!(s, Round::Torus { .. }) {
        return None;
    }
    Some(face_quarters(v, reaches(s, v, tolerance).1)?.0.1)
}

/// A torus's tube start moved on by `angle` (the same surface, its tube angle parameter `angle`
/// less at every point), kept within one turn either way, as a record's tube start is.
#[must_use]
pub fn tube_start_turned(tube_start: f64, angle: f64) -> f64 {
    let start = tube_start + angle;
    if start.abs() > TAU {
        start % TAU
    } else {
        start
    }
}

/// The NURBS form of a face of `s` on `frame` over `[u, v]` (its parameters: angles, and the
/// height along the axis of a cylinder or cone) whose boundary lies within `tolerance` (mm) of the
/// surface, and the domain in the form's parameters. Where the domain ends within `tolerance` of a
/// quarter's end (the angle that far along the widest circle of the face in that direction), the
/// form ends there too: a face's box is the extent of its boundary's points, which may run past a
/// quarter's end by as much as its edges lie off the surface, and the form then covers no quarter
/// for that alone (a torus face of half a tube would otherwise go round the whole tube).
///
/// With `own`, its angles run on arcs of the face's own from where it starts, not on its frame's
/// quarter grid, wherever its range is short of a turn: the same surface, exactly, but a form that
/// never closes on itself around a face that does not (a torus face round 250° of its tube needs
/// all four quarters of the grid, a form SMLib does not take for a torus); each angle runs past
/// the face's ends by the angle `tolerance` makes, so a boundary that far off stays on the form.
/// Its circles' forms then no longer share its parameter, so its pcurves are not lines.
///
/// `None` for a domain of more than one turn or a frame without axes.
#[must_use]
pub fn round_form(
    s: &Round,
    frame: &Axes,
    [u, v]: [[f64; 2]; 2],
    tolerance: f64,
    own: bool,
) -> Option<(RationalSurface, [[f64; 2]; 2])> {
    let (reach_u, reach_v) = reaches(s, v, tolerance);
    let ((u_knots, ring), fu) = face_arcs(u, reach_u, own)?;
    // The ring of arcs times a profile `(control, weight)` mapped to (radial, axial) about the
    // frame: a rational tensor product, its weights the products.
    let net = |profile: &[([f64; 2], f64)],
               at: &dyn Fn([f64; 2]) -> (f64, f64)|
     -> Option<Vec<Vec<[f64; 4]>>> {
        let (o, x, y, z) = axes(frame)?;
        Some(
            ring.iter()
                .map(|([c, s], wu)| {
                    let r = x * *c + y * *s;
                    profile
                        .iter()
                        .map(|(q, wv)| {
                            let (radial, axial) = at(*q);
                            hom(o + r * radial + z * axial, wu * wv)
                        })
                        .collect()
                })
                .collect(),
        )
    };
    let line = [([v[0], 0.0], 1.0), ([v[1], 0.0], 1.0)];
    match *s {
        Round::Cylinder { radius } => {
            let homogeneous = net(&line, &|[h, _]| (radius, h))?;
            Some((
                RationalSurface {
                    u_knots,
                    v_knots: vec![v[0], v[0], v[1], v[1]],
                    homogeneous,
                },
                [fu, v],
            ))
        }
        Round::Cone {
            radius_at_origin,
            half_angle,
        } => {
            let slope = det::tan(half_angle);
            let homogeneous = net(&line, &|[h, _]| (radius_at_origin + h * slope, h))?;
            Some((
                RationalSurface {
                    u_knots,
                    v_knots: vec![v[0], v[0], v[1], v[1]],
                    homogeneous,
                },
                [fu, v],
            ))
        }
        Round::Sphere { radius } => {
            let vgrid = quarters(v, reach_v)?;
            let (v_knots, meridian) = arcs(vgrid.0, vgrid.1);
            let homogeneous = net(&meridian, &|[c, s]| (radius * c, radius * s))?;
            Some((
                RationalSurface {
                    u_knots,
                    v_knots,
                    homogeneous,
                },
                [fu, params(v, vgrid)],
            ))
        }
        Round::Torus {
            major_radius,
            minor_radius,
            tube_start,
        } => {
            let ((v_knots, tube), fv) = face_arcs(v, reach_v, own)?;
            // The tube's arcs turned on by its start (a rotation of the control points, exact).
            let (ts, tc) = det::sin_cos(tube_start);
            let homogeneous = net(&tube, &|[c, s]| {
                (
                    major_radius + minor_radius * (c * tc - s * ts),
                    minor_radius * (s * tc + c * ts),
                )
            })?;
            Some((
                RationalSurface {
                    u_knots,
                    v_knots,
                    homogeneous,
                },
                [fu, fv],
            ))
        }
    }
}

/// A revolution's profile as a NURBS (`profile`, and its form interval `profile_domain` for the
/// face) turned about the axis through `origin` along `axis`, then placed by `matrix`
/// (column-major, `matrix[column][row]`): the NURBS form of a face over `[u, v]` and its domain in
/// the form's parameters. With `forward`, u is the profile and v the angle; otherwise u the angle.
/// The angle runs on the quarter grid from angle zero, the profile's first control point off the
/// axis ([`revolution_axes`]). `None` for an angle range of more than one turn or a profile on
/// the axis.
#[must_use]
pub fn revolution_form(
    profile: &RationalCurve,
    profile_domain: [f64; 2],
    origin: [f64; 3],
    axis: [f64; 3],
    matrix: &[[f64; 4]; 4],
    forward: bool,
    [u, v]: [[f64; 2]; 2],
) -> Option<(RationalSurface, [[f64; 2]; 2])> {
    // The profile's control points turned about the axis on the quarter grid from angle zero (the
    // profile): (a + ib)(c + is) for each point's radial (a, b) in the frame and each arc control
    // point (c, s), weights multiplied; then the matrix.
    // `u` is an interval the quarter grid takes, whichever direction is the angle, as the forms
    // have always asked.
    face_quarters(u, 0.0)?;
    let angles = if forward { v } else { u };
    let (ring_grid, fa) = face_quarters(angles, 0.0)?;
    let (a_knots, arcs_r) = arcs(ring_grid.0, ring_grid.1);
    let h = &profile.homogeneous;
    let (o, x, y, k) = revolution_axes(h, origin, axis)?;
    let net: Vec<Vec<[f64; 4]>> = arcs_r
        .iter()
        .map(|([c, s], wu)| {
            h.iter()
                .map(|hp| {
                    let d = Vec3::new(hp[0] / hp[3], hp[1] / hp[3], hp[2] / hp[3]) - o;
                    let (a, b, z) = (d.dot(x), d.dot(y), d.dot(k));
                    let q = o + k * z + x * (a * c - b * s) + y * (a * s + b * c);
                    hom(affine(matrix, q), wu * hp[3])
                })
                .collect()
        })
        .collect();
    let p_knots = profile.knots.clone();
    if forward {
        // u the profile, v the angle: the net turned over.
        let n = net.first()?.len();
        let t: Vec<Vec<[f64; 4]>> = (0..n)
            .map(|j| net.iter().filter_map(|r| r.get(j).copied()).collect())
            .collect();
        Some((
            RationalSurface {
                u_knots: p_knots,
                v_knots: a_knots,
                homogeneous: t,
            },
            [profile_domain, fa],
        ))
    } else {
        Some((
            RationalSurface {
                u_knots: a_knots,
                v_knots: p_knots,
                homogeneous: net,
            },
            [fa, profile_domain],
        ))
    }
}

/// The frame of a placed revolution ([`revolution_form`]): its axis, angle zero at its profile's
/// first control point off the axis, placed by `matrix`. `None` for a profile on the axis.
#[must_use]
pub fn revolution_frame(
    profile: &[[f64; 4]],
    origin: [f64; 3],
    axis: [f64; 3],
    matrix: &[[f64; 4]; 4],
) -> Option<Axes> {
    let (o, x, y, _) = revolution_axes(profile, origin, axis)?;
    let m = |p: Vec3| affine(matrix, p);
    let (mo, mx, my) = (m(o), m(o + x) - m(o), m(o + y) - m(o));
    Some([arr(mo), arr(mx), arr(my)])
}

/// `matrix` (column-major, `matrix[column][row]`) applied to `p`.
fn affine(matrix: &[[f64; 4]; 4], p: Vec3) -> Vec3 {
    let [c0, c1, c2, c3] = matrix;
    Vec3::new(
        c0[0] * p.x + c1[0] * p.y + c2[0] * p.z + c3[0],
        c0[1] * p.x + c1[1] * p.y + c2[1] * p.z + c3[1],
        c0[2] * p.x + c1[2] * p.y + c2[2] * p.z + c3[2],
    )
}

/// [`revolution_axes`] as arrays: the frame's point, x, y and the unit axis. The kernel's
/// evaluator builds a placed revolution's frame here too, so the app's forms and the kernel's
/// start the revolution at the same point and angle.
#[must_use]
pub fn revolution_axes_of(
    h: &[[f64; 4]],
    origin: [f64; 3],
    axis: [f64; 3],
) -> Option<[[f64; 3]; 4]> {
    let (o, x, y, k) = revolution_axes(h, origin, axis)?;
    Some([arr(o), arr(x), arr(y), arr(k)])
}

/// A revolution's frame: a point of the axis and the unit axis, x the radial direction of the
/// profile's first control point off the axis (angle zero), y = axis × x.
///
/// The point is the axis point nearest the profile's first control point, not `origin`, and x
/// is made square to the axis a second time. A record's origin is the foot of the world origin
/// on the axis, which for a part placed far out lies far along the axis from the profile
/// (206 000 mm for a ball moved to (1e5, -2e5, 5e4)): there the radial part of a control
/// point's offset carries the rounding of the whole offset, x leans along the axis by about
/// 1e-12, and every ring is pushed off the axis by that lean times the distance along it,
/// leaving the poles a small circle. Moving the point along the axis changes nothing else: each
/// control point keeps its height along the axis and its radial part.
fn revolution_axes(
    h: &[[f64; 4]],
    origin: [f64; 3],
    axis: [f64; 3],
) -> Option<(Vec3, Vec3, Vec3, Vec3)> {
    let (o, k) = (v3(origin), v3(axis).normalized()?);
    let point = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    let along = h.first().map_or(0.0, |h| (point(h) - o).dot(k));
    let o = if along.is_finite() { o + k * along } else { o };
    let x = h.iter().find_map(|h| {
        let d = point(h) - o;
        let r = d - k * d.dot(k);
        if r.len() > 1e-12 * (1.0 + d.len()) {
            (r - k * r.dot(k)).normalized()
        } else {
            None
        }
    })?;
    Some((o, x, k.cross(x), k))
}

/// A circle on `own` labelled on `frame` about the same axis: the circle's new frame, its angle
/// measured from `frame`'s x axis (its y axis taken so the circle keeps its own direction), and
/// its interval `[t0, t1]` shifted to match, so its form lies on `frame`'s quarter grid. `None`
/// when the circle is not about `frame`'s axis (centre on it, normal along it, within `tol`).
#[must_use]
pub fn circle_on_frame(
    own: &Axes,
    [t0, t1]: [f64; 2],
    frame: &Axes,
    tol: f64,
) -> Option<(Axes, [f64; 2])> {
    let (o, x, _, z) = axes(own)?;
    let (fo, fx, _, fz) = axes(frame)?;
    let d = o - fo;
    if !((d - fz * d.dot(fz)).len() <= tol && (z.dot(fz).abs() - 1.0).abs() <= 1e-9) {
        return None;
    }
    let nx = (fx - z * fx.dot(z)).normalized()?;
    let ny = z.cross(nx);
    let shift = det::atan2(x.dot(ny), x.dot(nx));
    Some(([arr(o), arr(nx), arr(ny)], [t0 + shift, t1 + shift]))
}

/// A torus: its frame and radii and tube start, as in [`Round::Torus`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Torus {
    /// The torus's frame (z its axis).
    pub frame: Axes,
    /// The radius of the ring the tube's centre runs on.
    pub major_radius: f64,
    /// The tube's radius.
    pub minor_radius: f64,
    /// The tube angle the tube's parameter starts from.
    pub tube_start: f64,
}

/// A circle on `own` of `radius` round a torus's tube (in a plane through the axis, centred on
/// the ring, of the tube's radius, all within `tol`): the circle's new frame, its angle measured
/// from the tube direction at the torus's tube start (its y axis taken so the circle keeps its own
/// direction), and its interval shifted to match, so its form lies on the torus's quarter grid
/// along the tube. `None` for another circle.
#[must_use]
pub fn circle_on_tube(
    own: &Axes,
    radius: f64,
    [t0, t1]: [f64; 2],
    torus: &Torus,
    tol: f64,
) -> Option<(Axes, [f64; 2])> {
    let (o, x, _, z) = axes(own)?;
    let (fo, _, _, fz) = axes(&torus.frame)?;
    // The ring's direction at the circle's centre, and the centre on the ring.
    let d = o - fo;
    let radial = (d - fz * d.dot(fz)).normalized()?;
    let on_ring = (o - (fo + radial * torus.major_radius)).len() <= tol;
    if !(on_ring
        && (radius - torus.minor_radius).abs() <= tol
        && z.dot(fz).abs() <= 1e-9
        && z.dot(radial).abs() <= 1e-9)
    {
        return None;
    }
    let (s, cs) = det::sin_cos(torus.tube_start);
    let nx = (radial * cs + fz * s).normalized()?;
    let ny = z.cross(nx);
    let shift = det::atan2(x.dot(ny), x.dot(nx));
    Some(([arr(o), arr(nx), arr(ny)], [t0 + shift, t1 + shift]))
}

/// Whether a circle on `own` of `radius` round a torus's tube that is about `frame`'s axis (within
/// `tol`) has one quarter grid on both: its angle from `frame` ([`circle_on_frame`]) and from the
/// tube start ([`circle_on_tube`]) differ by whole quarters to rounding, so its form and both
/// faces' lie on one grid. `None` when it is not such a circle.
#[must_use]
pub fn circle_tube_on_grid(
    own: &Axes,
    radius: f64,
    interval: [f64; 2],
    frame: &Axes,
    torus: &Torus,
    tol: f64,
) -> Option<bool> {
    let (a, _) = circle_on_frame(own, interval, frame, tol)?;
    let (b, _) = circle_on_tube(own, radius, interval, torus, tol)?;
    let (_, ax, _, _) = axes(&a)?;
    let (_, bx, by, _) = axes(&b)?;
    let turn = det::atan2(ax.dot(by), ax.dot(bx));
    let off = turn - (turn / FRAC_PI_2).round() * FRAC_PI_2;
    Some(off.abs() <= 1e-9)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A face narrower than its reach keeps the quarters it lies in (#40245). A round of radius
    /// 0.3 mm at 0.0334 mm reaches 6.4 degrees: from 88 to 90 degrees both its ends are within that
    /// of the line at 90, and it lies in the first quarter, not in the one past the line; from 89 to
    /// 91 it lies in both; from 90 to 92 in the second. An end a tenth of the width or less over the
    /// line is on it, as a boundary's rounding or gap leaves it, one a fifth of it over is not. An
    /// interval ten reaches wide (64 degrees) loses what lies past the line within its reach.
    #[test]
    fn a_face_narrower_than_its_reach_keeps_its_own_quarters() {
        let reach = 0.0334 / 0.3;
        for (from, to, first, count) in [
            (88.0, 90.0, 0.0, 1),
            (89.0, 91.0, 0.0, 2),
            (90.0, 92.0, 1.0, 1),
            (86.0, 88.0, 0.0, 1),
            (92.0, 94.0, 1.0, 1),
            (88.0, 90.1, 0.0, 1),
            (89.9, 92.0, 1.0, 1),
            (88.4, 90.4, 0.0, 2),
            (-2.0, 0.0, -1.0, 1),
            (85.0, 100.0, 0.0, 2),
            (85.0, 160.0, 1.0, 1),
            (20.0, 95.0, 0.0, 1),
            (20.0, 97.0, 0.0, 2),
        ] {
            let a: [f64; 2] = [from, to].map(f64::to_radians);
            assert_eq!(quarters(a, reach), Some((first, count)), "{from} to {to}");
        }
        // The round's face keeps its width on its form.
        let a: [f64; 2] = [88.0, 90.0].map(f64::to_radians);
        let (_, [s0, s1]) = face_quarters(a, reach).expect("a form");
        assert!(
            (s0 - param(a[0])).abs() < 1e-12 && (s1 - 1.0).abs() < 1e-12,
            "{s0} {s1}"
        );
    }

    /// A cylinder face short of a turn whose boundary needs the four quarters of one turn has a form
    /// that closes on itself, its seam on the quarter line the face starts or ends on. Radius 10 at a
    /// tolerance of 1e-7 mm reaches 1e-8 rad. A 300 degree face that starts within that reach of the
    /// line at 0 and not on it lay beside the form's seam (after the line) or across it (before), its
    /// arcs' cut forms starting with a span of that sliver whose chord, at most 1e-7 mm, is within the
    /// check's pole tolerance (1e-6 mm, test #15): it counts five quarters, so its frame is turned
    /// ([`turned`]), as one starting farther off the line does, and so does one whose end lies
    /// a sliver past the line four quarters on. A start on the line or a rounding off it counts four;
    /// a face on three quarters, whose form does not close, three. At a tolerance of 0.02 mm (reach
    /// 2e-3 rad) a sliver across the seam whose span's chord 2 r sin(d / 2) is over the pole tolerance
    /// keeps its frame (its arcs' cut forms are sound): the sliver of chord exactly the pole tolerance
    /// is d = 2 asin(1e-6 / 20); half of it counts five, twice it four, and so does 1e-4 rad. With no
    /// tolerance a face counts the quarters it needs, a sliver off the line or not.
    #[test]
    fn a_face_short_of_a_turn_a_sliver_off_its_whole_turn_forms_seam_needs_its_frame_turned() {
        let cylinder = Round::Cylinder { radius: 10. };
        let v = [0., 2.];
        let (sweep, short) = (5. * TAU / 6., 5. * TAU / 9.);
        let pole = 2. * det::asin(1e-6 / 20.);
        for (u, tol, quarters, what) in [
            ([0., sweep], 1e-7, 4, "on the line"),
            (
                [-1e-14, -1e-14 + sweep],
                1e-7,
                4,
                "a rounding before the line",
            ),
            ([1e-14, 1e-14 + sweep], 1e-7, 4, "a rounding after the line"),
            ([1e-10, 1e-10 + sweep], 1e-7, 5, "1e-10 after the line"),
            ([-1e-10, -1e-10 + sweep], 1e-7, 5, "1e-10 before the line"),
            ([-5e-9, -5e-9 + sweep], 1e-7, 5, "5e-9 before the line"),
            (
                [-3e-8, -3e-8 + sweep],
                1e-7,
                5,
                "past the reach before the line",
            ),
            (
                [TAU / 12., TAU + 1e-10],
                1e-7,
                5,
                "ending 1e-10 past the line",
            ),
            ([-1e-10, -1e-10 + short], 1e-7, 3, "three quarters"),
            (
                [-pole / 2., -pole / 2. + sweep],
                0.02,
                5,
                "a pole's sliver before the line",
            ),
            (
                [-2. * pole, -2. * pole + sweep],
                0.02,
                4,
                "twice a pole's sliver before the line",
            ),
            ([-1e-4, -1e-4 + sweep], 0.02, 4, "1e-4 before the line"),
            (
                [TAU / 12., TAU + 1e-4],
                0.02,
                4,
                "ending 1e-4 past the line",
            ),
            ([1e-4, 1e-4 + sweep], 0.02, 5, "1e-4 after the line"),
            (
                [1e-10, 1e-10 + sweep],
                0.,
                4,
                "1e-10 after the line, no tolerance",
            ),
            (
                [-1e-10, -1e-10 + sweep],
                0.,
                5,
                "1e-10 before the line, no tolerance",
            ),
        ] {
            assert_eq!(
                turn_quarters(&cylinder, [u, v], tol),
                Some(quarters),
                "{what}: {u:?}"
            );
            // Turned to start on the line, it needs four.
            if quarters == 5 {
                assert_eq!(
                    turn_quarters(&cylinder, [[0., u[1] - u[0]], v], tol),
                    Some(4),
                    "{what} turned: {u:?}"
                );
            }
        }
    }

    /// A ball of radius 10 stretched 1.25 times along its axis (1, 2, 2) / 3 and centred at
    /// (1e5, -2e5, 5e4), as a placed revolution's record holds it: the meridian's five control
    /// points (south pole, corner, equator, corner, north pole) in the half-plane of
    /// (2, 1, -2) / 3, and the record's origin the foot of the world origin on the axis,
    /// 200 000 / 3 mm along it from the centre. The frame starts at the axis point nearest the
    /// profile's first control point, the south pole, and its x axis, the equator's direction
    /// (2, 1, -2) / 3, is square to the axis to the rounding of one unit vector. Before, the
    /// frame's point was the record's origin and x leaned along the axis.
    #[test]
    fn a_revolution_far_from_the_origin_starts_its_frame_beside_its_profile() {
        let k = Vec3::new(1.0, 2.0, 2.0) * (1.0 / 3.0);
        let e = Vec3::new(2.0, 1.0, -2.0) * (1.0 / 3.0);
        let c = Vec3::new(1e5, -2e5, 5e4);
        let w = FRAC_1_SQRT_2;
        let meridian = [
            (0.0, -1.0, 1.0),
            (1.0, -1.0, w),
            (1.0, 0.0, 1.0),
            (1.0, 1.0, w),
            (0.0, 1.0, 1.0),
        ];
        let profile: Vec<[f64; 4]> = meridian
            .iter()
            .map(|&(a, z, wt)| {
                let p = c + e * (10.0 * a) + k * (12.5 * z);
                [p.x * wt, p.y * wt, p.z * wt, wt]
            })
            .collect();
        let origin = c - k * c.dot(k);
        let [o, x, y, axis] = revolution_axes_of(&profile, arr(origin), arr(k)).unwrap();
        let (o, x, y, axis) = (v3(o), v3(x), v3(y), v3(axis));
        let south = c - k * 12.5;
        assert!(
            (o - south).len() < 1e-9,
            "frame point {o:?} against the south pole {south:?}"
        );
        assert!(
            x.dot(axis).abs() <= 4.0 * f64::EPSILON,
            "x leans along the axis by {}",
            x.dot(axis)
        );
        assert!((x - e).len() < 1e-9, "x {x:?} against {e:?}");
        assert!((y - axis.cross(x)).len() < 1e-15);
        // The app's frame of the same record, placed by the identity, is this frame.
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let [fo, fx, _] = revolution_frame(&profile, arr(origin), arr(k), &identity).unwrap();
        assert!((v3(fo) - o).len() < 1e-9 && (v3(fx) - x).len() < 1e-9);
    }

    #[test]
    fn params_returns_nan_without_panicking_on_nan_quarter() {
        let bad = params([0.0, 1.0], (f64::NAN, 1));
        assert!(bad.iter().all(|v| v.is_nan()));
        assert_eq!(params([0.0, FRAC_PI_2], (0.0, 1)), [0.0, 1.0]);
    }

    /// A plane leaning `lean` = 2·10⁻⁷ against the axis of a cylinder of radius 300 cuts an ellipse
    /// with radii (300 / lean, 300). Its piece over 110 mm of the axis keeps the ends it is given,
    /// and its middle lies on the ellipse: about the ellipse's centre, (x / rx)² + (y / ry)² = 1.
    #[test]
    fn a_short_piece_of_a_very_long_ellipse() {
        let radii = [1.5e9, 300.0];
        // near the angle π / 3, where x = rx cos t falls by rx sin t per radian
        let t0 = std::f64::consts::FRAC_PI_3;
        let t1 = t0 + 110.0 / (radii[0] * det::sin(t0));
        let at = |t: f64| [radii[0] * det::cos(t), radii[1] * det::sin(t), 0.0];
        let frame = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let arc = conic_piece(&frame, radii, [at(t0), at(t1)]).unwrap();
        let [p, q, r] = arc.homogeneous[..] else {
            panic!("one arc");
        };
        assert_eq!([p, r], [at(t0), at(t1)].map(|a| [a[0], a[1], a[2], 1.0]));
        // the point half way along a quadratic: the control points by 1, 2 and 1
        let w = 0.25 * p[3] + 0.5 * q[3] + 0.25 * r[3];
        let [x, y] = [0, 1].map(|i| (0.25 * p[i] + 0.5 * q[i] + 0.25 * r[i]) / w);
        let off = (x / radii[0]) * (x / radii[0]) + (y / radii[1]) * (y / radii[1]) - 1.0;
        assert!(off.abs() < 1e-9, "{off}");
        assert!(conic_piece(&frame, radii, [at(t0), at(t0)]).is_none());
        assert!(conic_piece(&frame, radii, [at(0.0), at(3.0)]).is_none());
    }

    /// A line kept by two points has its second point 1 mm on where that keeps its edge within
    /// [`LINE_DRIFT`], and at the greatest power of two within the edge where it does not. The
    /// direction read back over the two points is then within a rounding of the largest coordinate
    /// over the edge's length: at 70 m off and 100 m long, 2^-53 * 2^17 / 2^16 a coordinate.
    #[test]
    fn a_long_far_line_has_its_second_point_far_on() {
        let d = [2. / 7., 3. / 7., 6. / 7.];
        assert_eq!(line_reach([10., 20., 30.], d, [0., 500.]), 1.);
        // on whole and half millimetres nothing is rounded, however far
        assert_eq!(line_reach([70_000.5, 0., 0.], [0.5, 0., 0.], [0., 1e6]), 1.);
        // a short edge far out stays as it is
        assert_eq!(line_reach([70_000.1, 0.1, 0.1], d, [0., 10.]), 1.);
        // the edge may lie before the line's origin
        let o = [-30_000.1, 50_000.3, 70_000.7];
        for r in [[0., 100_000.], [-100_000., 0.], [-100_000., 7.]] {
            let n = line_reach(o, d, r);
            assert_eq!(n, 65_536.);
            for (o, d) in o.into_iter().zip(d) {
                let back = (o + d * n - o) / n;
                assert!((back - d).abs() <= f64::EPSILON, "{back} {d}");
            }
        }
        assert_eq!(line_reach(o, d, [0., f64::INFINITY]), 1.);
        assert_eq!(line_reach([f64::NAN; 3], d, [0., 1.]), 1.);
    }
}
