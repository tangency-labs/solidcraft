//! Exact intersection of two infinite 3D lines for drawing virtual sharps: two straight edges
//! (a filleted or chamfered corner), two cylinder or cone axes (a pipe elbow's centreline bend),
//! or one of each.
//!
//! When the two lines meet in 3D within tolerance, the intersection is that exact 3D point
//! (`in_3d: true`), independent of any view direction. When the two lines are skew in 3D and a
//! view plane `basis` is given, they are projected onto `basis` and intersected there
//! (`in_3d: false`), lifted back onto `basis` so its view-plane projection matches the crossing.
//! Parallel lines (in 3D or in the view) and skew lines with one seen end-on are refused.

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_math::prelude::*;

use crate::{Refused, Result};

const OP: &str = "line_intersection";

/// Sine of the smallest angle between two lines taken as intersecting rather than parallel.
pub const PARALLEL_SIN: f64 = 1e-6;
/// Sine of the smallest angle between a skew line and the view normal for its projection to have
/// a direction (a line closer to the view normal is seen end-on).
pub const END_ON_SIN: f64 = 1e-6;
/// Coordinate magnitude bound matching `drawing::measure` (`1e12` mm).
const MAX_COORD: f64 = 1e12;

/// An infinite 3D line through `origin` along `dir` (not necessarily unit length).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line3 {
    pub origin: Vec3,
    pub dir: Vec3,
}

/// The intersection of two lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Intersection {
    /// The intersection point, in the model's frame. When `in_3d` is false, it lies on the view's
    /// `basis` plane at the 2D crossing of the projected lines.
    pub point: Vec3,
    /// True when the two lines meet in 3D within tolerance; false when they are skew in 3D and
    /// only meet in the view's 2D projection.
    pub in_3d: bool,
}

fn refuse(reason: &'static str) -> Refused {
    Refused { operation: OP, reason }
}

fn in_bounds(p: Vec3) -> bool {
    p.is_finite() && p.x.abs() <= MAX_COORD && p.y.abs() <= MAX_COORD && p.z.abs() <= MAX_COORD
}

fn point_tol(p: Vec3, base_tol: f64) -> f64 {
    base_tol.max(1e-6 * (1.0 + p.len()))
}

fn unit_line(line: Line3) -> Result<(Vec3, Vec3)> {
    if !line.origin.is_finite() || !line.dir.is_finite() {
        return Err(refuse("line coordinates must be finite"));
    }
    let dir = line.dir.normalized().ok_or_else(|| refuse("line direction is zero"))?;
    Ok((line.origin, dir))
}

/// One infinite line shared by all straight `segments`, within `tol`: the direction of the longest
/// segment, checked against every endpoint of every segment. Refuses empty, non-finite, zero-length
/// or non-collinear inputs.
pub fn collinear_line(segments: &[[Vec3; 2]], tol: f64) -> Result<Line3> {
    if segments.is_empty() {
        return Err(refuse("no line segments given"));
    }
    if !tol.is_finite() || tol < 0.0 {
        return Err(refuse("tolerance must be finite and non-negative"));
    }
    let mut best: Option<(Vec3, Vec3, f64)> = None;
    for &[a, b] in segments {
        if !a.is_finite() || !b.is_finite() {
            return Err(refuse("segment endpoints must be finite"));
        }
        let d = b - a;
        let len = d.len();
        if best.is_none_or(|(_, _, best_len)| len > best_len) {
            best = Some((a, d, len));
        }
    }
    let (origin, raw_dir, _) = best.ok_or_else(|| refuse("no line segments given"))?;
    let dir = raw_dir.normalized().ok_or_else(|| refuse("edge has zero length"))?;
    for &[a, b] in segments {
        for p in [a, b] {
            let v = p - origin;
            let off = (v - dir * v.dot(dir)).len();
            if !off.is_finite() || off > point_tol(p, tol) {
                return Err(refuse("split edge pieces do not lie on one line"));
            }
        }
    }
    Ok(Line3 { origin, dir })
}

/// Intersects two infinite 3D lines `a` and `b`.
///
/// Checks exact 3D intersection first (closest approach within `tol`, scaled by coordinate
/// magnitude). If the lines are skew in 3D and `basis` is provided, projects both lines onto
/// `basis` and returns their 2D crossing lifted onto `basis` (`in_3d: false`).
///
/// # Errors
/// Refuses non-finite inputs, zero directions, negative tolerances, parallel lines (in 3D or in
/// the view), skew lines when no `basis` is given or one line is seen end-on, and intersections
/// outside the coordinate bound (`1e12` mm).
pub fn intersect(a: Line3, b: Line3, basis: Option<&Plane>, tol: f64) -> Result<Intersection> {
    if !tol.is_finite() || tol < 0.0 {
        return Err(refuse("tolerance must be finite and non-negative"));
    }
    let (oa, ua) = unit_line(a)?;
    let (ob, ub) = unit_line(b)?;

    let n = ua.cross(ub);
    let n_len_sq = n.len2();
    let n_len = n_len_sq.sqrt();
    if !n_len.is_finite() || n_len <= PARALLEL_SIN {
        return Err(refuse("the two lines are parallel"));
    }

    let w = ob - oa;
    let s = w.cross(ub).dot(n) / n_len_sq;
    let t = w.cross(ua).dot(n) / n_len_sq;
    if !s.is_finite() || !t.is_finite() {
        return Err(refuse("the two lines do not meet within finite coordinates"));
    }
    let pa = oa + ua * s;
    let pb = ob + ub * t;
    let mid = pa.lerp(pb, 0.5);
    let gap = pa.dist(pb);
    if !gap.is_finite() {
        return Err(refuse("the two lines do not meet within finite coordinates"));
    }
    if gap <= point_tol(mid, tol) {
        if !in_bounds(mid) {
            return Err(refuse("the intersection lies beyond the coordinate limit"));
        }
        return Ok(Intersection { point: mid, in_3d: true });
    }

    let plane = basis.ok_or_else(|| refuse("the two lines are skew and do not meet in 3D"))?;
    intersect_projected(oa, ua, ob, ub, plane)
}

/// Projects two non-parallel 3D lines onto `plane` and returns their 2D crossing lifted onto
/// `plane`.
fn intersect_projected(oa: Vec3, ua: Vec3, ob: Vec3, ub: Vec3, plane: &Plane) -> Result<Intersection> {
    if !plane.origin.is_finite() || !plane.x.is_finite() || !plane.y.is_finite() {
        return Err(refuse("view plane must be finite"));
    }
    let Some(px) = plane.x.normalized() else {
        return Err(refuse("view plane axes must be non-zero"));
    };
    let Some(py) = plane.y.normalized() else {
        return Err(refuse("view plane axes must be non-zero"));
    };
    if px.dot(py).abs() > 1e-6 {
        return Err(refuse("view plane axes must be orthogonal"));
    }

    let project_pt = |p: Vec3| {
        let d = p - plane.origin;
        Vec2::new(d.dot(px), d.dot(py))
    };
    let project_dir = |u: Vec3| Vec2::new(u.dot(px), u.dot(py));

    let da2 = project_dir(ua);
    let db2 = project_dir(ub);
    let Some(ua2) = da2.unit_above(END_ON_SIN) else {
        return Err(refuse("one of the lines is seen end-on in this view"));
    };
    let Some(ub2) = db2.unit_above(END_ON_SIN) else {
        return Err(refuse("one of the lines is seen end-on in this view"));
    };

    let det = ua2.cross(ub2);
    if !det.is_finite() || det.abs() <= PARALLEL_SIN {
        return Err(refuse("the two lines are parallel in this view"));
    }

    let pa2 = project_pt(oa);
    let pb2 = project_pt(ob);
    let s2 = (pb2 - pa2).cross(ub2) / det;
    if !s2.is_finite() {
        return Err(refuse("the intersection lies beyond finite coordinates"));
    }
    let p2 = pa2 + ua2 * s2;
    let point = plane.origin + px * p2.x + py * p2.y;
    if !in_bounds(point) {
        return Err(refuse("the intersection lies beyond the coordinate limit"));
    }
    Ok(Intersection { point, in_3d: false })
}

#[cfg(test)]
#[path = "line_intersection_tests.rs"]
mod tests;
