//! A plane between two point sets' hulls.
//!
//! For any direction `u`, the least `u . p` of one set less the largest `u . q` of the other is a
//! lower bound of the distance of their hulls (over `|u|`). So a direction proves by itself, and
//! finding a good one needs no proof: [`between`] looks for it with the algorithm of Gilbert,
//! Johnson and Keerthi (1988, *A fast procedure for computing the distance between complex
//! objects in three-dimensional space*), and the caller takes the gap of the direction it is given
//! ([`gap`]), less what the points' rounding can carry.

use solidcore_kernel::Vec3;

/// The most steps one search makes; each adds the pair of points farthest along the direction.
const STEPS: usize = 24;

/// The least `u . p`, and the point that has it.
fn least(points: &[Vec3], u: Vec3) -> (f64, Vec3) {
    points
        .iter()
        .fold((f64::INFINITY, Vec3::ZERO), |(least, at), &p| {
            let d = p.dot(u);
            if d < least {
                (d, p)
            } else {
                (least, at)
            }
        })
}

/// `min u . a - max u . b` over the two sets, as computed.
#[must_use]
pub(super) fn gap(a: &[Vec3], b: &[Vec3], u: Vec3) -> f64 {
    least(a, u).0 + least(b, -u).0
}

/// Up to four points, and how many of them count.
#[derive(Clone, Copy)]
struct Simplex {
    points: [Vec3; 4],
    count: usize,
}

impl Simplex {
    fn of(points: &[Vec3]) -> Self {
        let mut out = Self {
            points: [Vec3::ZERO; 4],
            count: 0,
        };
        for (slot, &p) in out.points.iter_mut().zip(points) {
            *slot = p;
            out.count += 1;
        }
        out
    }
}

/// The point of segment `ab` nearest the origin, and the ends it needs.
fn on_segment(a: Vec3, b: Vec3) -> (Vec3, Simplex) {
    let ab = b - a;
    let along = -a.dot(ab);
    let whole = ab.length_squared();
    if along <= 0.0 || whole <= 0.0 {
        (a, Simplex::of(&[a]))
    } else if along >= whole {
        (b, Simplex::of(&[b]))
    } else {
        (a + ab * (along / whole), Simplex::of(&[a, b]))
    }
}

/// The nearer of two answers.
fn nearer(x: (Vec3, Simplex), y: (Vec3, Simplex)) -> (Vec3, Simplex) {
    if y.0.length_squared() < x.0.length_squared() {
        y
    } else {
        x
    }
}

/// The point of triangle `abc` nearest the origin, and the corners it needs.
fn on_triangle(a: Vec3, b: Vec3, c: Vec3) -> (Vec3, Simplex) {
    let normal = (b - a).cross(c - a);
    let area = normal.length_squared();
    let inside = area > 0.0
        && a.cross(b).dot(normal) >= 0.0
        && b.cross(c).dot(normal) >= 0.0
        && c.cross(a).dot(normal) >= 0.0;
    if inside {
        return (normal * (a.dot(normal) / area), Simplex::of(&[a, b, c]));
    }
    nearer(nearer(on_segment(a, b), on_segment(b, c)), on_segment(c, a))
}

/// The point of the simplex nearest the origin and the corners it needs; `None` when the origin
/// is inside a tetrahedron.
fn nearest(s: &Simplex) -> Option<(Vec3, Simplex)> {
    let [a, b, c, d] = s.points;
    match s.count {
        0 | 1 => Some((a, *s)),
        2 => Some(on_segment(a, b)),
        3 => Some(on_triangle(a, b, c)),
        _ => [(a, b, c, d), (a, b, d, c), (a, c, d, b), (b, c, d, a)]
            .into_iter()
            .filter(|&(p, q, r, apex)| {
                // the origin is on the side of this face the tetrahedron is not on
                let normal = (q - p).cross(r - p);
                p.dot(normal) * (apex - p).dot(normal) >= 0.0
            })
            .map(|(p, q, r, _)| on_triangle(p, q, r))
            .reduce(nearer),
    }
}

/// A unit direction along which the hulls of `a` and `b` are `want` apart, or as far as the
/// search found, with that gap; the direction leads from `b` to `a`. Starts from `hint` when it
/// has a length. Stops early once the hulls are known to be nearer than `want`, unless that is
/// infinite: then the gap is their distance.
pub(super) fn between(a: &[Vec3], b: &[Vec3], want: f64, hint: Vec3) -> (f64, Vec3) {
    let (mut best, mut direction) = (f64::NEG_INFINITY, Vec3::ZERO);
    let mut toward = hint;
    if toward.length_squared() == 0.0 {
        if let (Some(&p), Some(&q)) = (a.first(), b.first()) {
            toward = p - q;
        }
    }
    if toward.length_squared() == 0.0 {
        toward = Vec3::Z;
    }
    let mut simplex = Simplex::of(&[]);
    for step in 0..STEPS {
        let length = toward.length();
        if !(length > 0.0 && length.is_finite()) {
            break;
        }
        let u = toward / length;
        let ((low, p), (high, q)) = (least(a, u), least(b, -u));
        let gap = low + high;
        if gap > best {
            (best, direction) = (gap, u);
        }
        // (`toward` is a vector between points of the hulls from the second step on)
        let near = want.is_finite() && length < want;
        if best >= want || (step > 0 && (near || length - gap <= 1e-9 * length)) {
            break;
        }
        let Some(slot) = simplex.points.get_mut(simplex.count) else {
            break;
        };
        *slot = p - q;
        simplex.count += 1;
        let Some((x, kept)) = nearest(&simplex) else {
            break;
        };
        (toward, simplex) = (x, kept);
        if simplex.count == 4 {
            break;
        }
    }
    (best, direction)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(at: Vec3, half: f64) -> Vec<Vec3> {
        (0..8)
            .map(|i| {
                let s = |bit: usize| if i & bit == 0 { -half } else { half };
                at + Vec3::new(s(1), s(2), s(4))
            })
            .collect()
    }

    /// Two cubes face to face, edge to edge and corner to corner: the distances by hand.
    #[test]
    fn the_gap_is_the_distance_of_the_hulls() {
        let a = cube(Vec3::ZERO, 1.0);
        for (at, distance) in [
            (Vec3::new(5.0, 0.3, -0.2), 3.0),
            (Vec3::new(5.0, 6.0, 0.4), 5.0),
            (Vec3::new(3.0, 4.0, 4.0), 3.0),
            (Vec3::new(-4.5, 0.0, 0.0), 2.5),
        ] {
            let b = cube(at, 1.0);
            let (found, u) = between(&a, &b, f64::INFINITY, Vec3::ZERO);
            assert!((found - distance).abs() < 1e-9, "{at:?}: {found}");
            assert!((gap(&a, &b, u) - found).abs() < 1e-12);
            assert!((u.length() - 1.0).abs() < 1e-12);
            assert!(u.dot(at) < 0.0, "the direction leads from b to a");
            // enough is enough: no more than asked is looked for
            assert!(between(&a, &b, 0.5, Vec3::ZERO).0 >= 0.5);
        }
    }

    #[test]
    fn hulls_that_meet_have_no_gap() {
        let a = cube(Vec3::ZERO, 1.0);
        for at in [
            Vec3::ZERO,
            Vec3::new(1.5, 1.5, 0.0),
            Vec3::new(0.2, 0.1, 1.9),
        ] {
            assert!(
                between(&a, &cube(at, 1.0), 0.1, Vec3::ZERO).0 <= 1e-12,
                "{at:?}"
            );
        }
        // a pin through a plate, and a segment through a triangle
        let plate: Vec<Vec3> = cube(Vec3::ZERO, 10.0)
            .into_iter()
            .map(|p| Vec3::new(p.x, p.y, p.z * 1e-3))
            .collect();
        let pin = [Vec3::new(3.0, 2.0, -5.0), Vec3::new(3.0, 2.0, 5.0)];
        assert!(between(&plate, &pin, 1.0, Vec3::ZERO).0 <= 1e-9);
    }
}
