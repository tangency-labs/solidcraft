//! Numbers that carry their derivatives (forward-mode automatic differentiation): a 3D
//! geometric constraint's residuals are written once, over [`Num`], and give both their values (`f64`)
//! and their exact Jacobian ([`Dual`]). Numerical differences lose their digits at large
//! coordinates, and the freedom count read from them goes wrong there (#10608).
//!
//! Moved verbatim from solidcore's `eval::constraint` (which re-exports it), so a sketch solver
//! without a kernel (the stub build, `docs/design/kernel-layer.md` §3) runs the same residuals.
//! The plane-frame helpers that take solidcore's `Frame` stay in the kernel.

use crate::det;
use crate::vec_geom::Vec2Geom;
use cad_values::Vec2;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Most unknowns one constraint reads: three coordinates of each of its points.
pub const N: usize = 18;

/// What a residual is computed in: plain numbers, or numbers with their derivatives.
pub trait Num:
    Copy
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    /// A constant, with no derivatives.
    fn num(v: f64) -> Self;
    /// Its plain value.
    fn val(self) -> f64;
    /// Its square root.
    #[must_use]
    fn sqrt(self) -> Self;
    /// The angle of the point (x, self) from the x axis, as `f64::atan2`.
    #[must_use]
    fn atan2(self, x: Self) -> Self;
}

impl Num for f64 {
    fn num(v: f64) -> f64 {
        v
    }
    fn val(self) -> f64 {
        self
    }
    fn sqrt(self) -> f64 {
        f64::sqrt(self)
    }
    fn atan2(self, x: f64) -> f64 {
        det::atan2(self, x)
    }
}

/// A value and its derivatives by the (up to [`N`]) unknowns of one constraint.
#[derive(Clone, Copy, Debug)]
pub struct Dual {
    /// Its value.
    pub v: f64,
    /// Its partial derivatives.
    pub d: [f64; N],
}

impl Dual {
    /// Unknown `i` itself: derivative 1 by itself.
    pub fn var(v: f64, i: usize) -> Dual {
        let mut d = [0.0; N];
        if let Some(x) = d.get_mut(i) {
            *x = 1.0;
        }
        Dual { v, d }
    }
    fn map(self, v: f64, f: f64) -> Dual {
        Dual {
            v,
            d: self.d.map(|x| x * f),
        }
    }
}

impl Add for Dual {
    type Output = Dual;
    fn add(self, o: Dual) -> Dual {
        let mut d = self.d;
        d.iter_mut().zip(o.d).for_each(|(a, b)| *a += b);
        Dual { v: self.v + o.v, d }
    }
}

impl Sub for Dual {
    type Output = Dual;
    fn sub(self, o: Dual) -> Dual {
        let mut d = self.d;
        d.iter_mut().zip(o.d).for_each(|(a, b)| *a -= b);
        Dual { v: self.v - o.v, d }
    }
}

impl Mul for Dual {
    type Output = Dual;
    // The product rule: (ab)' = a'b + ab'.
    #[allow(clippy::suspicious_arithmetic_impl)]
    fn mul(self, o: Dual) -> Dual {
        let mut d = self.d;
        d.iter_mut()
            .zip(o.d)
            .for_each(|(a, b)| *a = *a * o.v + self.v * b);
        Dual { v: self.v * o.v, d }
    }
}

impl Div for Dual {
    type Output = Dual;
    #[allow(clippy::suspicious_arithmetic_impl)]
    fn div(self, o: Dual) -> Dual {
        // (a / b)' = (a' − (a / b) b') / b; a zero b gives numbers that are not finite, which the
        // solve refuses.
        let q = self.v / o.v;
        let mut d = self.d;
        d.iter_mut()
            .zip(o.d)
            .for_each(|(a, b)| *a = (*a - q * b) / o.v);
        Dual { v: q, d }
    }
}

impl Neg for Dual {
    type Output = Dual;
    fn neg(self) -> Dual {
        self.map(-self.v, -1.0)
    }
}

impl Num for Dual {
    fn num(v: f64) -> Dual {
        Dual { v, d: [0.0; N] }
    }
    fn val(self) -> f64 {
        self.v
    }
    fn sqrt(self) -> Dual {
        // The root of zero has no derivative; it is taken as zero there (a length of nothing).
        let s = self.v.sqrt();
        self.map(s, if s > 1e-150 { 0.5 / s } else { 0.0 })
    }
    fn atan2(self, x: Dual) -> Dual {
        // d atan2(y, x) = (x dy − y dx) / (x² + y²); none at the origin.
        let r2 = self.v * self.v + x.v * x.v;
        let mut d = [0.0; N];
        if r2 > 1e-300 {
            d.iter_mut()
                .zip(self.d.iter().zip(x.d))
                .for_each(|(o, (dy, dx))| *o = (x.v * dy - self.v * dx) / r2);
        }
        Dual {
            v: det::atan2(self.v, x.v),
            d,
        }
    }
}

/// A point or direction over [`Num`].
#[derive(Clone, Copy, Debug)]
pub struct V<T> {
    /// X coordinate.
    pub x: T,
    /// Y coordinate.
    pub y: T,
    /// Z coordinate.
    pub z: T,
}

impl<T: Num> V<T> {
    /// A constant vector from plain coordinates.
    pub fn of([x, y, z]: [f64; 3]) -> V<T> {
        V {
            x: T::num(x),
            y: T::num(y),
            z: T::num(z),
        }
    }
    /// The scalar product.
    pub fn dot(self, o: V<T>) -> T {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    /// The vector product.
    #[must_use]
    pub fn cross(self, o: V<T>) -> V<T> {
        V {
            x: self.y * o.z - self.z * o.y,
            y: self.z * o.x - self.x * o.z,
            z: self.x * o.y - self.y * o.x,
        }
    }
    /// The Euclidean length.
    pub fn len(self) -> T {
        self.dot(self).sqrt()
    }
    /// Scale every coordinate.
    #[must_use]
    pub fn scale(self, s: T) -> V<T> {
        V {
            x: self.x * s,
            y: self.y * s,
            z: self.z * s,
        }
    }
    /// The coordinates in order.
    pub fn xyz(self) -> [T; 3] {
        [self.x, self.y, self.z]
    }
}

impl<T: Num> Add for V<T> {
    type Output = V<T>;
    fn add(self, o: V<T>) -> V<T> {
        V {
            x: self.x + o.x,
            y: self.y + o.y,
            z: self.z + o.z,
        }
    }
}

impl<T: Num> Sub for V<T> {
    type Output = V<T>;
    fn sub(self, o: V<T>) -> V<T> {
        V {
            x: self.x - o.x,
            y: self.y - o.y,
            z: self.z - o.z,
        }
    }
}

/// The weight two directions are compared with in mm: the geometric mean of their lengths, as a
/// constant ([`weight`]).
pub fn size<T: Num>(u: V<T>, v: V<T>) -> T {
    weight((u.len() * v.len()).sqrt())
}

/// A length used as a weight: its value, without derivatives.
pub fn weight<T: Num>(l: T) -> T {
    T::num(l.val().max(1e-9))
}

/// `v` scaled to length 1 (a vector of nothing stays one, pointing nowhere).
pub fn unit<T: Num>(v: V<T>) -> V<T> {
    let n = v.len();
    v.scale(T::num(1.0) / if n.val() > 1e-12 { n } else { T::num(1e-12) })
}

/// The centre of the circle through three points in their plane.
pub fn circumcenter<T: Num>(a: V<T>, b: V<T>, c: V<T>) -> V<T> {
    let (u, v) = (b - a, c - a);
    let n = u.cross(v);
    a + (n.cross(u).scale(v.dot(v)) + v.cross(n).scale(u.dot(u))).scale(T::num(0.5) / n.dot(n))
}

/// The radius of the circle through three points: |ab| |bc| |ca| / (2 |ab × ac|).
pub fn circumradius<T: Num>(a: V<T>, b: V<T>, c: V<T>) -> T {
    (b - a).len() * (c - b).len() * (a - c).len() / (T::num(2.0) * (b - a).cross(c - a).len())
}

/// The point's vector offset from the infinite line through `a` and `b`.
/// The denominator is floored at 1e-12, as for a vanishing solver direction.
pub fn point_on_line<T: Num>(p: V<T>, a: V<T>, b: V<T>) -> [T; 3] {
    let d = b - a;
    let n = d.len();
    let n = if n.val() > 1e-12 { n } else { T::num(1e-12) };
    (p - a).cross(d).scale(T::num(1.0) / n).xyz()
}

/// The point's height above the circle's plane and radial error in that plane.
/// All four points carry their derivatives; collinear circle points yield nonfinite
/// residuals, which the caller's solver rejects.
pub fn point_on_circle<T: Num>(p: V<T>, a: V<T>, b: V<T>, c: V<T>) -> [T; 2] {
    let center = circumcenter(a, b, c);
    let n = unit((b - a).cross(c - a));
    let d = p - center;
    let h = d.dot(n);
    [h, (d - n.scale(h)).len() - (a - center).len()]
}

/// Signed distance of `m` from the perpendicular bisector plane of `s` and `e`:
/// `(m - (s + e) / 2) · unit(e - s)`. Zero holds a 3-point arc's through-point centered
/// between its ends, removing its slide along the circle without changing the circle.
pub fn arc_midpoint<T: Num>(s: V<T>, m: V<T>, e: V<T>) -> T {
    let chord = e - s;
    let mid = (s + e).scale(T::num(0.5));
    (m - mid).dot(unit(chord))
}

/// Signed point-to-plane distance for a unit `normal`.
pub fn plane_distance<T: Num>(p: V<T>, origin: V<T>, normal: V<T>) -> T {
    (p - origin).dot(normal)
}

/// Signed line-to-plane angle and line length, for a unit plane `normal`.
pub fn plane_angle<T: Num>(start: V<T>, end: V<T>, normal: V<T>) -> (T, T) {
    let run = end - start;
    (run.dot(normal).atan2(run.cross(normal).len()), run.len())
}

/// The side a line-to-plane dimension drives, allowing 1e-9 mm of rounding.
pub fn plane_reversed(start: V<f64>, end: V<f64>, normal: V<f64>) -> bool {
    let run = end - start;
    run.dot(normal) < -1e-9 * run.len().max(1.0)
}

/// Residuals for a line rising at `value` radians to a plane (0 through pi/2).
/// At pi/2 use the vector direction, which stays smooth at that angle.
pub fn plane_angle_residual<T: Num>(
    start: V<T>,
    end: V<T>,
    normal: V<T>,
    reversed: bool,
    value: f64,
) -> Vec<T> {
    let run = end - start;
    let (u, length) = (unit(run), weight(run.len()));
    let normal = if reversed {
        normal.scale(-T::num(1.0))
    } else {
        normal
    };
    if value >= std::f64::consts::FRAC_PI_2 - 1e-9 {
        (u - normal).scale(length).xyz().to_vec()
    } else {
        vec![(u.dot(normal).atan2(u.cross(normal).len()) - T::num(value)) * length]
    }
}

/// Signed sine of the angle from the directed line `a` to `b`, scaled by `weight`.
/// Each direction is normalized separately, so a collapsed or non-finite direction gives
/// infinity rather than satisfying tangency by shortening a line to nothing.
#[must_use]
pub fn line_direction_residual([a0, a1]: [Vec2; 2], [b0, b1]: [Vec2; 2], weight: f64) -> f64 {
    (a1 - a0)
        .normalized()
        .zip((b1 - b0).normalized())
        .map_or(f64::INFINITY, |(u, v)| u.cross(v) * weight)
}

/// Why two segments that share an end have no corner an arc can round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoCorner {
    /// One of the segments has no length.
    NoLength,
    /// The segments continue each other in one straight line.
    Straight,
    /// The segments lie on each other.
    Overlapping,
    /// The radius is not positive, or gives no finite arc.
    OutOfRange,
}

/// Two directions closer than this to one line, in radians, make no corner. Over a millimetre
/// of segment such a turn moves a point 1e-6 mm, the distance the 3D sketch takes for none (as
/// the kernel's `same_plane` does for height). The arc's formulas stay finite below it: the value only
/// says where a slight turn is reported as one straight line.
const NO_CORNER: f64 = 1e-6;

struct CornerRound {
    arc: [[f64; 3]; 3],
    setback: f64,
    leg_a: f64,
    leg_b: f64,
}

fn corner_round_with_legs(
    corner: V<f64>,
    far_a: V<f64>,
    far_b: V<f64>,
    radius: f64,
) -> Result<CornerRound, NoCorner> {
    let (a, b) = (far_a - corner, far_b - corner);
    let (la, lb) = (a.len(), b.len());
    // A segment shorter than 1e-12 has no direction, the floor `unit` divides by.
    if !(la > 1e-12 && lb > 1e-12 && la.is_finite() && lb.is_finite()) {
        return Err(NoCorner::NoLength);
    }
    let (u, v) = (a.scale(1.0 / la), b.scale(1.0 / lb));
    let angle = det::atan2(u.cross(v).len(), u.dot(v));
    if angle > std::f64::consts::PI - NO_CORNER {
        return Err(NoCorner::Straight);
    }
    if angle < NO_CORNER {
        return Err(NoCorner::Overlapping);
    }
    if !(radius > 0.0 && radius.is_finite()) {
        return Err(NoCorner::OutOfRange);
    }
    let half = 0.5 * angle;
    // The sum is 2 cos(θ/2) long: at least 1e-6 after the checks above, so it has a direction.
    let sum = u + v;
    let bisector = sum.scale(1.0 / sum.len());
    let setback = radius / det::tan(half);
    let centre = corner + bisector.scale(radius / det::sin(half));
    let arc = [
        (corner + u.scale(setback)).xyz(),
        (centre - bisector.scale(radius)).xyz(),
        (corner + v.scale(setback)).xyz(),
    ];
    if setback.is_finite() && arc.iter().flatten().all(|x| x.is_finite()) {
        Ok(CornerRound {
            arc,
            setback,
            leg_a: la,
            leg_b: lb,
        })
    } else {
        Err(NoCorner::OutOfRange)
    }
}

/// The arc of radius `radius` that rounds the corner at `corner` between the segments running to
/// `far_a` and `far_b`, tangent to both: its end on the first segment, its middle point and its
/// end on the second, and the length each segment loses. With θ the angle between the segments
/// at the corner, each loses `radius` / tan(θ/2), and the centre is `radius` / sin(θ/2) from the
/// corner along the bisector. The arc lies in the plane of the two segments.
pub fn corner_round(
    corner: V<f64>,
    far_a: V<f64>,
    far_b: V<f64>,
    radius: f64,
) -> Result<([[f64; 3]; 3], f64), NoCorner> {
    let CornerRound { arc, setback, .. } = corner_round_with_legs(corner, far_a, far_b, radius)?;
    Ok((arc, setback))
}

/// [`corner_round`], returning [`NoCorner::OutOfRange`] when either leg `[corner, far_a]` or
/// `[corner, far_b]` is too short to trim back by the fillet's setback.
pub fn corner_round_fit(
    corner: V<f64>,
    far_a: V<f64>,
    far_b: V<f64>,
    radius: f64,
) -> Result<([[f64; 3]; 3], f64), NoCorner> {
    let CornerRound {
        arc,
        setback,
        leg_a,
        leg_b,
    } = corner_round_with_legs(corner, far_a, far_b, radius)?;
    if setback >= leg_a || setback >= leg_b {
        return Err(NoCorner::OutOfRange);
    }
    Ok((arc, setback))
}

/// Whether two 3D points lie strictly farther apart than `min_dist`, and finite.
pub fn distinct_points(a: V<f64>, b: V<f64>, min_dist: f64) -> bool {
    let d = (a - b).len();
    d.is_finite() && d > min_dist
}

/// Three points spaced a third of a turn apart on an orthonormal circle frame.
pub fn circle_points(c: V<f64>, x: V<f64>, y: V<f64>, radius: f64, from: f64) -> [[f64; 3]; 3] {
    [0.0, 1.0, 2.0].map(|k| {
        let t = from + k * std::f64::consts::TAU / 3.0;
        (c + x.scale(radius * det::cos(t)) + y.scale(radius * det::sin(t))).xyz()
    })
}

/// The normal of an orthonormal plane frame with axes `x_axis` and `y_axis`.
pub fn frame_normal(x_axis: [f64; 3], y_axis: [f64; 3]) -> [f64; 3] {
    V::<f64>::of(x_axis).cross(V::of(y_axis)).xyz()
}

/// A point expressed in the plane frame at `origin` with axes `x_axis` and `y_axis`, in the
/// coordinates that frame is defined in.
pub fn frame_point(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    [u, v]: [f64; 2],
) -> [f64; 3] {
    (V::of(origin) + V::of(x_axis).scale(u) + V::of(y_axis).scale(v)).xyz()
}

/// Three points on a planar arc's circle about `c`, starting at the arc's first point `start`,
/// in the plane frame at `origin` with axes `x_axis` and `y_axis`.
pub fn frame_arc_circle_points(
    c: [f64; 2],
    start: [f64; 2],
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
) -> [[f64; 3]; 3] {
    let [cx, cy] = c;
    let [ax, ay] = start;
    let (dx, dy) = (ax - cx, ay - cy);
    let radius = (dx * dx + dy * dy).sqrt();
    circle_points(
        V::of(frame_point(origin, x_axis, y_axis, c)),
        V::of(x_axis),
        V::of(y_axis),
        radius,
        det::atan2(dy, dx),
    )
}

/// The constraint recipes on the plain values a sketch holds (`cad_values`' points, directions and
/// planes): the same arithmetic as the functions above, with the values converted field by field.
/// The caller owns operand lookup and constraint state; these only select and convert.
pub mod values {
    use super::{Num, V};
    use cad_values::{Plane, Vec2, Vec3};

    pub use super::NoCorner;

    /// A constant solver vector from a point or direction.
    pub fn of<T: Num>(p: Vec3) -> V<T> {
        V::of([p.x, p.y, p.z])
    }

    /// Point-on-curve residuals: two operands define a line, three a circle.
    /// Malformed operand lists return a nonfinite residual for the solver to reject.
    pub fn point_on_curve<T: Num>(p: V<T>, curve: &[V<T>]) -> Vec<T> {
        match curve {
            [a, b] => super::point_on_line(p, *a, *b).to_vec(),
            [a, b, c] => super::point_on_circle(p, *a, *b, *c).to_vec(),
            _ => vec![T::num(f64::NAN)],
        }
    }

    /// The three solver operands of a circle in the given orthonormal frame.
    pub fn circle_points(c: Vec3, x: Vec3, y: Vec3, radius: f64, from: f64) -> [Vec3; 3] {
        super::circle_points(of(c), of(x), of(y), radius, from).map(|[x, y, z]| Vec3::new(x, y, z))
    }

    /// The arc of radius `radius` that rounds the corner at `corner` between the segments running
    /// to `far_a` and `far_b`, tangent to both: its end on the first segment, its middle point and
    /// its end on the second, and the length each segment loses.
    pub fn corner_round(
        corner: Vec3,
        far_a: Vec3,
        far_b: Vec3,
        radius: f64,
    ) -> Result<([Vec3; 3], f64), NoCorner> {
        let (arc, setback) = super::corner_round(of(corner), of(far_a), of(far_b), radius)?;
        Ok((arc.map(|[x, y, z]| Vec3::new(x, y, z)), setback))
    }

    /// [`corner_round`], returning [`NoCorner::OutOfRange`] when either leg is no longer than the
    /// required setback.
    pub fn corner_round_fit(
        corner: Vec3,
        far_a: Vec3,
        far_b: Vec3,
        radius: f64,
    ) -> Result<([Vec3; 3], f64), NoCorner> {
        let (arc, setback) = super::corner_round_fit(of(corner), of(far_a), of(far_b), radius)?;
        Ok((arc.map(|[x, y, z]| Vec3::new(x, y, z)), setback))
    }

    /// Whether `a` and `b` are finite and strictly farther apart than `min_dist`.
    pub fn distinct_points(a: Vec3, b: Vec3, min_dist: f64) -> bool {
        super::distinct_points(of(a), of(b), min_dist)
    }

    /// The three solver operands of a 2D arc's circle through its sketch frame.
    pub fn arc_circle_points(c: [f64; 2], start: [f64; 2], plane: &Plane) -> [Vec3; 3] {
        super::frame_arc_circle_points(
            c,
            start,
            plane.origin.into(),
            plane.x.into(),
            plane.y.into(),
        )
        .map(|[x, y, z]| Vec3::new(x, y, z))
    }

    /// The normal of an orthonormal plane.
    pub fn plane_normal(plane: &Plane) -> Vec3 {
        let [x, y, z] = super::frame_normal(plane.x.into(), plane.y.into());
        Vec3::new(x, y, z)
    }

    /// A point of the sketch through its orthonormal plane.
    pub fn plane_point(plane: &Plane, point: Vec2) -> Vec3 {
        let [x, y, z] = super::frame_point(
            plane.origin.into(),
            plane.x.into(),
            plane.y.into(),
            [point.x, point.y],
        );
        Vec3::new(x, y, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3-4-5 direction has sine 3/5 against +Y, so weight 10 gives 6. Reversing the order
    /// reverses the sign, parallel lines give zero, and the coordinate axes give ±10.
    #[test]
    fn line_direction_residual_keeps_sine_sign_and_undefined_directions() {
        let a = [Vec2::ZERO, Vec2::new(3.0, 4.0)];
        let b = [Vec2::new(7.0, 8.0), Vec2::new(7.0, 10.0)];
        assert_eq!(line_direction_residual(a, b, 10.0), 6.0);
        assert_eq!(line_direction_residual(b, a, 10.0), -6.0);
        assert_eq!(
            line_direction_residual(a, [Vec2::new(1.0, 2.0), Vec2::new(7.0, 10.0)], 10.0),
            0.0
        );
        assert_eq!(
            line_direction_residual([Vec2::ZERO, Vec2::X], [Vec2::ZERO, Vec2::Y], 10.0),
            10.0
        );
        assert_eq!(
            line_direction_residual([Vec2::ZERO, Vec2::Y], [Vec2::ZERO, Vec2::X], 10.0),
            -10.0
        );
        for end in [
            Vec2::ZERO,
            Vec2::new(crate::vec_geom::EPS, 0.0),
            Vec2::new(f64::NAN, 0.0),
            Vec2::new(f64::INFINITY, 0.0),
        ] {
            assert_eq!(
                line_direction_residual([Vec2::ZERO, end], b, 10.0),
                f64::INFINITY
            );
            assert_eq!(
                line_direction_residual(b, [Vec2::ZERO, end], 10.0),
                f64::INFINITY
            );
        }
    }

    #[test]
    fn arc_midpoint_vanishes_on_chord_bisector_and_gives_signed_offset() {
        let s = V::<f64>::of([0.0, 0.0, 0.0]);
        let e = V::<f64>::of([6.0, 8.0, 0.0]);
        let m_mid = V::<f64>::of([3.0 - 4.0, 4.0 + 3.0, 2.5]);
        assert!(arc_midpoint(s, m_mid, e).abs() < 1e-12);

        let dir = unit(e - s);
        let m_plus = m_mid + dir.scale(1.75);
        assert!((arc_midpoint(s, m_plus, e) - 1.75).abs() < 1e-12);
        let m_minus = m_mid - dir.scale(2.25);
        assert!((arc_midpoint(s, m_minus, e) + 2.25).abs() < 1e-12);
    }

    #[test]
    fn arc_midpoint_dual_derivatives_match_central_differences() {
        let pts = [[1.2, -0.7, 3.4], [2.8, 1.9, -0.5], [5.1, 2.3, 4.6]];
        let v_dual = |k: usize| {
            let p = pts[k];
            V {
                x: Dual::var(p[0], 3 * k),
                y: Dual::var(p[1], 3 * k + 1),
                z: Dual::var(p[2], 3 * k + 2),
            }
        };
        let dual = arc_midpoint(v_dual(0), v_dual(1), v_dual(2));
        let plain = arc_midpoint(
            V::<f64>::of(pts[0]),
            V::<f64>::of(pts[1]),
            V::<f64>::of(pts[2]),
        );
        assert!((dual.v - plain).abs() < 1e-12);

        let h = 1e-7;
        for k in 0..3 {
            for axis in 0..3 {
                let mut plus = pts;
                let mut minus = pts;
                plus[k][axis] += h;
                minus[k][axis] -= h;
                let fd = (arc_midpoint(
                    V::<f64>::of(plus[0]),
                    V::<f64>::of(plus[1]),
                    V::<f64>::of(plus[2]),
                ) - arc_midpoint(
                    V::<f64>::of(minus[0]),
                    V::<f64>::of(minus[1]),
                    V::<f64>::of(minus[2]),
                )) / (2.0 * h);
                assert!(
                    (dual.d[3 * k + axis] - fd).abs() < 1e-8,
                    "k={k} axis={axis}: {} vs {fd}",
                    dual.d[3 * k + axis]
                );
            }
        }
    }

    #[test]
    fn corner_round_fit_and_distinct_points_enforce_leg_and_distance_bounds() {
        let corner = V::<f64>::of([0.0, 0.0, 0.0]);
        let far_a = V::<f64>::of([10.0, 0.0, 0.0]);
        let far_b = V::<f64>::of([0.0, 10.0, 0.0]);
        let (arc, setback) = corner_round_fit(corner, far_a, far_b, 3.0).expect("fits");
        assert!((setback - 3.0).abs() < 1e-12);
        assert!((arc[0][0] - 3.0).abs() < 1e-12 && (arc[2][1] - 3.0).abs() < 1e-12);

        // Setback equal to or larger than a leg is rejected as OutOfRange.
        assert_eq!(
            corner_round_fit(corner, far_a, far_b, 10.0),
            Err(NoCorner::OutOfRange)
        );
        assert_eq!(
            corner_round_fit(corner, far_a, far_b, 12.0),
            Err(NoCorner::OutOfRange)
        );

        assert!(distinct_points(corner, V::of([0.0, 0.0, 1e-5]), 1e-6));
        assert!(!distinct_points(corner, V::of([0.0, 0.0, 1e-7]), 1e-6));
        assert!(!distinct_points(corner, V::of([f64::NAN, 0.0, 0.0]), 1e-6));
    }
}
