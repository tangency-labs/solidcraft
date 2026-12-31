//! How far the constant-radius round of a straight edge between two flat faces reaches along
//! another edge of one of them, and whether it takes that edge up exactly: the three rounds at the
//! corner of a recess as deep as their radius (solidcraft#42385).

use crate::vector::{cross, dot, length, unit};

/// How far along an edge in the direction `beside` the round of `radius` of an edge in the
/// direction `rounded` reaches, measured from the corner where the two meet. Both edges are
/// straight and bound one flat face; `normals` are the outward unit normals of the two flat faces
/// the round rolls on, that one among them.
///
/// The ball touches each face along a line parallel to the rounded edge, `radius · tan(α / 2)`
/// from it, where `α` is the angle between the normals, for an outside and an inside edge alike.
/// With `n` and `m` the normals that tangent is `|n × m| / (1 + n · m)`. An edge at the angle `β`
/// to the rounded one meets the line `1 / sin(β)` times as far along itself.
///
/// `None` where there is no such point: faces in line with each other or folded back on each
/// other, edges in line with each other, or a number that is not finite.
#[must_use]
pub fn reach_along(
    normals: [[f64; 3]; 2],
    rounded: [f64; 3],
    beside: [f64; 3],
    radius: f64,
) -> Option<f64> {
    let [n, m] = normals;
    let (rounded, beside) = (unit(rounded)?, unit(beside)?);
    let from_edge = radius * length(cross(n, m)) / (1.0 + dot(n, m));
    let reach = from_edge / length(cross(rounded, beside));
    (reach.is_finite() && reach > 0.0).then_some(reach)
}

/// Whether a round that reaches `reach` along the straight edge between `ends`
/// ([`reach_along`]) ends at the edge's other end, within `tol`: the edge is then taken up whole,
/// with nothing of it left and nothing of the round past it.
#[must_use]
pub fn takes_up(ends: [[f64; 3]; 2], reach: f64, tol: f64) -> bool {
    let [[ax, ay, az], [bx, by, bz]] = ends;
    (length([bx - ax, by - ay, bz - az]) - reach).abs() <= tol
}

/// Whether a round of `radius` that reaches `reach` along the straight edge between `ends`
/// ([`reach_along`]) stops short of the edge's other end or runs past it by so little that the
/// strip between them is as good as part of the round: over the strip's width `w` a round leaves
/// its tangent plane by `w² / (2 · radius)`, and that is at most `flat`. `slant` is the sine of
/// the angle between the edge and the rounded one, so the width is measured square to the round.
#[must_use]
pub fn leaves_a_hair(ends: [[f64; 3]; 2], reach: f64, slant: f64, radius: f64, flat: f64) -> bool {
    let [[ax, ay, az], [bx, by, bz]] = ends;
    let width = (length([bx - ax, by - ay, bz - az]) - reach) * slant;
    width * width <= 2.0 * radius * flat
}

#[cfg(test)]
mod tests {
    use super::{leaves_a_hair, reach_along, takes_up};

    const UP: [f64; 3] = [0.0, 0.0, 1.0];
    const X: [f64; 3] = [1.0, 0.0, 0.0];

    /// Square faces: the round reaches its radius down the wall, whichever way the edges run.
    #[test]
    fn on_square_faces_the_reach_is_the_radius() {
        let wall = [0.0, 1.0, 0.0];
        for (along, down) in [(X, [0.0, 0.0, -1.0]), ([-7.0, 0.0, 0.0], [0.0, 0.0, 3.0])] {
            let reach = reach_along([UP, wall], along, down, 3.0).unwrap();
            assert!((reach - 3.0).abs() < 1e-12, "{reach}");
            let foot = [0.0, 0.0, -3.0];
            assert!(takes_up([[0.0; 3], foot], reach, 1e-6));
            assert!(!takes_up([[0.0; 3], foot], reach + 1e-3, 1e-6));
            assert!(!takes_up([[0.0; 3], foot], reach - 1e-3, 1e-6));
        }
    }

    /// A wall leaning 30 degrees off upright: the normals are 60 or 120 degrees apart, and the
    /// contact line lies r tan 30 or r tan 60 from the edge. An edge of the wall at 45 degrees to
    /// the rounded one meets it sqrt 2 times as far along.
    #[test]
    fn on_a_leaning_wall_and_along_a_slanted_edge_it_is_the_contact_line_that_counts() {
        let (s, c) = (0.5, f64::sqrt(0.75));
        for (lean, tangent) in [(s, 1.0 / f64::sqrt(3.0)), (-s, f64::sqrt(3.0))] {
            // the wall's direction square to x, and its normal
            let (fall, normal) = ([0.0, lean, -c], [0.0, c, lean]);
            let straight = reach_along([UP, normal], X, fall, 2.0).unwrap();
            assert!((straight - 2.0 * tangent).abs() < 1e-12, "{straight}");
            let slanted = reach_along([UP, normal], X, [1.0, lean, -c], 2.0).unwrap();
            assert!(
                (slanted - 2.0 * tangent * f64::sqrt(2.0)).abs() < 1e-12,
                "{slanted}"
            );
        }
    }

    /// A strip of width w beside a round of radius 8: w² / 16 against 1e-5 puts the limit at
    /// 0.01265 for a square edge, twice as far along an edge at 30 degrees to the round.
    #[test]
    fn a_hair_is_a_strip_the_round_hardly_leaves() {
        let foot = [[0.0; 3], [0.0, 0.0, 8.0]];
        for side in [1.0, -1.0] {
            assert!(leaves_a_hair(foot, 8.0 - side * 0.0126, 1.0, 8.0, 1e-5));
            assert!(!leaves_a_hair(foot, 8.0 - side * 0.0127, 1.0, 8.0, 1e-5));
            assert!(leaves_a_hair(foot, 8.0 - side * 0.0252, 0.5, 8.0, 1e-5));
            assert!(!leaves_a_hair(foot, 8.0 - side * 0.0254, 0.5, 8.0, 1e-5));
        }
        assert!(!leaves_a_hair(foot, f64::NAN, 1.0, 8.0, 1e-5));
    }

    #[test]
    fn faces_or_edges_in_line_have_no_reach() {
        let wall = [0.0, 1.0, 0.0];
        assert_eq!(reach_along([UP, UP], X, wall, 1.0), None);
        assert_eq!(reach_along([UP, [0.0, 0.0, -1.0]], X, wall, 1.0), None);
        assert_eq!(reach_along([UP, wall], X, X, 1.0), None);
        assert_eq!(reach_along([UP, wall], X, [0.0; 3], 1.0), None);
        assert_eq!(reach_along([UP, wall], X, [0.0, 0.0, 1.0], f64::NAN), None);
        assert!(!takes_up([[0.0; 3], X], f64::NAN, 1.0));
    }
}
