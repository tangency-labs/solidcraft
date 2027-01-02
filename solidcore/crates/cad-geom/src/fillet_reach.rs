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

/// How far a round may leave the flat face beside it, in mm, over the strip left of that face for the
/// strip to be a hair ([`leaves_a_hair`]). A round built on such a strip came out wrong up to 1e-5, on
/// blocks from 2 to 2000 mm, and right from there on; this is twice that.
const HAIR_SAG: f64 = 2e-5;

/// Whether what is left of a straight edge, `left` from end to end, beside a straight edge in the
/// direction `rounded` is no more than a hair for a round of `radius` of that one: over a strip `w`
/// wide a round leaves its flat side by `w² / 2r` (solidcraft#45862). `None` where `rounded` has no
/// direction.
#[must_use]
pub fn leaves_a_hair(left: [f64; 3], rounded: [f64; 3], radius: f64) -> Option<bool> {
    let width = length(cross(left, unit(rounded)?));
    Some(width * width <= 2.0 * radius * HAIR_SAG)
}

/// Whether the straight edge from the first of `ends`, a point of the flat face with the outward
/// unit normal `normal`, to the second leaves the face on its outer side. The round of an outside
/// edge of that face through that point lies on the inner side, so it takes nothing of such an edge.
#[must_use]
pub fn stands_off(normal: [f64; 3], ends: [[f64; 3]; 2]) -> bool {
    let [[ax, ay, az], [bx, by, bz]] = ends;
    unit([bx - ax, by - ay, bz - az]).is_some_and(|along| dot(normal, along) > 1e-9)
}

#[cfg(test)]
mod tests {
    use super::{leaves_a_hair, reach_along, stands_off, takes_up};

    const UP: [f64; 3] = [0.0, 0.0, 1.0];
    const X: [f64; 3] = [1.0, 0.0, 0.0];

    /// A round of 100 leaves its flat side by 2e-5 over `√(2 · 100 · 2e-5)` = 0.0632455... mm. Only the
    /// width square to the rounded edge counts: an edge left at 30° to it is twice as long.
    #[test]
    fn a_hair_is_measured_square_to_the_rounded_edge() {
        for (width, hair) in [(0.0632, true), (0.0633, false)] {
            let run = width * 1.732;
            for left in [[0.0, width, 0.0], [0.0, 0.0, -width], [run, width, 0.0]] {
                assert_eq!(
                    leaves_a_hair(left, [-7.0, 0.0, 0.0], 100.0),
                    Some(hair),
                    "{left:?}"
                );
            }
        }
        assert_eq!(leaves_a_hair([0.0, 1.0, 0.0], [0.0; 3], 100.0), None);
    }

    /// Off a floor: an edge up from it, square or leaning, but none that goes down, lies in it, or
    /// has no length.
    #[test]
    fn only_an_edge_on_the_outer_side_stands_off_a_face() {
        let foot = [3.0, -2.0, 5.0];
        let to = |d: [f64; 3]| [foot, [foot[0] + d[0], foot[1] + d[1], foot[2] + d[2]]];
        assert!(stands_off(UP, to([0.0, 0.0, 0.5])));
        assert!(stands_off(UP, to([4.0, 0.0, 0.5])));
        for d in [[0.0, 0.0, -0.5], [4.0, 0.0, -0.5], X, [0.0; 3]] {
            assert!(!stands_off(UP, to(d)), "{d:?}");
        }
    }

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
