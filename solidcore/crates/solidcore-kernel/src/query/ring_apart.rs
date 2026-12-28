//! Whether curves on a plane lie apart from a closed curve on it (not upstream): neither crosses
//! the other, comes near it or goes round any of it. An extension cut off at a closed curve's plane
//! ends at the curve only where the two do not lie apart.
//!
//! Both are read as polylines ([`super::curve_spread`]'s chords), within a thousandth of the closed
//! curve's size, and nearer than that counts as touching. Curves that do not close go round what
//! lies between them and the straight line that closes them: most of a tube, open along one side.

use crate::curve::from_parameters::EdgeCurve;
use crate::error::Result;
use crate::geom::geom_utility::p1::segment_point_distance;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::query::curve_spread::{at, chords, pieces};

/// How closely the curves are read, as a part of the closed curve's size.
const READ: f64 = 1e-3;

/// Whether the curves `curves`, on the plane square to the unit `normal` that the closed curve
/// `ring` (its curves end to end) lies on, all lie apart from it: no place of the one within `on`
/// of the other, or on the other's inside (see the module notes). `None` where a curve has no
/// rational Bézier form to read, or the closed curve has no size.
///
/// # Errors
/// Those of the curves' decomposition into Bézier pieces, and a cancelled operation's.
pub fn ring_apart(
    k: &Kernel,
    curves: &[EdgeCurve],
    ring: &[EdgeCurve],
    normal: Vec3,
    on: f64,
) -> Result<Option<bool>> {
    let mut beziers = Vec::new();
    for c in ring {
        let Some(more) = pieces(k, c)? else {
            return Ok(None);
        };
        beziers.extend(more);
    }
    let Some(hull) = beziers.iter().flatten().map(at).collect::<Option<Vec<_>>>() else {
        return Ok(None);
    };
    let first = hull.first().copied().unwrap_or(Vec3::ZERO);
    let size = hull.iter().map(|p| p.distance(first)).fold(0.0, f64::max);
    let Some((ring, ring_off)) = chords(beziers, size * READ).filter(|_| size > 0.0) else {
        return Ok(None);
    };
    let (mut runs, mut off) = (Vec::new(), 0.0_f64);
    for c in curves {
        let Some((points, o)) = pieces(k, c)?.and_then(|p| chords(p, size * READ)) else {
            return Ok(None);
        };
        off = off.max(o);
        runs.push(points);
    }
    lie_apart(k, runs, &ring, normal, on + ring_off + off).map(Some)
}

/// [`ring_apart`] for polylines, places within `near` of each other touching.
fn lie_apart(
    k: &Kernel,
    curves: Vec<Vec<Point3>>,
    ring: &[Point3],
    normal: Vec3,
    near: f64,
) -> Result<bool> {
    const OP: &str = "query::ring_apart::lie_apart";
    for points in &curves {
        for pair in points.windows(2) {
            k.check_cancelled(OP)?;
            let [a, b] = *pair else { continue };
            let met = ring.windows(2).any(|other| match *other {
                [c, d] => meet([a, b], [c, d], normal, near),
                _ => false,
            });
            if met {
                return Ok(false);
            }
        }
        // They meet nowhere, so one place tells of the whole curve.
        if points.first().is_some_and(|p| inside(ring, normal, *p)) {
            return Ok(false);
        }
    }
    for round in joined(curves, near) {
        for p in ring {
            k.check_cancelled(OP)?;
            if inside(&round, normal, *p) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether two segments cross as seen along `normal`, or an end of one is within `near` of the
/// other.
fn meet([a, b]: [Point3; 2], [c, d]: [Point3; 2], normal: Vec3, near: f64) -> bool {
    let side = |from: Point3, to: Point3, p: Point3| (to - from).cross(p - from).dot(normal) > 0.0;
    (side(a, b, c) != side(a, b, d) && side(c, d, a) != side(c, d, b))
        || [c, d]
            .iter()
            .any(|p| segment_point_distance(a, b, *p).0 <= near)
        || [a, b]
            .iter()
            .any(|p| segment_point_distance(c, d, *p).0 <= near)
}

/// Whether `p` is inside the polygon through `points`, closed by the line from the last to the
/// first, as seen along `normal`: a ray from it crosses the sides an odd number of times.
fn inside(points: &[Point3], normal: Vec3, p: Point3) -> bool {
    let Some(first) = points.first() else {
        return false;
    };
    let Some(along) = points.iter().find_map(|q| (*q - *first).unitize().ok()) else {
        return false;
    };
    let across = normal.cross(along);
    let seen = |q: &Point3| ((*q - p).dot(along), (*q - p).dot(across));
    let mut odd = false;
    for (a, b) in points.iter().zip(points.iter().skip(1).chain([first])) {
        let ((ax, ay), (bx, by)) = (seen(a), seen(b));
        if (ay > 0.0) != (by > 0.0) && ax + (bx - ax) * (ay / (ay - by)) > 0.0 {
            odd = !odd;
        }
    }
    odd
}

/// `curves` with those whose ends lie within `near` of each other run together, whichever way each
/// goes.
fn joined(mut curves: Vec<Vec<Point3>>, near: f64) -> Vec<Vec<Point3>> {
    let mut out = Vec::new();
    while let Some(mut run) = curves.pop() {
        // On from its end, then from its start.
        for _ in 0..2 {
            while let Some(end) = run.last().copied() {
                let meets = |p: Option<&Point3>| p.is_some_and(|p| p.distance(end) <= near);
                let Some(i) = curves
                    .iter()
                    .position(|c| meets(c.first()) || meets(c.last()))
                else {
                    break;
                };
                let mut next = curves.swap_remove(i);
                if !meets(next.first()) {
                    next.reverse();
                }
                run.extend(next);
            }
            run.reverse();
        }
        out.push(run);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{det, PI};

    /// The arc of radius `r` about (`x`, 0) from `from` to `to` degrees, in 5 degree chords.
    fn arc(x: f64, r: f64, from: i32, to: i32) -> Vec<Point3> {
        (from / 5..=to / 5)
            .map(|i| {
                let t = PI / 36.0 * f64::from(i);
                Vec3::new(x + r * det::cos(t), r * det::sin(t), 0.0)
            })
            .collect()
    }

    fn apart(curves: &[Vec<Point3>], ring: &[Point3]) -> bool {
        let k = Kernel::default();
        lie_apart(&k, curves.to_vec(), ring, Vec3::Z, 1e-6).unwrap()
    }

    /// The segment x = 0, y = -10 ... 10 against circles: one round it, one it runs into, one across
    /// its middle, and one beside it, 3 off.
    #[test]
    fn a_segment_is_apart_from_a_circle_beside_it() {
        let segment = [vec![Vec3::new(0.0, -10.0, 0.0), Vec3::new(0.0, 10.0, 0.0)]];
        assert!(!apart(&segment, &arc(0.0, 15.0, 0, 360)));
        assert!(!apart(&segment, &arc(8.0, 11.0, 0, 360)));
        assert!(!apart(&segment, &arc(0.0, 2.0, 0, 360)));
        assert!(apart(&segment, &arc(8.0, 5.0, 0, 360)));
        assert!(apart(&segment, &arc(100.0, 1.0, 0, 360)));
    }

    /// A circle of radius 10, in one piece or in two that run opposite ways, and three quarters of
    /// one: a circle of radius 9 or 11 about the same axis is not apart from any of them, one beside
    /// them is.
    #[test]
    fn a_circle_goes_round_one_inside_it() {
        let mut back = arc(0.0, 10.0, 180, 360);
        back.reverse();
        for curves in [
            vec![arc(0.0, 10.0, 0, 360)],
            vec![arc(0.0, 10.0, 0, 180), back],
            vec![arc(0.0, 10.0, 0, 270)],
        ] {
            assert!(!apart(&curves, &arc(0.0, 9.0, 0, 360)));
            assert!(!apart(&curves, &arc(0.0, 11.0, 0, 360)));
            assert!(!apart(&curves, &arc(0.0, 10.0, 0, 360)));
            assert!(apart(&curves, &arc(25.0, 10.0, 0, 360)));
        }
    }

    /// Two curves lie apart only where both do.
    #[test]
    fn one_curve_inside_is_enough() {
        let segment = |x: f64| vec![Vec3::new(x, -1.0, 0.0), Vec3::new(x, 1.0, 0.0)];
        let ring = arc(0.0, 5.0, 0, 360);
        assert!(!apart(&[segment(50.0), segment(0.0)], &ring));
        assert!(apart(&[segment(50.0), segment(60.0)], &ring));
    }
}
