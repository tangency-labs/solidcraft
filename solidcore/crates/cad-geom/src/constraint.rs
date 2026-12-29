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

/// The length of the arc from `s` through `m` to `e`. The angle at `m` between the two ends is half
/// a turn less half the arc's sweep, so this holds for arcs of more than half a turn too.
pub fn arc_length<T: Num>(s: V<T>, m: V<T>, e: V<T>) -> T {
    let (u, v) = (s - m, m - e);
    circumradius(s, m, e) * T::num(2.0) * u.cross(v).len().atan2(u.dot(v))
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

/// The mirror image of `p` across the plane through `origin` with the unit `normal`.
pub fn across_plane<T: Num>(p: V<T>, origin: V<T>, normal: V<T>) -> V<T> {
    p - normal.scale(plane_distance(p, origin, normal) * T::num(2.0))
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

/// Residuals for a line from `start` to `end` perpendicular to a plane with unit `normal`:
/// `unit(end - start) x normal`, weighed by line length.
pub fn perpendicular_to_plane<T: Num>(start: V<T>, end: V<T>, normal: V<T>) -> [T; 3] {
    let u = end - start;
    unit(u).cross(normal).scale(weight(u.len())).xyz()
}

/// Residuals for an infinite line `(a, b)` coplanar with and tangent to the circle through
/// `(c0, c1, c2)`.
pub fn line_tangent_to_circle<T: Num>(a: V<T>, b: V<T>, c0: V<T>, c1: V<T>, c2: V<T>) -> [T; 3] {
    let center = circumcenter(c0, c1, c2);
    let n = unit((c1 - c0).cross(c2 - c0));
    let r = (c0 - center).len();
    let u = unit(b - a);
    [
        (a - center).dot(n),
        (b - center).dot(n),
        (center - a).cross(u).len() - r,
    ]
}

/// Residuals for a line end `near` lying on the circle through `(c0, c1, c2)` with the line
/// `near -> far` tangent to that circle at `near`.
pub fn line_end_tangent_to_circle<T: Num>(
    near: V<T>,
    far: V<T>,
    c0: V<T>,
    c1: V<T>,
    c2: V<T>,
) -> [T; 4] {
    let center = circumcenter(c0, c1, c2);
    let n = unit((c1 - c0).cross(c2 - c0));
    let [h, radial] = point_on_circle(near, c0, c1, c2);
    let dir = far - near;
    let (u, w) = (unit(dir), weight(dir.len()));
    [h, radial, u.dot(n) * w, u.dot(unit(near - center)) * w]
}

/// Residuals for an end `near` (with adjacent point `far`) lying on the infinite line
/// `(la, lb)` and leaving along it.
pub fn direction_tangent_to_line<T: Num>(near: V<T>, far: V<T>, la: V<T>, lb: V<T>) -> [T; 6] {
    let on_line = point_on_line(near, la, lb);
    let dir = far - near;
    let align = unit(dir)
        .cross(unit(lb - la))
        .scale(weight(dir.len()))
        .xyz();
    [
        on_line[0], on_line[1], on_line[2], align[0], align[1], align[2],
    ]
}

/// Unit tangent direction of the circular arc `(s, m, e)` at its start (`arc_end == 0`) or end.
fn arc_end_tangent<T: Num>(s: V<T>, m: V<T>, e: V<T>, arc_end: usize) -> V<T> {
    let at = if arc_end == 0 { s } else { e };
    let n = (m - s).cross(e - s);
    let center = circumcenter(s, m, e);
    unit(n.cross(at - center))
}

/// Residuals for a 3-point arc `(s, m, e)` whose end `arc_end` (`0` for start, else end) lies
/// on the infinite line `(la, lb)` and is tangent to it there.
pub fn arc_end_tangent_to_line<T: Num>(
    s: V<T>,
    m: V<T>,
    e: V<T>,
    arc_end: usize,
    la: V<T>,
    lb: V<T>,
) -> [T; 6] {
    let at = if arc_end == 0 { s } else { e };
    let on_line = point_on_line(at, la, lb);
    let ta = arc_end_tangent(s, m, e, arc_end);
    let align = ta.cross(unit(lb - la)).scale(weight((e - s).len())).xyz();
    [
        on_line[0], on_line[1], on_line[2], align[0], align[1], align[2],
    ]
}

/// Residuals for a 3-point arc `(s, m, e)` whose end `arc_end` lies on the circle
/// `(c0, c1, c2)` and shares a tangent line with it there.
pub fn arc_end_tangent_to_circle<T: Num>(
    s: V<T>,
    m: V<T>,
    e: V<T>,
    arc_end: usize,
    c0: V<T>,
    c1: V<T>,
    c2: V<T>,
) -> [T; 5] {
    let at = if arc_end == 0 { s } else { e };
    let [h, radial] = point_on_circle(at, c0, c1, c2);
    let ta = arc_end_tangent(s, m, e, arc_end);
    let nb = (c1 - c0).cross(c2 - c0);
    let cb = circumcenter(c0, c1, c2);
    let tb = unit(nb.cross(at - cb));
    let align = ta.cross(tb).scale(weight((e - s).len())).xyz();
    [h, radial, align[0], align[1], align[2]]
}

/// Residuals for a line `(a, b)` lying on the plane `(origin, normal)`.
pub fn line_tangent_to_plane<T: Num>(a: V<T>, b: V<T>, origin: V<T>, normal: V<T>) -> [T; 2] {
    [
        plane_distance(a, origin, normal),
        plane_distance(b, origin, normal),
    ]
}

/// Residuals for an end `near` (with adjacent point `far`) lying on the plane
/// `(origin, normal)` with the direction `far - near` parallel to the plane.
pub fn direction_tangent_to_plane<T: Num>(
    near: V<T>,
    far: V<T>,
    origin: V<T>,
    normal: V<T>,
) -> [T; 2] {
    let dir = far - near;
    [
        plane_distance(near, origin, normal),
        unit(dir).dot(normal) * weight(dir.len()),
    ]
}

/// Residuals for a 3-point arc `(s, m, e)` whose end `arc_end` lies on the plane
/// `(origin, normal)` with its tangent there parallel to the plane.
pub fn arc_end_tangent_to_plane<T: Num>(
    s: V<T>,
    m: V<T>,
    e: V<T>,
    arc_end: usize,
    origin: V<T>,
    normal: V<T>,
) -> [T; 2] {
    let at = if arc_end == 0 { s } else { e };
    let ta = arc_end_tangent(s, m, e, arc_end);
    [
        plane_distance(at, origin, normal),
        ta.dot(normal) * weight((e - s).len()),
    ]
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

/// A residual's central finite difference, using its finite one-sided sample when
/// `one_sided` admits a trial at the boundary of the residual's domain. A boundary
/// trial with neither side available contributes zero rather than a non-finite derivative.
#[must_use]
pub fn finite_difference(at: f64, plus: f64, minus: f64, step: f64, one_sided: bool) -> f64 {
    if !one_sided {
        return (plus - minus) / (2.0 * step);
    }
    match (plus.is_finite(), minus.is_finite()) {
        (true, true) => (plus - minus) / (2.0 * step),
        (true, false) if at.is_finite() => (plus - at) / step,
        (false, true) if at.is_finite() => (at - minus) / step,
        _ => 0.0,
    }
}

/// Whether every null-space motion of a reduced constraint matrix leaves the linear
/// combination `axes` unchanged. `None` is a held coordinate; `pivots` gives each
/// reduced row's pivot column, and `entry` reads that row's coefficient in a column.
#[must_use]
pub fn linear_combination_is_determined(
    columns: usize,
    pivots: &[usize],
    tolerance: f64,
    axes: [(Option<usize>, f64); 2],
    entry: impl Fn(usize, usize) -> f64,
) -> bool {
    let axes = axes.map(|(column, coefficient)| {
        (
            column,
            column.and_then(|c| pivots.iter().position(|p| *p == c)),
            coefficient,
        )
    });
    (0..columns).filter(|c| !pivots.contains(c)).all(|f| {
        let change: f64 = axes
            .iter()
            .filter_map(|&(column, pivot, coefficient)| {
                let column = column?;
                // In the null vector for f, x_f = 1 and x_pivot(r) = -a[r, f].
                Some(coefficient * pivot.map_or_else(|| f64::from(column == f), |r| -entry(r, f)))
            })
            .sum();
        change.abs() <= tolerance
    })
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

    /// Three coordinate residuals holding a point at a line midpoint.
    pub fn midpoint<T: Num>(p: V<T>, a: V<T>, b: V<T>) -> [T; 3] {
        (p - (a + b).scale(T::num(0.5))).xyz()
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

    /// Squared distance from `p` to an infinite line (2 operands) or circle (3 operands).
    /// Returns `f64::INFINITY` for malformed operand lists or non-finite values.
    pub fn point_to_curve_distance_sq(p: Vec3, curve: &[Vec3]) -> f64 {
        let curve_v: Vec<V<f64>> = curve.iter().copied().map(of).collect();
        let res = point_on_curve(of(p), &curve_v);
        if res.iter().any(|v| !v.is_finite()) {
            return f64::INFINITY;
        }
        res.into_iter().map(|v| v * v).sum()
    }

    /// Absolute signed distance from `p` to the plane `(origin, normal)`.
    pub fn plane_abs_distance(p: Vec3, origin: Vec3, normal: Vec3) -> f64 {
        super::plane_distance(of::<f64>(p), of(origin), of(normal)).abs()
    }
}

/// Whether a feasible target correction made measurable progress. The positional
/// threshold is the caller's constraint acceptance tolerance, in the same units.
pub fn target_progress(
    points: impl IntoIterator<Item = (V<f64>, V<f64>, V<f64>)>,
    tolerance: f64,
) -> bool {
    let mut movement = 0.0;
    let mut old_cost = 0.0;
    let mut new_cost = 0.0;
    for (before, after, target) in points {
        let moved = after - before;
        let old = target - before;
        let new = target - after;
        movement += moved.dot(moved);
        old_cost += old.dot(old);
        new_cost += new.dot(new);
    }
    movement > tolerance * tolerance && new_cost < old_cost
}

/// Whether every point moves to its target by one shared vector (`moves`: each point with its
/// target), to `tolerance` (a length).
#[must_use]
pub fn one_translation(moves: &[([f64; 3], [f64; 3])], tolerance: f64) -> bool {
    let shift = |(from, to): &([f64; 3], [f64; 3])| V::<f64>::of(*to) - V::<f64>::of(*from);
    moves.first().is_none_or(|first| {
        let d = shift(first);
        moves.iter().all(|m| (shift(m) - d).len() <= tolerance)
    })
}

/// Up to four of `points` that fix a rigid shape through each point's distances to them: the
/// first, the one farthest from it, the one farthest from their line and the one farthest from
/// their plane, each only where it lies more than `tolerance` off the ones before (a line's
/// points give two, a flat shape's three). Indices into `points`.
#[must_use]
pub fn rigid_anchors(points: &[[f64; 3]], tolerance: f64) -> Vec<usize> {
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    let o = V::<f64>::of(first);
    let farthest = |score: &dyn Fn(V<f64>) -> f64| {
        points
            .iter()
            .enumerate()
            .map(|(i, p)| (score(V::of(*p) - o), i, *p))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(d, _, _)| *d > tolerance)
    };
    let mut out = vec![0];
    let Some((d, a, pa)) = farthest(&|q| q.len()) else {
        return out;
    };
    out.push(a);
    let u = (V::<f64>::of(pa) - o).scale(1.0 / d);
    let Some((_, b, pb)) = farthest(&|q| (q - u.scale(q.dot(u))).len()) else {
        return out;
    };
    out.push(b);
    let n = u.cross(V::<f64>::of(pb) - o);
    let n = n.scale(1.0 / n.len());
    if let Some((_, c, _)) = farthest(&|q| q.dot(n).abs()) {
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The residual 3x + 2 has slope 3, both centrally and at either end of its
    /// domain. A missing perturbation must not turn that finite slope into NaN.
    #[test]
    fn a_finite_residual_slope_survives_one_invalid_perturbation() {
        assert_eq!(finite_difference(8.0, 11.0, 5.0, 1.0, false), 3.0);
        assert_eq!(finite_difference(8.0, 11.0, 5.0, 1.0, true), 3.0);
        assert_eq!(finite_difference(8.0, 11.0, f64::INFINITY, 1.0, true), 3.0);
        assert_eq!(finite_difference(8.0, f64::NAN, 5.0, 1.0, true), 3.0);
        assert_eq!(
            finite_difference(8.0, f64::NAN, f64::INFINITY, 1.0, true),
            0.0
        );
        assert_eq!(
            finite_difference(f64::NAN, 11.0, f64::INFINITY, 1.0, true),
            0.0
        );
        assert!(finite_difference(8.0, 11.0, f64::INFINITY, 1.0, false).is_infinite());
    }

    /// x0 - x2 = 0 and x1 + 2x2 = 0 leave motion (1, -2, 1): 2x0 + x1
    /// stays fixed although x0 alone moves. A held coordinate contributes no motion.
    #[test]
    fn a_determined_combination_can_have_two_free_coordinates() {
        let rows = [[1.0, 0.0, -1.0], [0.0, 1.0, 2.0]];
        let entry = |row: usize, column: usize| rows[row][column];
        assert!(linear_combination_is_determined(
            3,
            &[0, 1],
            1e-12,
            [(Some(0), 2.0), (Some(1), 1.0)],
            entry,
        ));
        assert!(!linear_combination_is_determined(
            3,
            &[0, 1],
            1e-12,
            [(Some(0), 1.0), (None, 0.0)],
            entry,
        ));
        assert!(linear_combination_is_determined(
            3,
            &[0, 1],
            1e-12,
            [(None, 1.0), (Some(2), 0.0)],
            entry,
        ));
    }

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
    fn rigid_anchors_take_as_many_points_as_the_shape_spans() {
        let line = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [4.0, 0.0, 0.0]];
        assert_eq!(rigid_anchors(&line, 1e-9), vec![0, 2]);
        let flat = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [2.0, 1.0, 0.0],
        ];
        assert_eq!(rigid_anchors(&flat, 1e-9), vec![0, 1, 2]);
        // The farthest from the origin is (4, 0, 0), which gives the X axis. Off that axis (1, 1, 3)
        // is sqrt(10) away and (1, 2, 0) only 2, so it comes third; the plane through the three
        // is normal to (0, -3, 1), and (1, 2, 0) lies 6 off it, so it comes last.
        let solid = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [1.0, 2.0, 0.0],
            [1.0, 1.0, 3.0],
        ];
        assert_eq!(rigid_anchors(&solid, 1e-9), vec![0, 1, 3, 2]);
        assert_eq!(rigid_anchors(&[[1.0, 1.0, 1.0]; 3], 1e-9), vec![0]);
        assert!(rigid_anchors(&[], 1e-9).is_empty());
    }

    #[test]
    fn a_mirror_image_is_as_far_on_the_other_side() {
        let (o, n) = (V::<f64>::of([1.0, 1.0, 1.0]), V::<f64>::of([0.6, 0.0, 0.8]));
        // 5 from the plane, straight off a point on it.
        let foot = V::<f64>::of([1.8, 7.0, 0.4]);
        let image = across_plane(foot + n.scale(5.0), o, n);
        assert!((image - (foot - n.scale(5.0))).len() < 1e-12);
        assert!((across_plane(foot, o, n) - foot).len() < 1e-12);
    }

    #[test]
    fn an_arc_length_covers_less_and_more_than_half_a_turn() {
        // Radius 10 about (1, 2, 3) in a plane square to Y, from 0 to `sweep`.
        let at = |a: f64| V::<f64>::of([1.0 + 10.0 * det::cos(a), 2.0, 3.0 + 10.0 * det::sin(a)]);
        for degrees in [1.0_f64, 90.0, 180.0, 270.0, 359.0] {
            let sweep = degrees.to_radians();
            for middle in [0.5, 0.2] {
                let length = arc_length(at(0.0), at(sweep * middle), at(sweep));
                assert!((length - 10.0 * sweep).abs() < 1e-7, "{degrees}: {length}");
            }
        }
    }

    #[test]
    fn one_translation_needs_the_same_shift_for_every_point() {
        let moved = [
            ([0.0, 0.0, 0.0], [3.0, 4.0, 2.0]),
            ([0.0, 10.0, 0.0], [3.0, 14.0, 2.0]),
        ];
        assert!(one_translation(&moved, 1e-9));
        let turned = [
            ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            ([0.0, 10.0, 0.0], [-10.0, 0.0, 0.0]),
        ];
        assert!(!one_translation(&turned, 1e-9));
        assert!(one_translation(&[], 1e-9));
    }

    #[test]
    fn target_progress_accepts_partial_motion_but_rejects_stationary_or_worse_poses() {
        let before = V::<f64>::of([0.0, 0.0, 0.0]);
        let target = V::<f64>::of([3.0, 4.0, 0.0]);
        // Holding X still permits the Y target: squared error falls from 25 to 9.
        let partial = V::<f64>::of([0.0, 4.0, 0.0]);
        assert!(target_progress([(before, partial, target)], 1e-6));
        assert!(!target_progress([(before, before, target)], 1e-6));
        // Motion alone is insufficient: moving away increases squared error to 100.
        let away = V::<f64>::of([-3.0, -4.0, 0.0]);
        assert!(!target_progress([(before, away, target)], 1e-6));
        // Reaching an already-nearby target below the positional tolerance is noise.
        let nearby = V::<f64>::of([1e-8, 0.0, 0.0]);
        assert!(!target_progress([(before, nearby, nearby)], 1e-6));
        assert!(!target_progress([], 1e-6));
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

    fn check_jacobian_with_scales<const M: usize, const P: usize>(
        pts: [[f64; 3]; P],
        scale: impl Fn(&[V<f64>]) -> [f64; M],
        f_plain: impl Fn(&[V<f64>]) -> [f64; M],
        f_dual: impl Fn(&[V<Dual>]) -> [Dual; M],
    ) {
        let v_dual: Vec<V<Dual>> = (0..P)
            .map(|k| V {
                x: Dual::var(pts[k][0], 3 * k),
                y: Dual::var(pts[k][1], 3 * k + 1),
                z: Dual::var(pts[k][2], 3 * k + 2),
            })
            .collect();
        let v_plain: Vec<V<f64>> = pts.iter().copied().map(V::of).collect();
        let base_scale = scale(&v_plain);
        let duals = f_dual(&v_dual);
        let plains = f_plain(&v_plain);
        for (d, p) in duals.iter().zip(plains.iter()) {
            assert!((d.v - p).abs() < 1e-12, "value mismatch: {} vs {p}", d.v);
        }
        let h = 1e-7;
        for k in 0..P {
            for axis in 0..3 {
                let mut plus = pts;
                let mut minus = pts;
                plus[k][axis] += h;
                minus[k][axis] -= h;
                let vp: Vec<V<f64>> = plus.iter().copied().map(V::of).collect();
                let vm: Vec<V<f64>> = minus.iter().copied().map(V::of).collect();
                let sp = scale(&vp);
                let sm = scale(&vm);
                let rp = f_plain(&vp);
                let rm = f_plain(&vm);
                for i in 0..M {
                    let vp_frozen = rp[i] * (base_scale[i] / sp[i]);
                    let vm_frozen = rm[i] * (base_scale[i] / sm[i]);
                    let fd = (vp_frozen - vm_frozen) / (2.0 * h);
                    assert!(
                        (duals[i].d[3 * k + axis] - fd).abs() < 1e-6,
                        "row={i} k={k} axis={axis}: {} vs {fd}",
                        duals[i].d[3 * k + axis]
                    );
                }
            }
        }
    }

    #[test]
    fn perpendicular_to_plane_and_tangent_residuals_and_jacobians() {
        // 1. perpendicular_to_plane: vanishes along normal, matches FD off it.
        let n = V::<f64>::of([0.0, 0.0, 1.0]);
        let r = perpendicular_to_plane(V::of([1.0, 2.0, 0.0]), V::of([1.0, 2.0, 7.0]), n);
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        check_jacobian_with_scales(
            [[1.0, -2.0, 0.5], [2.5, 1.3, 4.2]],
            |p| [(p[1] - p[0]).len(); 3],
            |p| perpendicular_to_plane(p[0], p[1], V::of([0.0, 0.0, 1.0])),
            |p| perpendicular_to_plane(p[0], p[1], V::of([0.0, 0.0, 1.0])),
        );

        // 2. line_tangent_to_circle: line y = 5 tangent to circle radius 5 at origin in XY.
        let r = line_tangent_to_circle(
            V::<f64>::of([-4.0, 5.0, 0.0]),
            V::of([8.0, 5.0, 0.0]),
            V::of([5.0, 0.0, 0.0]),
            V::of([0.0, 5.0, 0.0]),
            V::of([-5.0, 0.0, 0.0]),
        );
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        check_jacobian_with_scales(
            [
                [-3.0, 6.2, 0.4],
                [7.1, 4.8, -0.3],
                [5.1, 0.2, 0.1],
                [-0.2, 4.9, -0.2],
                [-5.0, -0.1, 0.3],
            ],
            |_| [1.0; 3],
            |p| line_tangent_to_circle(p[0], p[1], p[2], p[3], p[4]),
            |p| line_tangent_to_circle(p[0], p[1], p[2], p[3], p[4]),
        );

        // 3. line_end_tangent_to_circle: end at (0, 5, 0), line along +X.
        let r = line_end_tangent_to_circle(
            V::<f64>::of([0.0, 5.0, 0.0]),
            V::of([6.0, 5.0, 0.0]),
            V::of([5.0, 0.0, 0.0]),
            V::of([0.0, 5.0, 0.0]),
            V::of([-5.0, 0.0, 0.0]),
        );
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        check_jacobian_with_scales(
            [
                [0.4, 5.2, 0.3],
                [6.1, 4.7, -0.5],
                [5.0, 0.1, -0.1],
                [-0.1, 5.0, 0.2],
                [-5.1, 0.0, 0.1],
            ],
            |p| {
                let w = (p[1] - p[0]).len();
                [1.0, 1.0, w, w]
            },
            |p| line_end_tangent_to_circle(p[0], p[1], p[2], p[3], p[4]),
            |p| line_end_tangent_to_circle(p[0], p[1], p[2], p[3], p[4]),
        );

        // 4. direction_tangent_to_line
        let r = direction_tangent_to_line(
            V::<f64>::of([4.0, 0.0, 0.0]),
            V::of([8.0, 0.0, 0.0]),
            V::of([0.0, 0.0, 0.0]),
            V::of([10.0, 0.0, 0.0]),
        );
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        check_jacobian_with_scales(
            [
                [4.1, 0.3, -0.2],
                [7.8, 0.9, 0.5],
                [0.1, -0.2, 0.1],
                [10.2, 0.4, -0.3],
            ],
            |p| {
                let w = (p[1] - p[0]).len();
                [1.0, 1.0, 1.0, w, w, w]
            },
            |p| direction_tangent_to_line(p[0], p[1], p[2], p[3]),
            |p| direction_tangent_to_line(p[0], p[1], p[2], p[3]),
        );

        // 5. arc_end_tangent_to_line: semicircle from (0,0,0) through (5,5,0) to (10,0,0)
        //    tangent to line along Y at start (0,0,0).
        let r = arc_end_tangent_to_line(
            V::<f64>::of([0.0, 0.0, 0.0]),
            V::of([5.0, 5.0, 0.0]),
            V::of([10.0, 0.0, 0.0]),
            0,
            V::of([0.0, -5.0, 0.0]),
            V::of([0.0, 5.0, 0.0]),
        );
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        check_jacobian_with_scales(
            [
                [0.2, 0.1, 0.3],
                [5.1, 4.9, -0.2],
                [9.8, 0.3, 0.4],
                [0.1, -4.8, -0.1],
                [-0.2, 5.2, 0.2],
            ],
            |p| {
                let w = (p[2] - p[0]).len();
                [1.0, 1.0, 1.0, w, w, w]
            },
            |p| arc_end_tangent_to_line(p[0], p[1], p[2], 0, p[3], p[4]),
            |p| arc_end_tangent_to_line(p[0], p[1], p[2], 0, p[3], p[4]),
        );

        // 6. arc_end_tangent_to_circle: arc ending at (5, 0, 0) vertical in XZ, tangent to
        //    horizontal circle in XY through (5,0,0), (0,5,0), (-5,0,0).
        let r = arc_end_tangent_to_circle(
            V::<f64>::of([5.0, 0.0, 0.0]),
            V::of([10.0, 5.0, 0.0]),
            V::of([15.0, 0.0, 0.0]),
            0,
            V::of([5.0, 0.0, 0.0]),
            V::of([0.0, 5.0, 0.0]),
            V::of([-5.0, 0.0, 0.0]),
        );
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        check_jacobian_with_scales(
            [
                [5.2, 0.1, 0.3],
                [10.1, 4.8, -0.4],
                [14.9, -0.2, 0.2],
                [5.1, -0.2, 0.1],
                [0.2, 5.1, -0.2],
                [-4.9, 0.3, 0.1],
            ],
            |p| {
                let w = (p[2] - p[0]).len();
                [1.0, 1.0, w, w, w]
            },
            |p| arc_end_tangent_to_circle(p[0], p[1], p[2], 0, p[3], p[4], p[5]),
            |p| arc_end_tangent_to_circle(p[0], p[1], p[2], 0, p[3], p[4], p[5]),
        );

        // 7. tangent_to_plane variants
        let o = V::of([0.0, 0.0, 3.0]);
        let r = line_tangent_to_plane(V::of([1.0, 2.0, 3.0]), V::of([4.0, 5.0, 3.0]), o, n);
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        let r = direction_tangent_to_plane(V::of([1.0, 2.0, 3.0]), V::of([4.0, 5.0, 3.0]), o, n);
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        let r = arc_end_tangent_to_plane(
            V::of([0.0, 0.0, 3.0]),
            V::of([5.0, 0.0, 8.0]),
            V::of([10.0, 0.0, 3.0]),
            0,
            o,
            V::of([1.0, 0.0, 0.0]),
        );
        assert!(r.iter().all(|v| v.abs() < 1e-12));
        check_jacobian_with_scales(
            [[0.1, 0.2, 3.3], [5.2, -0.1, 7.8], [10.1, 0.3, 3.1]],
            |p| [1.0, (p[2] - p[0]).len()],
            |p| {
                arc_end_tangent_to_plane(
                    p[0],
                    p[1],
                    p[2],
                    0,
                    V::of([0.0, 0.0, 3.0]),
                    V::of([1.0, 0.0, 0.0]),
                )
            },
            |p| {
                arc_end_tangent_to_plane(
                    p[0],
                    p[1],
                    p[2],
                    0,
                    V::of([0.0, 0.0, 3.0]),
                    V::of([1.0, 0.0, 0.0]),
                )
            },
        );
    }
}
