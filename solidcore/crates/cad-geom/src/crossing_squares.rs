//! Squares that cross at the origin, as a view draws them round a model: how far they reach, and
//! which stretches of an edge lie behind another square for the viewer.

use cad_values::Vec3;

use crate::values::Aabb3;
use crate::vec_geom::Vec3Geom;

/// A stretch or a side distance below this share of its whole counts as none.
const NEGLIGIBLE: f64 = 1e-9;

/// Where a view is seen from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Viewer {
    /// A perspective view's eye.
    Eye(Vec3),
    /// A parallel view's direction from the scene toward the viewer.
    Toward(Vec3),
}

impl Viewer {
    /// The direction from `p` toward the viewer, not normalised.
    fn from(self, p: Vec3) -> Vec3 {
        match self {
            Viewer::Eye(eye) => eye - p,
            Viewer::Toward(dir) => dir,
        }
    }
}

/// A piece of a line, and whether a square hides it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    /// Where the piece starts.
    pub from: Vec3,
    /// Where the piece ends.
    pub to: Vec3,
    /// Whether a square comes between the piece and the viewer.
    pub hidden: bool,
}

/// The half side of squares centred on the origin, along the coordinate planes, that reach every
/// coordinate of `bounds`. `None` for an empty box, one that is not finite, or a point at the
/// origin.
#[must_use]
pub fn reach_from_origin(bounds: &Aabb3) -> Option<f64> {
    if bounds.is_empty() {
        return None;
    }
    let (lo, hi) = (bounds.min, bounds.max);
    let coordinates = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
    if !coordinates.iter().all(|c| c.is_finite()) {
        return None;
    }
    let reach = coordinates
        .iter()
        .fold(0.0, |reach: f64, c| reach.max(c.abs()));
    (reach > 0.0).then_some(reach)
}

/// The line from `a` to `b` cut into stretches, in order, where one of `squares` (corners in
/// order) comes between it and `viewer`. A square seen edge-on hides nothing, and so does one the
/// line lies in.
#[must_use]
pub fn stretches_behind(a: Vec3, b: Vec3, viewer: Viewer, squares: &[[Vec3; 4]]) -> Vec<Stretch> {
    let mut hidden: Vec<(f64, f64)> = squares
        .iter()
        .filter_map(|s| span_behind(a, b, viewer, s))
        .collect();
    hidden.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut out = Vec::new();
    let mut push = |t0: f64, t1: f64, hidden: bool| {
        if t1 - t0 > NEGLIGIBLE {
            out.push(Stretch {
                from: a.lerp(b, t0),
                to: a.lerp(b, t1),
                hidden,
            });
        }
    };
    let mut done = 0.0;
    for (t0, t1) in hidden {
        push(done, t0, false);
        push(t0.max(done), t1, true);
        done = t1.max(done);
    }
    push(done, 1.0, false);
    out
}

/// The parameters along `a`..`b` between which `square` hides the line from `viewer`: the part
/// inside the square's shadow, which is bounded by the square's own plane and one plane through
/// each side and the viewer. Each is linear along the line, so the part is one span.
fn span_behind(a: Vec3, b: Vec3, viewer: Viewer, square: &[Vec3; 4]) -> Option<(f64, f64)> {
    let [q0, q1, q2, q3] = *square;
    let centre = (q0 + q2) * 0.5;
    let normal = (q1 - q0).cross(q3 - q0);
    let front = normal.dot(viewer.from(q0));
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    // Keeps the part where a value that runs from `at_a` to `at_b` has the sign of `inside`.
    let mut keep = |at_a: f64, at_b: f64, inside: f64| -> Option<()> {
        let (fa, fb) = (at_a / inside, at_b / inside);
        if !(fa.is_finite() && fb.is_finite()) || (fa <= NEGLIGIBLE && fb <= NEGLIGIBLE) {
            return None;
        }
        if fa < 0.0 {
            t0 = t0.max(fa / (fa - fb));
        } else if fb < 0.0 {
            t1 = t1.min(fa / (fa - fb));
        }
        Some(())
    };
    // Behind the square's plane. `front` is zero for a square seen edge-on.
    keep(normal.dot(a - q0), normal.dot(b - q0), -front)?;
    for (p, q) in [(q0, q1), (q1, q2), (q2, q3), (q3, q0)] {
        let side = (q - p).cross(viewer.from(p));
        keep(side.dot(a - p), side.dot(b - p), side.dot(centre - p))?;
    }
    (t1 - t0 > NEGLIGIBLE).then_some((t0, t1))
}

#[cfg(test)]
mod tests {
    use super::{Stretch, Viewer, reach_from_origin, stretches_behind};
    use crate::values::Aabb3;
    use crate::vec_geom::Vec3Geom as _;
    use cad_values::Vec3;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// The square of half side 1 in the plane x = 0.
    fn yz() -> [Vec3; 4] {
        [
            v(0.0, -1.0, -1.0),
            v(0.0, 1.0, -1.0),
            v(0.0, 1.0, 1.0),
            v(0.0, -1.0, 1.0),
        ]
    }

    fn near(got: &[Stretch], want: &[(Vec3, Vec3, bool)]) {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, (from, to, hidden)) in got.iter().zip(want) {
            assert!(
                g.from.dist(*from) < 1e-9 && g.to.dist(*to) < 1e-9 && g.hidden == *hidden,
                "{g:?} is not {from:?}..{to:?} {hidden}"
            );
        }
    }

    #[test]
    fn the_reach_is_the_coordinate_farthest_from_the_origin() {
        let bounds = |min, max| Aabb3 { min, max };
        assert_eq!(
            reach_from_origin(&bounds(v(-3.0, 0.0, 1.0), v(2.0, 1.0, 2.5))),
            Some(3.0)
        );
        assert_eq!(
            reach_from_origin(&bounds(v(90.0, 4.0, 5.0), v(100.0, 8.0, 9.0))),
            Some(100.0),
            "far from the origin"
        );
        assert_eq!(reach_from_origin(&Aabb3::EMPTY), None);
        assert_eq!(reach_from_origin(&bounds(Vec3::ZERO, Vec3::ZERO)), None);
        assert_eq!(
            reach_from_origin(&bounds(v(0.0, 0.0, 0.0), v(f64::NAN, 1.0, 1.0))),
            None
        );
        assert_eq!(
            reach_from_origin(&bounds(v(0.0, 0.0, 0.0), v(f64::INFINITY, 1.0, 1.0))),
            None
        );
    }

    #[test]
    fn a_parallel_view_hides_the_part_of_a_line_behind_the_square() {
        // Seen from +X, the square covers y -1..1 of a line behind it, and nothing of one in front.
        let seen = Viewer::Toward(Vec3::X);
        let (a, b) = (v(-1.0, -2.0, 0.0), v(-1.0, 2.0, 0.0));
        near(
            &stretches_behind(a, b, seen, &[yz()]),
            &[
                (a, v(-1.0, -1.0, 0.0), false),
                (v(-1.0, -1.0, 0.0), v(-1.0, 1.0, 0.0), true),
                (v(-1.0, 1.0, 0.0), b, false),
            ],
        );
        let (a, b) = (v(1.0, -2.0, 0.0), v(1.0, 2.0, 0.0));
        near(&stretches_behind(a, b, seen, &[yz()]), &[(a, b, false)]);
        // A line through the square is hidden from where it passes the plane.
        let (a, b) = (v(-1.0, -0.5, 0.5), v(1.0, 0.5, 0.5));
        near(
            &stretches_behind(a, b, seen, &[yz()]),
            &[(a, v(0.0, 0.0, 0.5), true), (v(0.0, 0.0, 0.5), b, false)],
        );
    }

    #[test]
    fn an_eye_hides_more_the_farther_behind_the_line_is() {
        // The eye is 1 in front and the line 1 behind: the shadow is twice the square.
        let (a, b) = (v(-1.0, -4.0, 0.0), v(-1.0, 4.0, 0.0));
        near(
            &stretches_behind(a, b, Viewer::Eye(Vec3::X), &[yz()]),
            &[
                (a, v(-1.0, -2.0, 0.0), false),
                (v(-1.0, -2.0, 0.0), v(-1.0, 2.0, 0.0), true),
                (v(-1.0, 2.0, 0.0), b, false),
            ],
        );
    }

    #[test]
    fn edge_on_squares_and_lines_in_the_square_hide_nothing() {
        let (a, b) = (v(-1.0, -2.0, 0.0), v(-1.0, 2.0, 0.0));
        near(
            &stretches_behind(a, b, Viewer::Toward(Vec3::Y), &[yz()]),
            &[(a, b, false)],
        );
        let (a, b) = (v(0.0, -1.0, 1.0), v(0.0, 1.0, 1.0));
        near(
            &stretches_behind(a, b, Viewer::Toward(Vec3::X), &[yz()]),
            &[(a, b, false)],
        );
        let nan = v(f64::NAN, 0.0, 0.0);
        near(
            &stretches_behind(a, b, Viewer::Eye(nan), &[yz()]),
            &[(a, b, false)],
        );
    }

    #[test]
    fn two_squares_hide_the_union_of_their_parts() {
        let moved = yz().map(|p| p + v(0.5, 1.5, 0.0));
        let (a, b) = (v(-1.0, -2.0, 0.0), v(-1.0, 3.0, 0.0));
        let got = stretches_behind(a, b, Viewer::Toward(Vec3::X), &[moved, yz()]);
        let hidden: f64 = got
            .iter()
            .filter(|s| s.hidden)
            .map(|s| s.from.dist(s.to))
            .sum();
        let seen: f64 = got
            .iter()
            .filter(|s| !s.hidden)
            .map(|s| s.from.dist(s.to))
            .sum();
        assert!(
            (hidden - 3.5).abs() < 1e-9 && (seen - 1.5).abs() < 1e-9,
            "{got:?}"
        );
    }
}
