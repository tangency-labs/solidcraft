//! The geometry of vectors and points ([`Vec2`], [`Vec3`], plain data in the record): dot and
//! cross products, lengths, distances, directions and interpolation, as methods for an
//! application's code (`use cad_geom::prelude::*`). Moved here unchanged from SolidCraft's
//! `crates/math`, operation for operation, so its results are bit-identical; the transcendentals
//! go through [`det`](crate::det), which calls the same `std` functions today.
use cad_values::{Vec2, Vec3};

use crate::UnitVec3;
use crate::det;

/// What two lengths or coordinates may differ by and still be taken as equal: the least length
/// [`Vec2Geom::normalized`] and [`Vec3Geom::normalized`] take a direction from.
pub const EPS: f64 = 1e-9;

/// The geometry of a 2D vector or point.
// `len` is the vector's length, not a count.
#[allow(clippy::len_without_is_empty)]
pub trait Vec2Geom {
    /// The dot product.
    fn dot(self, o: Vec2) -> f64;
    /// z component of the 3D cross product.
    fn cross(self, o: Vec2) -> f64;
    /// The length, by `hypot`.
    fn len(self) -> f64;
    /// The squared length.
    fn len2(self) -> f64;
    /// The distance to `o`, as [`Vec2Geom::len`] of the difference.
    fn dist(self, o: Vec2) -> f64;
    /// The unit vector by [`Vec2Geom::len`]: `None` unless the length is finite and above [`EPS`].
    fn normalized(self) -> Option<Vec2>;
    /// Rotated +90°.
    fn perp(self) -> Vec2;
    /// The angle from the x axis, `atan2(y, x)`.
    fn angle(self) -> f64;
    /// The unit vector at angle `a` from the x axis.
    fn from_angle(a: f64) -> Vec2;
    /// The point a fraction `t` of the way to `o`.
    fn lerp(self, o: Vec2, t: f64) -> Vec2;
    /// The length as the square root of the summed squares, `sqrt(x² + y²)`. [`Vec2Geom::len`]
    /// is `hypot`, which can differ from this in the last bit: code written with this form
    /// keeps it, so its results do not move.
    fn length(self) -> f64;
    /// The distance to `o`, as [`Vec2Geom::length`] of the difference.
    fn distance(self, o: Vec2) -> f64;
    /// The unit vector by [`Vec2Geom::length`]: `None` where the squared length is below
    /// [`UNIT_ZERO_SQ`], the vector itself where its squared length is within that of 1.
    fn unitized(self) -> Option<Vec2>;
    /// The unit vector by [`Vec2Geom::len`] (`hypot`), each component divided by it: `None`
    /// unless the length is finite and above `min_len`. [`Vec2Geom::normalized`] is `min_len`
    /// [`EPS`](EPS).
    fn unit_above(self, min_len: f64) -> Option<Vec2>;
    /// The angle between two directions, 0 to pi: `atan2(cross, dot)` without its sign.
    fn angle_between(self, o: Vec2) -> f64;
}

impl Vec2Geom for Vec2 {
    fn dot(self, o: Vec2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    fn cross(self, o: Vec2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    fn len(self) -> f64 {
        det::hypot(self.x, self.y)
    }
    fn len2(self) -> f64 {
        self.dot(self)
    }
    fn dist(self, o: Vec2) -> f64 {
        (self - o).len()
    }
    fn normalized(self) -> Option<Vec2> {
        let l = self.len();
        (l > EPS && l.is_finite()).then(|| self / l)
    }
    fn perp(self) -> Vec2 {
        Vec2::new(-self.y, self.x)
    }
    fn angle(self) -> f64 {
        det::atan2(self.y, self.x)
    }
    fn from_angle(a: f64) -> Vec2 {
        Vec2::new(det::cos(a), det::sin(a))
    }
    fn lerp(self, o: Vec2, t: f64) -> Vec2 {
        self + (o - self) * t
    }
    fn length(self) -> f64 {
        det::sqrt((self.x * self.x) + (self.y * self.y))
    }
    fn distance(self, o: Vec2) -> f64 {
        (self - o).length()
    }
    fn unitized(self) -> Option<Vec2> {
        let len_sq = (self.x * self.x) + (self.y * self.y);
        if len_sq < UNIT_ZERO_SQ {
            return None;
        }
        if (len_sq - 1.0).abs() > UNIT_ZERO_SQ {
            let len = det::sqrt(len_sq);
            return Some(Vec2::new(self.x / len, self.y / len));
        }
        Some(self)
    }
    fn unit_above(self, min_len: f64) -> Option<Vec2> {
        let l = self.len();
        (l.is_finite() && l > min_len).then(|| Vec2::new(self.x / l, self.y / l))
    }
    fn angle_between(self, o: Vec2) -> f64 {
        det::atan2(self.cross(o), self.dot(o)).abs()
    }
}

/// The squared length below which a vector has no direction for [`Vec2Geom::unitized`] and
/// [`Vec3Geom::unitized`], and how far from 1 a squared length may be and still be a unit's.
pub const UNIT_ZERO_SQ: f64 = 1.0e-24;

/// The geometry of a 3D vector or point.
// `len` is the vector's length, not a count.
#[allow(clippy::len_without_is_empty)]
pub trait Vec3Geom {
    /// Takes a [`Vec3`] or a [`UnitVec3`](crate::UnitVec3).
    fn dot(self, o: impl Into<Vec3>) -> f64;
    /// Takes a [`Vec3`] or a [`UnitVec3`](crate::UnitVec3).
    fn cross(self, o: impl Into<Vec3>) -> Vec3;
    /// The length, the square root of [`Vec3Geom::len2`].
    fn len(self) -> f64;
    /// The squared length.
    fn len2(self) -> f64;
    /// The distance to `o`, as [`Vec3Geom::len`] of the difference.
    fn dist(self, o: Vec3) -> f64;
    /// The unit vector by [`Vec3Geom::len`]: `None` unless the length is finite and above [`EPS`].
    fn normalized(self) -> Option<Vec3>;
    /// The point a fraction `t` of the way to `o`.
    fn lerp(self, o: Vec3, t: f64) -> Vec3;
    /// The smaller of each component (`f64::min`).
    fn min(self, o: Vec3) -> Vec3;
    /// The larger of each component (`f64::max`).
    fn max(self, o: Vec3) -> Vec3;
    /// Any unit vector perpendicular to `self` (which should be non-zero).
    fn any_perp(self) -> Vec3;
    /// Distance from this point to the segment `a`–`b`.
    fn dist_to_segment(self, a: Vec3, b: Vec3) -> f64;
    /// This vector scaled to length 1 ([`UnitVec3::new`]).
    fn unit(self) -> Option<UnitVec3>;
    /// The length, [`Vec3Geom::len`] under the name code ported from a kernel wrote it with.
    fn length(self) -> f64;
    /// The distance to `o`, as the square root of the squared distance.
    fn distance(self, o: Vec3) -> f64;
    /// The unit vector: `None` where the squared length is below [`UNIT_ZERO_SQ`], the vector
    /// itself where its squared length is within that of 1.
    fn unitized(self) -> Option<Vec3>;
    /// The unit vector as the vector times `1.0 / length` (the [`Vec3Geom::length`] form):
    /// `None` unless the length is finite and above zero. A divide by the length rounds
    /// differently in the last bit.
    fn unit_by_reciprocal(self) -> Option<Vec3>;
}

impl Vec3Geom for Vec3 {
    fn dot(self, o: impl Into<Vec3>) -> f64 {
        let o = o.into();
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    fn cross(self, o: impl Into<Vec3>) -> Vec3 {
        let o = o.into();
        Vec3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    fn len(self) -> f64 {
        det::sqrt(self.len2())
    }
    fn len2(self) -> f64 {
        self.dot(self)
    }
    fn dist(self, o: Vec3) -> f64 {
        (self - o).len()
    }
    fn normalized(self) -> Option<Vec3> {
        let l = self.len();
        (l > EPS && l.is_finite()).then(|| self / l)
    }
    fn lerp(self, o: Vec3, t: f64) -> Vec3 {
        self + (o - self) * t
    }
    fn min(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    fn max(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
    fn any_perp(self) -> Vec3 {
        let a = if self.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        self.cross(a).normalized().unwrap_or(Vec3::Z)
    }
    fn dist_to_segment(self, a: Vec3, b: Vec3) -> f64 {
        let ab = b - a;
        let l2 = ab.len2();
        let t = if l2 > 0.0 {
            ((self - a).dot(ab) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.dist(a + ab * t)
    }
    fn unit(self) -> Option<UnitVec3> {
        UnitVec3::new(self)
    }
    fn length(self) -> f64 {
        det::sqrt((self.x * self.x) + (self.y * self.y) + (self.z * self.z))
    }
    fn distance(self, o: Vec3) -> f64 {
        let d = self - o;
        det::sqrt((d.x * d.x) + (d.y * d.y) + (d.z * d.z))
    }
    fn unitized(self) -> Option<Vec3> {
        let len_sq = (self.x * self.x) + (self.y * self.y) + (self.z * self.z);
        if len_sq < UNIT_ZERO_SQ {
            return None;
        }
        if (len_sq - 1.0).abs() > UNIT_ZERO_SQ {
            let len = det::sqrt(len_sq);
            return Some(Vec3::new(self.x / len, self.y / len, self.z / len));
        }
        Some(self)
    }
    fn unit_by_reciprocal(self) -> Option<Vec3> {
        let n = self.length();
        (n.is_finite() && n > 0.0).then(|| self * (1.0 / n))
    }
}

/// Cosine of the angle between two planar vectors and its derivatives
/// with respect to the first and second vector, in that order. The caller
/// supplies the product of lengths below which it clamps the denominator.
/// At the clamp the derivative is ambiguous.
#[must_use]
pub fn cosine_with_gradient(u: Vec2, v: Vec2, min_product: f64) -> Option<(f64, Vec2, Vec2)> {
    let (lu, lv) = (u.len(), v.len());
    let scale = lu * lv;
    if !(scale > min_product && scale > 0.0 && scale.is_finite()) {
        return None;
    }
    let cos = u.dot(v) / scale;
    let du = v / scale - u * (cos / (lu * lu));
    let dv = u / scale - v * (cos / (lv * lv));
    (cos.is_finite() && du.is_finite() && dv.is_finite()).then_some((cos, du, dv))
}

/// The squared length under which a line's direction is taken as no direction.
const NO_DIRECTION_SQ: f64 = 1.0e-24;

/// The two points at distance `offset` from `point` along each coordinate axis.
#[must_use]
pub fn axis_offset_points(point: Vec3, offset: f64) -> [Vec3; 6] {
    let x = Vec3::X * offset;
    let y = Vec3::Y * offset;
    let z = Vec3::Z * offset;
    [
        point - x,
        point + x,
        point - y,
        point + y,
        point - z,
        point + z,
    ]
}

/// A point's distance to a polyline: the nearest of its segments' own distances.
#[must_use]
pub fn polyline_distance(point: Vec3, points: &[Vec3]) -> f64 {
    points
        .windows(2)
        .map(|w| {
            let [a, b] = w else { return f64::INFINITY };
            point.dist_to_segment(*a, *b)
        })
        .fold(f64::INFINITY, f64::min)
}

/// How far a point set has moved from a polyline: the farthest any of its points lies from
/// the polyline (one way - the moving set's own extent against where it went).
#[must_use]
pub fn moved_distance(from: &[Vec3], to: &[Vec3]) -> f64 {
    from.iter()
        .map(|p| polyline_distance(*p, to))
        .fold(0.0, f64::max)
}

/// The distance of `point` from the line through `line_point` along `line_dir` (not necessarily
/// a unit vector): its distance from its foot on the line. A direction whose squared length is
/// below `1e-24` is no direction, and the line's start is the foot. Numbers that are not finite
/// give a distance that is not finite.
#[must_use]
pub fn line_point_distance(line_point: Vec3, line_dir: Vec3, point: Vec3) -> f64 {
    let along = line_dir.dot(line_dir);
    let param = if along < NO_DIRECTION_SQ {
        0.0
    } else {
        (point - line_point).dot(line_dir) / along
    };
    let foot = line_point + line_dir * param;
    foot.distance(point)
}

/// How far `point` lies at most from the point at the parameters `uv` of a surface that is carried
/// on straight past its ends: `at` is its point at the parameters `held` on it, and `along` its
/// first derivatives there. The distance to `at`, and the way from there to `uv`, each parameter on
/// its own.
#[must_use]
pub fn distance_carried_on(
    point: Vec3,
    at: Vec3,
    along: [Vec3; 2],
    uv: [f64; 2],
    held: [f64; 2],
) -> f64 {
    at.distance(point)
        + (uv[0] - held[0]).abs() * along[0].length()
        + (uv[1] - held[1]).abs() * along[1].length()
}

/// The point of the line through `through` along `axis` nearest the line of the ray from
/// `origin` along `direction`, no farther than `reach` from `through`: where a pointer's ray
/// through the view crosses an axis line drawn through a point. `axis` and `direction` need not
/// be unit. `None` for an axis or a direction of no length ([`Vec3Geom::normalized`]), for an
/// axis whose direction is within `end_on` of the ray's (the absolute cosine of the angle
/// between them is `end_on` or more: the axis is seen end on, as a dot), and for numbers that
/// are not finite.
///
/// With unit `a` and `d`, `c = a·d` and `w = through - origin`, the squared distance
/// `|w + s·a - t·d|²` is least where `s = (c·(d·w) - a·w) / (1 - c²)`; `s` is held to
/// `[-reach, reach]`.
#[must_use]
pub fn axis_line_nearest_ray(
    through: Vec3,
    axis: Vec3,
    origin: Vec3,
    direction: Vec3,
    end_on: f64,
    reach: f64,
) -> Option<Vec3> {
    let a = axis.normalized()?;
    let d = direction.normalized()?;
    let c = a.dot(d);
    // Also refuses a cosine that is not finite, and an `end_on` that is not a number.
    if !c.is_finite() || end_on.is_nan() || c.abs() >= end_on {
        return None;
    }
    let w = through - origin;
    let s = (c * d.dot(w) - a.dot(w)) / (1.0 - c * c);
    (s.is_finite() && reach.is_finite()).then(|| through + a * s.clamp(-reach.abs(), reach.abs()))
}

/// The key of the point of `points` nearest `to` (each given with its key): of points equally
/// near, the first; points whose distance is not finite are passed over. None when none is left.
#[must_use]
pub fn nearest_point<K>(points: impl IntoIterator<Item = (K, Vec3)>, to: Vec3) -> Option<K> {
    let mut best: Option<(f64, K)> = None;
    for (key, p) in points {
        let away = p.dist(to);
        if away.is_finite() && best.as_ref().is_none_or(|(least, _)| away < *least) {
            best = Some((away, key));
        }
    }
    best.map(|(_, key)| key)
}

/// The point of the runs of points `lines` nearest `to`: each run is a line through its points
/// in order, and the nearest point of its nearest piece is the answer. Pieces whose squared length
/// is below `1e-24` have no direction and are passed over. None when no run has a piece with
/// length, or when no piece's distance from `to` is finite. Of pieces equally near, the first.
#[must_use]
pub fn nearest_on_polylines(lines: &[Vec<Vec2>], to: Vec2) -> Option<Vec2> {
    nearest_piece(lines, to).map(|(foot, _)| foot)
}

/// Where a mark for `to` stands square on the runs of points `lines`: the point of them nearest
/// `to` ([`nearest_on_polylines`]), and the unit normal there of the piece it is on, on `to`'s
/// side. A `to` no more than `level` off the straight line through that piece, as one past the end
/// of a run can be, is on neither side of it: the normal is then the one that points along `or`.
#[must_use]
pub fn seat_on_polylines(
    lines: &[Vec<Vec2>],
    to: Vec2,
    level: f64,
    or: Vec2,
) -> Option<(Vec2, Vec2)> {
    let (foot, run) = nearest_piece(lines, to)?;
    let normal = run.unit_above(0.0)?.perp();
    let off = (to - foot).dot(normal);
    let side = if off.abs() > level {
        off
    } else {
        or.dot(normal)
    };
    let normal = if side < 0.0 { normal * -1.0 } else { normal };
    Some((foot, normal))
}

/// The point of `lines` nearest `to`, as [`nearest_on_polylines`] finds it, and the piece it is
/// on, from its start to its end.
fn nearest_piece(lines: &[Vec<Vec2>], to: Vec2) -> Option<(Vec2, Vec2)> {
    let mut best: Option<(f64, Vec2, Vec2)> = None;
    for line in lines {
        for (a, b) in line.iter().zip(line.iter().skip(1)) {
            let run = *b - *a;
            let along = run.dot(run);
            if along.is_nan() || along < NO_DIRECTION_SQ {
                continue;
            }
            let foot = *a + run * ((to - *a).dot(run) / along).clamp(0.0, 1.0);
            let away = foot.dist(to);
            if away.is_finite() && best.is_none_or(|(least, ..)| away < least) {
                best = Some((away, foot, run));
            }
        }
    }
    best.map(|(_, foot, run)| (foot, run))
}

/// Runs of a polyline outside a rectangle given by its corners in order, with
/// `gap` extra space on all sides. The boundary itself can be drawn. An empty
/// rectangle or one with a side too short to give a direction cuts nothing.
#[must_use]
pub fn polyline_outside_rect(
    points: &[Vec2],
    [origin, right, _, top]: [Vec2; 4],
    gap: f64,
) -> Vec<Vec<Vec2>> {
    let (width, height) = (right - origin, top - origin);
    let (Some(u), Some(v)) = (width.normalized(), height.normalized()) else {
        return vec![points.to_vec()];
    };
    let axes = [(u, width.len() + gap), (v, height.len() + gap)];
    // Liang–Barsky in the rectangle's own axes. Both ends can be outside
    // while the middle of a single segment crosses the entire rectangle.
    let inside = |a: Vec2, b: Vec2| {
        let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
        for (axis, high) in axes {
            let from = (a - origin).dot(axis);
            let delta = (b - a).dot(axis);
            if delta == 0.0 {
                if from <= -gap || from >= high {
                    return None;
                }
                continue;
            }
            let t0 = (-gap - from) / delta;
            let t1 = (high - from) / delta;
            enter = enter.max(t0.min(t1));
            exit = exit.min(t0.max(t1));
            if enter >= exit {
                return None;
            }
        }
        Some((enter, exit))
    };
    let mut runs: Vec<Vec<Vec2>> = Vec::new();
    let mut keep = |a, b| {
        if a != b {
            if let Some(run) = runs.last_mut()
                && run.last() == Some(&a)
            {
                run.push(b);
            } else {
                runs.push(vec![a, b]);
            }
        }
    };
    for (&a, &b) in points.iter().zip(points.iter().skip(1)) {
        if let Some((enter, exit)) = inside(a, b) {
            if enter > 0.0 {
                keep(a, a.lerp(b, enter));
            }
            if exit < 1.0 {
                keep(a.lerp(b, exit), b);
            }
        } else {
            keep(a, b);
        }
    }
    runs
}

/// The point `t` along the ray from `origin` along `dir`: `origin + dir * t` (`t` is the distance
/// for a unit `dir`; [`crate::vector::distance_along`] gives it back). Numbers that are not finite
/// give a point that is not finite.
#[must_use]
pub fn ray_point(origin: Vec3, dir: Vec3, t: f64) -> Vec3 {
    origin + dir * t
}

/// Whether the unit directions `a` and `b` point the same way: `a · b > 1 - cos_tol`. `false`
/// when either has a NaN.
#[must_use]
pub fn same_way(a: Vec3, b: Vec3, cos_tol: f64) -> bool {
    a.dot(b) > 1.0 - cos_tol
}

/// How far the box `min`..`max` reaches along `direction` from `origin`, as `[low, high]`: on each
/// axis the bound farther along `direction` adds to `high` and the other to `low`, the products
/// `(bound - origin) * direction` summed axis by axis. Numbers that are not finite give sums that
/// are not finite, or NaN.
#[must_use]
pub fn span_along(min: Vec3, max: Vec3, origin: Vec3, direction: Vec3) -> [f64; 2] {
    let (mut low, mut high) = (0.0, 0.0);
    for (lo, hi, o, d) in [
        (min.x, max.x, origin.x, direction.x),
        (min.y, max.y, origin.y, direction.y),
        (min.z, max.z, origin.z, direction.z),
    ] {
        let ends = [(lo - o) * d, (hi - o) * d];
        low += ends[0].min(ends[1]);
        high += ends[0].max(ends[1]);
    }
    [low, high]
}

/// Where the line through `p` along `dir` (any length but zero) meets the straight lines `lines`
/// furthest from `p` each way, `p` itself being the nearest either end can be: the stretch of that
/// line the lines span through `p`, so that what starts past its end starts clear of them all. A
/// line along `dir` meets it nowhere. None when `dir` has no length or a number is not finite.
#[must_use]
pub fn span_through(lines: &[[Vec2; 2]], p: Vec2, dir: Vec2) -> Option<[Vec2; 2]> {
    let length = det::hypot(dir.x, dir.y);
    if !(length > 0.0 && length.is_finite() && p.x.is_finite() && p.y.is_finite()) {
        return None;
    }
    let (ux, uy) = (dir.x / length, dir.y / length);
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    for [a, b] in lines {
        let (ex, ey) = (b.x - a.x, b.y - a.y);
        let across = ux * ey - uy * ex;
        if across.abs() <= 1e-12 * det::hypot(ex, ey) {
            continue;
        }
        let (wx, wy) = (a.x - p.x, a.y - p.y);
        // p + t u = a + s e, solved for t along the line and s along the piece.
        let t = (wx * ey - wy * ex) / across;
        let s = (wx * uy - wy * ux) / across;
        if t.is_finite() && (-1e-9..=1.0 + 1e-9).contains(&s) {
            low = low.min(t);
            high = high.max(t);
        }
    }
    Some([
        Vec2::new(p.x + ux * low, p.y + uy * low),
        Vec2::new(p.x + ux * high, p.y + uy * high),
    ])
}

/// How far `points` reach along `dir` (any length but zero) from the middle of `a` and `b`, as
/// `[low, high]`: never above 0 and never below it. None when `dir` has no length or a number is not
/// finite.
#[must_use]
pub fn reach_from_middle(points: &[Vec2], a: Vec2, b: Vec2, dir: Vec2) -> Option<[f64; 2]> {
    let length = det::hypot(dir.x, dir.y);
    if !(length > 0.0 && length.is_finite()) {
        return None;
    }
    let (ux, uy) = (dir.x / length, dir.y / length);
    let (mx, my) = ((a.x + b.x) * 0.5, (a.y + b.y) * 0.5);
    let (mut low, mut high) = (0.0_f64, 0.0_f64);
    for p in points {
        let d = (p.x - mx) * ux + (p.y - my) * uy;
        if !d.is_finite() {
            return None;
        }
        low = low.min(d);
        high = high.max(d);
    }
    Some([low, high])
}

/// The unit direction text set along the line from `a` to `b` on paper runs in, so that it reads
/// from below or from the right: the line's own direction, or the opposite one when that points
/// left (beyond [`EPS`]) or straight down. `None` when the ends are not [`EPS`] apart.
#[must_use]
pub fn reading_way(a: Vec2, b: Vec2) -> Option<Vec2> {
    let along = (b - a).normalized()?;
    Some(
        if along.x < -EPS || (along.x.abs() <= EPS && along.y < 0.0) {
            -along
        } else {
            along
        },
    )
}

/// The point `length` from `from` towards `to`: where an arrow of a fixed length drawn from
/// `from` at `to` ends (a widget's arrow on the screen, its length in pixels). `from` itself when
/// `to` is not [`EPS`] away from it or a number is not finite.
#[must_use]
pub fn point_toward(from: Vec2, to: Vec2, length: f64) -> Vec2 {
    match (to - from).normalized() {
        Some(way) if length.is_finite() => from + way * length,
        _ => from,
    }
}

/// The unit directions leaving a run of points at its two ends, `(first, last)`, along its end
/// segments. `chord` (from the first point towards the last) stands in where an end segment has no
/// length or there is none.
pub fn end_directions(points: &[Vec2], chord: Vec2) -> (Vec2, Vec2) {
    let first = match points {
        [a, b, ..] => (*a - *b).normalized(),
        _ => None,
    };
    let last = match points {
        [.., a, b] => (*b - *a).normalized(),
        _ => None,
    };
    (first.unwrap_or(chord * -1.0), last.unwrap_or(chord))
}

/// `p` turned about `centre` by `quarters` quarter turns anticlockwise (3 is one clockwise),
/// exactly: its offset from `centre` swapped and negated, with no trigonometry. Two quarter turns
/// mirror `p` through `centre`.
#[must_use]
pub fn turned_quarters(p: Vec2, centre: Vec2, quarters: u8) -> Vec2 {
    let d = p - centre;
    match quarters % 4 {
        0 => p,
        1 => centre + Vec2::new(-d.y, d.x),
        2 => centre + Vec2::new(-d.x, -d.y),
        _ => centre + Vec2::new(d.y, -d.x),
    }
}

/// `by` split into its part along the line from `a` to `b` and its part square to it: how far a
/// point on the line slides along it, and how far the line itself moves sideways. The two add up
/// to `by`. None for a line whose ends are not apart.
#[must_use]
pub fn split_along(by: Vec2, a: Vec2, b: Vec2) -> Option<(Vec2, Vec2)> {
    let along = (b - a).normalized()?;
    let slide = along * by.dot(along);
    Some((slide, by - slide))
}

/// The scale and the turn (radians, anticlockwise positive, at most half a turn either way) about
/// `centre` that take `from` to `to`: how much a handle dragged from `from` to `to` stretches and
/// turns what it holds. None when either point is not apart from `centre`.
#[must_use]
pub fn scale_and_turn_about(centre: Vec2, from: Vec2, to: Vec2) -> Option<(f64, f64)> {
    let (a, b) = (from - centre, to - centre);
    let apart = |d: Vec2| d.len() > EPS && d.len().is_finite();
    (apart(a) && apart(b)).then(|| (b.len() / a.len(), det::atan2(a.cross(b), a.dot(b))))
}

/// `dir`, or its reverse when `to` lies behind `from` along it (by more than [`EPS`]): the way of
/// `dir` that points from `from` toward `to`. A `to` level with `from` keeps `dir`.
#[must_use]
pub fn toward(dir: Vec3, from: Vec3, to: Vec3) -> Vec3 {
    if (to - from).dot(dir) < -EPS {
        dir * -1.0
    } else {
        dir
    }
}

/// Whether a face whose unit normal is `normal` is seen side on along the unit direction `view`:
/// the cosine between them is at most `tol` either way.
#[must_use]
pub fn side_on(normal: Vec3, view: Vec3, tol: f64) -> bool {
    normal.dot(view).abs() <= tol
}

/// How far the points `points`, seen along the line from `start` to `end`, run along the stretch
/// between the two: the part of their span along the line that lies between `start` and `end`.
/// Negative when their span misses it. `None` when the stretch has no length or there are no points.
#[must_use]
pub fn run_along(start: Vec3, end: Vec3, points: &[Vec3]) -> Option<f64> {
    let along = (end - start).normalized()?;
    let length = (end - start).len();
    let at = points.iter().map(|p| (*p - start).dot(along));
    let (low, high) = at.fold(None, |span: Option<(f64, f64)>, at| {
        Some(span.map_or((at, at), |(l, h)| (l.min(at), h.max(at))))
    })?;
    Some(high.min(length) - low.max(0.0))
}

/// How many times as fast as `before` a curve goes on at `after`, its velocities either side of a
/// joint. `None` where it stands still on a side, or turns there by more than the angle whose
/// cosine is `least_cos`.
pub fn speed_ratio(before: Vec3, after: Vec3, least_cos: f64) -> Option<f64> {
    let (slow, fast) = (Vec3Geom::len(before), Vec3Geom::len(after));
    if !(slow > 0.0 && fast > 0.0) {
        return None;
    }
    (Vec3Geom::dot(before, after) / (slow * fast) >= least_cos).then_some(fast / slow)
}

/// The middle of a label set out from `anchor` along the unit `out`, each axis of `out` scaled by
/// the label's half size on that axis (`half`: half its width, half its height). Along an axis,
/// the middle of its nearest side sits on `anchor`: a detail or section letter past its mark.
#[must_use]
pub fn label_beyond(anchor: Vec2, out: Vec2, half: Vec2) -> Vec2 {
    anchor + Vec2::new(out.x * half.x, out.y * half.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_joint_has_a_speed_ratio_where_the_curve_runs_straight_on() {
        let v = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        assert_eq!(speed_ratio(v(2.0, 0.0), v(6.0, 0.0), 0.99), Some(3.0));
        // A quarter turn, a turn back, and a side that stands still.
        for after in [v(0.0, 6.0), v(-6.0, 0.0), v(0.0, 0.0)] {
            assert_eq!(speed_ratio(v(2.0, 0.0), after, 0.99), None);
        }
    }

    /// A handle dragged about a centre gives the stretch and the turn that take it there:
    /// anticlockwise positive, clockwise negative, half a turn at most; a point on the centre gives
    /// neither.
    #[test]
    fn a_drag_about_a_centre_gives_its_scale_and_turn() {
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
        let (c, from) = (Vec2::new(2.0, 1.0), Vec2::new(4.0, 1.0));
        let (s, t) = scale_and_turn_about(c, from, Vec2::new(2.0, 5.0)).unwrap();
        assert!(
            (s - 2.0).abs() < 1e-12 && (t - FRAC_PI_2).abs() < 1e-12,
            "{s} {t}"
        );
        let (s, t) = scale_and_turn_about(c, from, Vec2::new(3.0, 0.0)).unwrap();
        assert!(
            (s - 0.5f64.sqrt()).abs() < 1e-12 && (t + FRAC_PI_4).abs() < 1e-12,
            "clockwise: {s} {t}"
        );
        let (s, t) = scale_and_turn_about(c, from, Vec2::new(0.0, 1.0)).unwrap();
        assert!(
            (s - 1.0).abs() < 1e-12 && (t - PI).abs() < 1e-12,
            "half a turn: {s} {t}"
        );
        assert_eq!(
            scale_and_turn_about(c, from, from),
            Some((1.0, 0.0)),
            "no move"
        );
        assert_eq!(scale_and_turn_about(c, c, from), None);
        assert_eq!(scale_and_turn_about(c, from, c), None);
        assert_eq!(
            scale_and_turn_about(c, from, Vec2::new(f64::INFINITY, 1.0)),
            None
        );
    }

    /// A move splits into its part along a line and its part square to it, which add up to the
    /// move, whichever way the line runs; a line whose ends meet splits nothing.
    #[test]
    fn a_move_splits_along_and_across_a_line() {
        let (a, b) = (Vec2::new(1.0, 1.0), Vec2::new(5.0, 1.0));
        assert_eq!(
            split_along(Vec2::new(3.0, -2.0), a, b),
            Some((Vec2::new(3.0, 0.0), Vec2::new(0.0, -2.0)))
        );
        assert_eq!(
            split_along(Vec2::new(3.0, -2.0), b, a),
            Some((Vec2::new(3.0, 0.0), Vec2::new(0.0, -2.0))),
            "either way along"
        );
        let (slide, side) =
            split_along(Vec2::new(2.0, 0.0), Vec2::ZERO, Vec2::new(1.0, 1.0)).unwrap();
        assert!((slide - Vec2::new(1.0, 1.0)).len() < 1e-12, "{slide:?}");
        assert!((side - Vec2::new(1.0, -1.0)).len() < 1e-12, "{side:?}");
        assert_eq!(split_along(Vec2::new(1.0, 0.0), a, a), None);
    }

    /// A point turned about a centre by quarter turns lands exactly where each turn puts it, even
    /// where a turn by an angle would round (0.1 and 0.2 are not binary fractions); a whole turn
    /// leaves it, and two half turns bring a mirrored point back.
    #[test]
    fn a_point_turns_about_a_centre_by_exact_quarter_turns() {
        let (p, c) = (Vec2::new(5.0, 3.0), Vec2::new(2.0, 1.0));
        assert_eq!(turned_quarters(p, c, 0), p);
        assert_eq!(turned_quarters(p, c, 1), Vec2::new(0.0, 4.0));
        assert_eq!(
            turned_quarters(p, c, 2),
            Vec2::new(-1.0, -1.0),
            "mirrored through the centre"
        );
        assert_eq!(
            turned_quarters(p, c, 3),
            Vec2::new(4.0, -2.0),
            "one clockwise"
        );
        assert_eq!(turned_quarters(p, c, 4), p, "a whole turn");
        assert_eq!(turned_quarters(turned_quarters(p, c, 2), c, 2), p);
        assert_eq!(
            turned_quarters(Vec2::new(0.1, 0.2), Vec2::ZERO, 1),
            Vec2::new(-0.2, 0.1)
        );
    }

    /// A plane that ends at u = 2 and starts at v = 1, with 3 mm to a unit of u and 0.5 to one of
    /// v. The place (3, 1) is 3 mm past its end, and a point 4 mm above that end is 7 mm from it
    /// by way of the end. On the surface it is the distance alone.
    #[test]
    fn a_place_past_a_surfaces_end_is_reached_by_way_of_the_end() {
        let v = Vec3::new;
        let along = [v(3., 0., 0.), v(0., 0.5, 0.)];
        let (at, point) = (v(6., 0.5, 0.), v(6., 0.5, 4.));
        assert_eq!(
            distance_carried_on(point, at, along, [3., 1.], [2., 1.]),
            7.
        );
        assert_eq!(
            distance_carried_on(point, at, along, [2., 1.], [2., 1.]),
            4.
        );
        // Two units of v before its start, 0.5 mm each, come on top.
        assert_eq!(
            distance_carried_on(point, at, along, [3., -1.], [2., 1.]),
            8.
        );
        assert!(distance_carried_on(point, at, along, [f64::NAN, 1.], [2., 1.]).is_nan());
    }

    /// The Z line through (1, 2, 3), seen by a ray along -Y from (5, 10, 7): the nearest point
    /// of the line is level with the ray, (1, 2, 7). Held to a reach of 2 it stops at (1, 2, 5).
    /// A ray along Z sees the line end on; so does one within the cosine limit of it.
    #[test]
    fn an_axis_line_meets_the_ray_where_the_two_pass_nearest() {
        let v = Vec3::new;
        let (through, z) = (v(1., 2., 3.), v(0., 0., 2.));
        let near = |o, d, reach| axis_line_nearest_ray(through, z, o, d, 0.999, reach);
        assert_eq!(
            near(v(5., 10., 7.), v(0., -3., 0.), 1e6),
            Some(v(1., 2., 7.))
        );
        assert_eq!(
            near(v(5., 10., 7.), v(0., -3., 0.), 2.),
            Some(v(1., 2., 5.))
        );
        assert_eq!(near(v(5., 10., 7.), v(0., 0., -1.), 1e6), None);
        assert_eq!(near(v(5., 10., 7.), v(0.01, 0., 1.), 1e6), None);
        assert_eq!(near(v(5., 10., 7.), v(0., 0., 0.), 1e6), None);
        assert_eq!(near(v(f64::NAN, 10., 7.), v(0., -1., 0.), 1e6), None);
    }

    #[test]
    fn cosine_derivatives_respect_length_and_direction() {
        let u = Vec2::new(2., 0.);
        let v = Vec2::new(3., 4.);
        let (cos, du, dv) = cosine_with_gradient(u, v, 0.).unwrap();
        // cos = 3/5. Rotation of u changes cos by 4/5 per radian.
        // Rotating v changes it by the opposite amount. Scaling either
        // vector alone leaves cos unchanged.
        assert!((cos - 0.6).abs() < 1e-14);
        assert!((du.dot(u.perp()) - 0.8).abs() < 1e-14);
        assert!((dv.dot(v.perp()) + 0.8).abs() < 1e-14);
        assert!(du.dot(u).abs() < 1e-14 && dv.dot(v).abs() < 1e-14);
        assert!(cosine_with_gradient(u, v, 10.).is_none());
        assert!(cosine_with_gradient(Vec2::ZERO, v, 0.).is_none());
    }

    #[test]
    fn a_label_sits_out_past_its_anchor() {
        let half = Vec2::new(2.0, 1.0);
        let anchor = Vec2::new(10.0, 10.0);
        // Out to the right: the middle of its left side on the anchor.
        assert_eq!(
            label_beyond(anchor, Vec2::new(1.0, 0.0), half),
            Vec2::new(12.0, 10.0)
        );
        // Down: the middle of its top side on the anchor.
        assert_eq!(
            label_beyond(anchor, Vec2::new(0.0, -1.0), half),
            Vec2::new(10.0, 9.0)
        );
        // No way out: the label on the anchor.
        assert_eq!(label_beyond(anchor, Vec2::ZERO, half), anchor);
    }

    #[test]
    fn a_polyline_breaks_only_where_it_enters_the_padded_rectangle() {
        let p = Vec2::new;
        let rect = [p(-2., -1.), p(2., -1.), p(2., 1.), p(-2., 1.)];
        let outside = |line: &[Vec2]| polyline_outside_rect(line, rect, 1.);
        assert_eq!(
            outside(&[p(-6., 0.), p(-5., 0.), p(5., 0.), p(6., 0.)]),
            vec![
                vec![p(-6., 0.), p(-5., 0.), p(-3., 0.)],
                vec![p(3., 0.), p(5., 0.), p(6., 0.)]
            ]
        );
        let along = [p(-4., 2.), p(4., 2.)];
        assert_eq!(outside(&along), vec![along.to_vec()]);
        assert!(outside(&[p(0., 0.), p(2., 1.)]).is_empty());
        // Rotate the sides into a 3-4-5 frame. Each end lies within the
        // axis-aligned bounds of the padded rectangle, but clear of its sides.
        let u = p(0.6, 0.8);
        let v = u.perp();
        let tilted = rect.map(|q| u * q.x + v * q.y);
        let runs = polyline_outside_rect(&[v * 3., Vec2::ZERO, -v * 3.], tilted, 1.);
        assert_eq!(runs.len(), 2);
        assert!(runs[0][1].dist(v * 2.) < 1e-12 && runs[1][0].dist(-v * 2.) < 1e-12);
    }

    /// A point 3 off the z axis is 3 from it whatever the direction's length, and a direction of
    /// no length leaves the start as the foot.
    #[test]
    fn a_point_is_as_far_from_a_line_as_its_foot() {
        let p = Vec3::new(3.0, 0.0, 7.0);
        assert_eq!(line_point_distance(Vec3::ZERO, Vec3::Z, p), 3.0);
        assert_eq!(
            line_point_distance(Vec3::ZERO, Vec3::new(0.0, 0.0, 5.0), p),
            3.0
        );
        assert_eq!(
            line_point_distance(Vec3::ZERO, Vec3::ZERO, p),
            p.distance(Vec3::ZERO)
        );
        assert_eq!(
            line_point_distance(Vec3::ZERO, Vec3::new(0.0, 0.0, 1e-13), p),
            p.distance(Vec3::ZERO)
        );
        assert!(line_point_distance(Vec3::ZERO, Vec3::Z, Vec3::new(f64::NAN, 0.0, 0.0)).is_nan());
    }

    /// 5 along the x axis is (5, 0, 0), and back again; unit directions within the tolerance
    /// point the same way, opposite or NaN ones don't.
    #[test]
    fn a_point_along_a_ray_and_directions_the_same_way() {
        let p = ray_point(Vec3::ZERO, Vec3::X, 5.0);
        assert_eq!(p, Vec3::new(5.0, 0.0, 0.0));
        assert_eq!(
            crate::vector::distance_along(p.into(), [0.0; 3], [1.0, 0.0, 0.0]),
            5.0
        );
        assert!(
            ray_point(Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0), 1.0)
                .x
                .is_nan()
        );
        assert!(same_way(Vec3::Z, Vec3::Z, 1e-9));
        assert!(!same_way(Vec3::Z, -Vec3::Z, 1e-9));
        assert!(!same_way(Vec3::Z, Vec3::X, 1e-4));
        assert!(!same_way(Vec3::Z, Vec3::new(0.0, 0.0, f64::NAN), 1e-4));
    }

    /// The box 1..3 by -1..1 by 0..2 reaches from 0 to 6 along (1, 1, 1) from the origin
    /// (x: 1..3, y: -1..1, z: 0..2), and along (-1, 0, 0) from -3 to -1.
    #[test]
    fn a_box_reaches_along_a_direction() {
        let (min, max) = (Vec3::new(1.0, -1.0, 0.0), Vec3::new(3.0, 1.0, 2.0));
        assert_eq!(
            span_along(min, max, Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)),
            [0.0, 6.0]
        );
        assert_eq!(
            span_along(min, max, Vec3::ZERO, Vec3::new(-1.0, 0.0, 0.0)),
            [-3.0, -1.0]
        );
        assert_eq!(
            span_along(min, max, Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            [0.0, 2.0]
        );
    }

    /// A direction is taken from a length above the given minimum only, by dividing each component.
    #[test]
    fn a_direction_needs_a_length_above_the_minimum() {
        let tiny = Vec2::new(0.0, 1e-10);
        assert_eq!(tiny.unit_above(1e-12), Some(Vec2::new(0.0, 1.0)));
        assert_eq!(tiny.unit_above(EPS), None);
        assert_eq!(
            Vec2::new(3.0, 4.0).unit_above(0.0),
            Some(Vec2::new(0.6, 0.8))
        );
        assert_eq!(Vec2::new(0.0, 0.0).unit_above(0.0), None);
        assert_eq!(Vec2::new(f64::NAN, 1.0).unit_above(0.0), None);
        assert_eq!(Vec2::new(f64::INFINITY, 1.0).unit_above(0.0), None);
    }

    /// The reciprocal form rounds as `3 * (1 / 5)`, one bit from the divide `3 / 5`; zero and
    /// numbers that are not finite have no direction.
    #[test]
    fn a_reciprocal_direction_scales_by_one_over_the_length() {
        let u = Vec3::new(3.0, 4.0, 0.0).unit_by_reciprocal();
        assert_eq!(
            u,
            Some(Vec3::new(3.0 * (1.0 / 5.0), 4.0 * (1.0 / 5.0), 0.0))
        );
        assert_ne!(u.map(|v| v.x), Some(3.0 / 5.0));
        assert_eq!(Vec3::ZERO.unit_by_reciprocal(), None);
        assert_eq!(Vec3::new(f64::NAN, 0.0, 0.0).unit_by_reciprocal(), None);
    }

    /// The angle between two directions is the same whichever way round they are given.
    #[test]
    fn the_angle_between_directions_has_no_sign() {
        let (a, b) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, -2.0));
        assert_eq!(a.angle_between(b), std::f64::consts::FRAC_PI_2);
        assert_eq!(b.angle_between(a), std::f64::consts::FRAC_PI_2);
        assert_eq!(a.angle_between(Vec2::new(-3.0, 0.0)), std::f64::consts::PI);
        assert_eq!(a.angle_between(Vec2::new(5.0, 0.0)), 0.0);
    }

    /// Text along a line reads from below or from the right whichever end the line starts at:
    /// rightwards, upwards, and a (3, 4) slant as (0.6, 0.8); a line of no length has no way.
    #[test]
    fn text_along_a_line_reads_from_below_or_from_the_right() {
        let (o, right, up) = (
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(0.0, 10.0),
        );
        assert_eq!(reading_way(o, right), Some(Vec2::new(1.0, 0.0)));
        assert_eq!(
            reading_way(right, o),
            Some(Vec2::new(1.0, 0.0)),
            "a line drawn leftwards reads left to right"
        );
        assert_eq!(reading_way(o, up), Some(Vec2::new(0.0, 1.0)));
        assert_eq!(
            reading_way(up, o),
            Some(Vec2::new(0.0, 1.0)),
            "a line drawn downwards reads upwards"
        );
        let slanted = reading_way(Vec2::new(3.0, 4.0), o);
        assert!(
            slanted.is_some_and(|w| (w - Vec2::new(0.6, 0.8)).length() < 1e-12),
            "{slanted:?}"
        );
        assert_eq!(
            reading_way(Vec2::new(1.0, 1.0), Vec2::new(1.0, 1.0)),
            None,
            "no length, no direction"
        );
    }

    /// The nearest point is on the nearest piece of the nearest run, an end where the point is
    /// past it; runs without length and points that are not numbers give none.
    #[test]
    fn the_nearest_point_of_runs_of_points_is_on_the_nearest_piece() {
        let lines = [
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(10.0, 0.0),
                Vec2::new(10.0, 5.0),
            ],
            vec![Vec2::new(0.0, 20.0), Vec2::new(10.0, 20.0)],
        ];
        let near = |x: f64, y: f64| nearest_on_polylines(&lines, Vec2::new(x, y));
        assert_eq!(near(4.0, 3.0), Some(Vec2::new(4.0, 0.0)));
        assert_eq!(
            near(14.0, 3.0),
            Some(Vec2::new(10.0, 3.0)),
            "a later piece of a run"
        );
        assert_eq!(
            near(4.0, 16.0),
            Some(Vec2::new(4.0, 20.0)),
            "the nearer run"
        );
        assert_eq!(
            near(-6.0, 1.0),
            Some(Vec2::new(0.0, 0.0)),
            "past an end, the end"
        );
        assert_eq!(near(f64::NAN, 7.0), None);
        let point = Vec2::new(3.0, 3.0);
        let no_length = [vec![point, point], vec![point], Vec::new()];
        assert_eq!(nearest_on_polylines(&no_length, Vec2::new(4.0, 7.0)), None);
        assert_eq!(nearest_on_polylines(&[], Vec2::new(4.0, 7.0)), None);
    }

    /// A mark on a slanted line points square to it, to the side of what it is for. The line runs
    /// (8, 6), ten long, so its normals are (-0.6, 0.8) and (0.6, -0.8), and five along either from
    /// its middle (4, 3) lie (1, 7) and (7, -1).
    #[test]
    fn a_mark_stands_square_on_the_nearest_piece() {
        let point = Vec2::new(0.0, 0.0);
        // A piece of no length first: it has no direction and is passed over.
        let lines = [vec![point, point, Vec2::new(8.0, 6.0)]];
        let (up, down) = (Vec2::new(0.0, 1.0), Vec2::new(0.0, -1.0));
        let (left, right) = (Vec2::new(-0.6, 0.8), Vec2::new(0.6, -0.8));
        let seat = |x: f64, y: f64, or: Vec2| seat_on_polylines(&lines, Vec2::new(x, y), 0.5, or);
        let (middle, end) = (Vec2::new(4.0, 3.0), Vec2::new(8.0, 6.0));
        assert_eq!(seat(1.0, 7.0, down), Some((middle, left)));
        assert_eq!(seat(7.0, -1.0, up), Some((middle, right)));
        // Past the end, still square to the line: (12, 10) is 0.8 off it to the left.
        assert_eq!(seat(12.0, 10.0, down), Some((end, left)));
        // On its extension, on neither side: the side asked for.
        assert_eq!(seat(16.0, 12.0, up), Some((end, left)));
        assert_eq!(seat(16.0, 12.0, down), Some((end, right)));
        assert_eq!(seat(f64::NAN, 7.0, up), None);
        assert_eq!(seat_on_polylines(&[vec![point, point]], up, 0.5, up), None);
        assert_eq!(seat_on_polylines(&[], up, 0.5, up), None);
    }

    /// `toward` keeps a direction that points from one point to the other, reverses one that points
    /// away, and keeps it for points level along it (within EPS).
    #[test]
    fn a_direction_turns_toward_the_other_point() {
        let v = Vec3::new;
        let dir = v(0., 1., 0.);
        assert_eq!(toward(dir, v(0., 0., 0.), v(5., 3., 0.)), dir);
        assert_eq!(toward(dir, v(0., 0., 0.), v(5., -3., 0.)), v(0., -1., 0.));
        assert_eq!(
            toward(dir, v(0., 0., 0.), v(5., -1e-10, 0.)),
            dir,
            "level within EPS"
        );
        assert_eq!(toward(dir, v(0., 2., 0.), v(9., 2., 4.)), dir);
    }

    /// A face is side on along a view square to its normal, and within the tolerance either way;
    /// one tipped past it, or facing the view, is not.
    #[test]
    fn a_face_square_to_the_view_is_side_on() {
        let v = Vec3::new;
        let view = v(0., 0., 1.);
        assert!(side_on(v(1., 0., 0.), view, 1e-6));
        assert!(side_on(v(1., 0., 1e-7), view, 1e-6));
        assert!(side_on(v(1., 0., -1e-7), view, 1e-6));
        assert!(!side_on(v(1., 0., 1e-5), view, 1e-6));
        assert!(!side_on(v(0., 0., -1.), view, 1e-6));
    }

    /// Points run along a stretch only as far as the stretch reaches: a span inside it, one past
    /// each end, one that misses it (negative), and none for no points or a stretch of no length.
    #[test]
    fn points_run_along_a_stretch_only_inside_it() {
        let v = Vec3::new;
        let (a, b) = (v(0., 0., 0.), v(10., 0., 0.));
        assert_eq!(run_along(a, b, &[v(2., 5., 0.), v(6., -1., 3.)]), Some(4.));
        assert_eq!(
            run_along(a, b, &[v(-3., 0., 0.), v(14., 0., 0.)]),
            Some(10.)
        );
        assert_eq!(
            run_along(b, a, &[v(8., 0., 0.), v(20., 0., 0.)]),
            Some(2.),
            "measured from start"
        );
        assert_eq!(
            run_along(a, b, &[v(12., 0., 0.), v(15., 0., 0.)]),
            Some(-2.)
        );
        assert_eq!(run_along(a, b, &[]), None);
        assert_eq!(run_along(a, a, &[v(1., 0., 0.)]), None);
    }

    /// A 100 by 60 rectangle: a vertical line through (40, 20) leaves it at y 0 and y 60, the
    /// stretch between them; a point outside reaches back to the far side; a horizontal line meets
    /// the two upright sides only, not the sides it runs along.
    #[test]
    fn a_line_through_a_point_spans_the_lines_it_meets() {
        let p = Vec2::new;
        let rectangle = [
            [p(0., 0.), p(100., 0.)],
            [p(100., 0.), p(100., 60.)],
            [p(100., 60.), p(0., 60.)],
            [p(0., 60.), p(0., 0.)],
        ];
        assert_eq!(
            span_through(&rectangle, p(40., 20.), p(0., 3.)),
            Some([p(40., 0.), p(40., 60.)])
        );
        assert_eq!(
            span_through(&rectangle, p(40., 80.), p(0., -1.)),
            Some([p(40., 80.), p(40., 0.)])
        );
        assert_eq!(
            span_through(&rectangle, p(40., 20.), p(1., 0.)),
            Some([p(0., 20.), p(100., 20.)])
        );
        assert_eq!(
            span_through(&rectangle, p(140., 20.), p(0., 1.)),
            Some([p(140., 20.), p(140., 20.)]),
            "it meets nothing"
        );
        assert_eq!(span_through(&rectangle, p(40., 20.), p(0., 0.)), None);
        assert_eq!(span_through(&rectangle, p(f64::NAN, 20.), p(0., 1.)), None);
    }

    /// From the middle of (0, 10) and (0, 30), points reach 20 below and 40 above along y; along
    /// x, 5 either way, scaled to a unit direction whatever the direction's length.
    #[test]
    fn points_reach_from_the_middle_each_way() {
        let p = Vec2::new;
        let points = [p(-5., 0.), p(5., 60.), p(0., 20.)];
        assert_eq!(
            reach_from_middle(&points, p(0., 10.), p(0., 30.), p(0., 2.)),
            Some([-20., 40.])
        );
        assert_eq!(
            reach_from_middle(&points, p(0., 10.), p(0., 30.), p(-1., 0.)),
            Some([-5., 5.])
        );
        assert_eq!(
            reach_from_middle(&[], p(0., 10.), p(0., 30.), p(0., 1.)),
            Some([0., 0.])
        );
        assert_eq!(
            reach_from_middle(&points, p(0., 10.), p(0., 30.), p(0., 0.)),
            None
        );
    }

    #[test]
    fn point_toward_stops_at_its_length_and_stays_put_without_a_direction() {
        let p = |x, y| Vec2::new(x, y);
        assert_eq!(point_toward(p(1.0, 1.0), p(4.0, 5.0), 10.0), p(7.0, 9.0));
        assert_eq!(point_toward(p(1.0, 1.0), p(1.0, 1.0), 10.0), p(1.0, 1.0));
        assert_eq!(
            point_toward(p(1.0, 1.0), p(f64::NAN, 5.0), 10.0),
            p(1.0, 1.0)
        );
    }

    #[test]
    fn nearest_point_takes_the_first_of_the_nearest_and_skips_what_is_not_finite() {
        let pts = [
            (0, Vec3::new(3.0, 0.0, 0.0)),
            (1, Vec3::new(f64::NAN, 0.0, 0.0)),
            (2, Vec3::new(0.0, 1.0, 0.0)),
            (3, Vec3::new(0.0, -1.0, 0.0)),
        ];
        assert_eq!(nearest_point(pts, Vec3::ZERO), Some(2));
        assert_eq!(nearest_point(Vec::<(usize, Vec3)>::new(), Vec3::ZERO), None);
    }
}

/// How far the points of a cylinder's chart (x along the axis in mm, y the angle round it in
/// radians) lie from the straight line through the first and the last of them, in mm on the
/// cylinder of radius `radius`: the chart unrolled, its angles made lengths. A helix on the
/// cylinder is straight there. `None` for fewer than two points, or ends at one place.
#[must_use]
pub fn off_unrolled_chord(points: &[Vec2], radius: f64) -> Option<f64> {
    let (a, b) = (points.first()?, points.last()?);
    let (dx, dy) = (b.x - a.x, (b.y - a.y) * radius);
    let len = det::hypot(dx, dy);
    if points.len() < 2 || !(len.is_finite() && len > 0.0) {
        return None;
    }
    Some(
        points
            .iter()
            .map(|p| ((p.x - a.x) * dy - (p.y - a.y) * radius * dx).abs() / len)
            .fold(0.0, f64::max),
    )
}

#[cfg(test)]
mod off_unrolled_chord_tests {
    use super::*;

    /// A helix is straight on the unrolled cylinder; a point 1e-4 rad off it on a cylinder of
    /// radius 150 lies about 0.015 mm off the line (less by the line's slant).
    #[test]
    fn a_helix_is_straight_and_a_point_off_it_is_measured_in_mm() {
        let helix: Vec<Vec2> = (0..=16)
            .map(|i| Vec2::new(10.0 + 9.0 * f64::from(i), 0.038 * f64::from(i)))
            .collect();
        assert!(off_unrolled_chord(&helix, 150.0).unwrap() < 1e-9);
        let mut bent = helix.clone();
        bent[8].y += 1e-4;
        let off = off_unrolled_chord(&bent, 150.0).unwrap();
        assert!(
            (off - 0.015 * 144.0 / det::hypot(144.0, 0.608 * 150.0)).abs() < 1e-6,
            "{off}"
        );
        assert!(off_unrolled_chord(&helix[..1], 150.0).is_none());
        assert!(off_unrolled_chord(&[helix[0], helix[0]], 150.0).is_none());
    }

    /// Fuzz (#32741): over points anywhere from tiny to huge, a quarter turn keeps the distance to
    /// the centre and four make a whole turn; a move split along a line adds back up to itself with
    /// its part across square to the line; and the scale and turn about a centre take the pressed
    /// point onto the pointer, the turn at most half a turn.
    #[test]
    fn turns_splits_and_stretches_hold_for_any_points() {
        let mut rng = crate::test_rng::Rng::new(0x3274_1003);
        for case in 0..4000 {
            let size = rng.wide();
            let (centre, p) = (rng.point(1e4), rng.point(size));
            let tol = 1e-9 * (1.0 + centre.len() + p.len());
            let quarters = u8::try_from(rng.pick(8)).unwrap();
            let turned = turned_quarters(p, centre, quarters);
            assert!(
                (turned.dist(centre) - p.dist(centre)).abs() <= tol,
                "case {case}: quarter turn distance"
            );
            let back = turned_quarters(turned, centre, (4 - quarters % 4) % 4);
            assert!(back.dist(p) <= tol, "case {case}: four quarter turns");

            let wide = rng.wide();
            let (a, b, by) = (rng.point(size), rng.point(size), rng.point(wide));
            match split_along(by, a, b) {
                Some((along, across)) => {
                    let tol = 1e-9 * (1.0 + by.len());
                    assert!(
                        (along + across).dist(by) <= tol,
                        "case {case}: split adds back up"
                    );
                    let way = (b - a).normalized().unwrap();
                    assert!(
                        across.dot(way).abs() <= tol,
                        "case {case}: across is square"
                    );
                    assert!(along.cross(way).abs() <= tol, "case {case}: along is along");
                }
                None => assert!((b - a).normalized().is_none(), "case {case}: no split"),
            }

            let wide = rng.wide();
            let (from, to) = (centre + rng.point(size), centre + rng.point(wide));
            match scale_and_turn_about(centre, from, to) {
                Some((stretch, turn)) => {
                    assert!(
                        turn.abs() <= std::f64::consts::PI + 1e-12,
                        "case {case}: turn {turn}"
                    );
                    let (sin, cos) = det::sin_cos(turn);
                    let d = from - centre;
                    let landed =
                        centre + Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos) * stretch;
                    let tol = 1e-9 * (1.0 + centre.len() + (to - centre).len());
                    assert!(
                        landed.dist(to) <= tol,
                        "case {case}: stretch and turn land on the pointer"
                    );
                }
                None => assert!(from == centre || to == centre, "case {case}: no stretch"),
            }
        }
    }
}

/// How far inside the straight edge from `a` to `b` a segment parallel to it lies: the segment
/// from `origin`, `length` along the unit `dir` (either way along the edge). Inside is the edge's
/// left, seen from `a` toward `b`. The segment has a side of its own, its left along `dir` where
/// `faces_left`, else its right: that side must face the edge. `None` unless it does, and unless
/// the segment is parallel to the edge (the sine of the angle between them at most 1e-6), lies more
/// than [`EPS`] inside it, and runs beside more than [`EPS`] of it, measured along the edge.
/// SolidCraft's sheet metal measures with it how much flat a panel keeps between an edge and a bend
/// parallel to it, whose flat is on that side.
#[must_use]
pub fn parallel_inside(
    a: Vec2,
    b: Vec2,
    origin: Vec2,
    dir: Vec2,
    length: f64,
    faces_left: bool,
) -> Option<f64> {
    let d = (b - a).normalized()?;
    if !(dir.cross(d).abs() <= 1e-6 && length.is_finite()) {
        return None;
    }
    // The segment lies left of the edge, so its left faces the edge where the two run opposite ways.
    if (dir.dot(d) < 0.0) != faces_left {
        return None;
    }
    let inside = d.cross(origin - a);
    let (s0, s1) = ((origin - a).dot(d), (origin + dir * length - a).dot(d));
    let beside = s0.max(s1).min(a.dist(b)) - s0.min(s1).max(0.0);
    (inside > EPS && beside > EPS).then_some(inside)
}

#[cfg(test)]
mod parallel_inside_tests {
    use super::*;

    /// An edge along x from 0 to 10, its inside up (+y). A line 3 up beside part of it is 3 inside,
    /// whichever way it runs; one below, one past its end, one slanted and one on it are not.
    #[test]
    fn a_parallel_line_beside_the_edge_is_measured_inside_it() {
        let p = Vec2::new;
        let (a, b) = (p(0.0, 0.0), p(10.0, 0.0));
        assert_eq!(
            parallel_inside(a, b, p(-5.0, 3.0), p(1.0, 0.0), 8.0, false),
            Some(3.0)
        );
        assert_eq!(
            parallel_inside(a, b, p(12.0, 3.0), p(-1.0, 0.0), 4.0, true),
            Some(3.0)
        );
        assert_eq!(
            parallel_inside(a, b, p(2.0, -3.0), p(1.0, 0.0), 4.0, false),
            None
        );
        assert_eq!(
            parallel_inside(a, b, p(11.0, 3.0), p(1.0, 0.0), 4.0, false),
            None
        );
        assert_eq!(
            parallel_inside(a, b, p(-4.0, 3.0), p(1.0, 0.0), 4.0, false),
            None
        );
        let slant = p(1.0, 1e-3).normalized().unwrap_or_else(|| p(1.0, 0.0));
        assert_eq!(parallel_inside(a, b, p(2.0, 3.0), slant, 4.0, false), None);
        assert_eq!(
            parallel_inside(a, b, p(2.0, 0.0), p(1.0, 0.0), 4.0, false),
            None
        );
        assert_eq!(
            parallel_inside(a, a, p(2.0, 3.0), p(1.0, 0.0), 4.0, false),
            None
        );
        assert_eq!(
            parallel_inside(a, b, p(2.0, 3.0), p(1.0, 0.0), f64::NAN, false),
            None
        );
    }

    /// The same line 3 inside, by the side that faces the edge: its right where it runs the edge's
    /// way, its left where it runs back. Turned away from the edge, it is not measured.
    #[test]
    fn a_parallel_line_counts_only_by_the_side_that_faces_the_edge() {
        let p = Vec2::new;
        let (a, b) = (p(0.0, 0.0), p(10.0, 0.0));
        let inside = |origin, dir, left| parallel_inside(a, b, origin, dir, 4.0, left);
        assert_eq!(inside(p(2.0, 3.0), p(1.0, 0.0), false), Some(3.0));
        assert_eq!(inside(p(2.0, 3.0), p(1.0, 0.0), true), None);
        assert_eq!(inside(p(6.0, 3.0), p(-1.0, 0.0), true), Some(3.0));
        assert_eq!(inside(p(6.0, 3.0), p(-1.0, 0.0), false), None);
    }
}

/// Stack nonnegative layer thicknesses upward from zero, retaining each layer's two faces.
/// Refuse nonfinite values or a total exceeding `limit` before returning any bands.
pub fn stacked_bands(thicknesses: &[f64], limit: f64) -> Option<Vec<(f64, f64)>> {
    if !limit.is_finite() || limit <= 0.0 {
        return None;
    }
    let mut z = 0.0;
    let mut bands = Vec::with_capacity(thicknesses.len());
    for &t in thicknesses {
        if !t.is_finite() || t < 0.0 {
            return None;
        }
        let top = z + t;
        if !top.is_finite() || top > limit {
            return None;
        }
        bands.push((z, top));
        z = top;
    }
    Some(bands)
}

#[cfg(test)]
mod stacked_band_tests {
    #[test]
    fn bands_accumulate_and_refuse_invalid_dimensions() {
        assert_eq!(
            super::stacked_bands(&[0.25, 0.0175, 1.0], 2.0),
            Some(vec![(0.0, 0.25), (0.25, 0.2675), (0.2675, 1.2675)])
        );
        for values in [&[1.0, 2.0][..], &[-1.0], &[f64::NAN], &[f64::INFINITY]] {
            assert!(super::stacked_bands(values, 2.0).is_none());
        }
    }
}
