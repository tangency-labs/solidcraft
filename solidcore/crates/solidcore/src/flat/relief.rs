//! A router's corner reliefs for the rings of a flat part.
//!
//! A round bit leaves a round in every inside corner of a part's outline and holes. A ring's
//! vertex is a corner as [`crate::dogbone`] describes one: its walls are the ring's two edges
//! there, the material is on the ring's left and the void (where the bit runs) on its right, so a
//! corner turning right is an inside corner. [`ring_reliefs`] places each inside corner's relief
//! circle with the dogbone module's wedge computation, the one the reliefs along a solid's edges
//! use; [`super::finish::relieve_corners`] cuts the circles out of the part's material.
//!
//! Every function checks its input and returns [`SolidError::InvalidInput`] for a number that is
//! not finite or out of range; nothing here panics on input.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::dogbone::{self, Options, Skip};
use crate::math::Vec3;
use crate::{Result, SolidError};

use super::P2;

const OP: &str = "flat::relief";

/// Most vertices in a ring.
const MAX_RING: usize = 1_000_000;

/// The relief circle of an inside corner of a ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Relief {
    /// The circle's centre.
    pub(crate) centre: P2,
    /// Its radius: the bit's.
    pub(crate) radius: f64,
}

/// The relief circles of `ring`, a closed loop (the last vertex joins the first, which is not
/// repeated) with the material on its left: an outline counter-clockwise, a hole clockwise, as a
/// region's rings run. A corner turning right is an inside (concave) corner and gets a relief,
/// unless the wedge computation skips it (an angle past `max_angle`, or a minimal circle that
/// reaches neither wall); one turning left is convex and gets none, as does a point in line with
/// its neighbours. The circles come in the order of their corners.
///
/// # Errors
/// [`SolidError::InvalidInput`] for options out of range, fewer than 3 or more than
/// [`MAX_RING`] vertices, a coordinate that is not finite or a kilometre
/// ([`super::region::KM`], the flat module's bound) or more from the origin, a point
/// repeated by the next (the last and the first included), or a ring that folds straight back on
/// itself (a spike or slit of no width, which no bit cuts).
pub(crate) fn ring_reliefs(ring: &[P2], options: &Options) -> Result<Vec<Relief>> {
    let o = options.checked()?;
    check_ring(ring)?;
    let mut out = Vec::new();
    for (i, at) in ring.iter().enumerate() {
        let prev = if i == 0 { ring.last() } else { ring.get(i - 1) };
        let next = ring.get(i + 1).or_else(|| ring.first());
        let (Some(prev), Some(next)) = (prev, next) else {
            return Err(invalid("a ring's vertices"));
        };
        out.extend(corner(*prev, *at, *next, &o)?);
    }
    Ok(out)
}

/// The relief at `at`, reached from `prev` and left towards `next`, the material on the left;
/// `None` where the corner gets none. The options and points are checked by [`ring_reliefs`],
/// so `prev`, `at` and `next` are distinct.
///
/// # Errors
/// [`SolidError::InvalidInput`] where the ring folds straight back at `at`, and the wedge
/// computation's.
fn corner(prev: P2, at: P2, next: P2, o: &Options) -> Result<Option<Relief>> {
    let a = Vec3::new(prev[0] - at[0], prev[1] - at[1], 0.0);
    let b = Vec3::new(next[0] - at[0], next[1] - at[1], 0.0);
    let (la, lb) = (a.length(), b.length());
    // The walls' unit directions, as the wedge computation takes them.
    let (a, b) = (a / la, b / lb);
    // The turn from the incoming direction (-a) to the outgoing (b): its sine, the z of -a × b,
    // is negative for a right turn, with the material on the left an inside corner. A turn within
    // the straightness threshold either runs on in line (no corner) or folds straight back.
    let turn = -a.cross(b).z;
    if turn.abs() <= dogbone::STRAIGHT {
        if a.dot(b) > 0.0 {
            return Err(invalid("a ring folds back on itself"));
        }
        return Ok(None);
    }
    if turn > 0.0 {
        return Ok(None);
    }
    // The axis is the sheet's normal: a T-bone's side follows the turn about it.
    Ok(match dogbone::wedge_relief(a, b, Vec3::Z, la, lb, o)? {
        Ok(w) => Some(Relief {
            centre: [at[0] + w.centre.x, at[1] + w.centre.y],
            radius: o.radius,
        }),
        // No relief: the corner is more open than `max_angle` (the documented rule); a minimal
        // circle reaches neither wall and so cuts no material, the part the same without it
        // (the normal style's circle passes through the corner and always bites); an outside
        // corner, which the turn test above has already returned; and a solid edge's end
        // skips, which a corner of a ring, having no ends, never gets.
        Err(Skip::TooOpen | Skip::Unreached | Skip::Convex | Skip::Overhang | Skip::TooLong) => {
            None
        }
    })
}

fn check_ring(ring: &[P2]) -> Result<()> {
    if ring.len() < 3 || ring.len() > MAX_RING {
        return Err(invalid("a ring has 3 to 1 000 000 vertices"));
    }
    if !ring
        .iter()
        .flatten()
        .all(|c| c.is_finite() && c.abs() < super::region::KM)
    {
        return Err(invalid(
            "ring points must be finite and less than 10⁶ mm from the origin",
        ));
    }
    if ring.first() == ring.last() || ring.iter().zip(ring.iter().skip(1)).any(|(p, q)| p == q) {
        return Err(invalid("a ring repeats a point"));
    }
    Ok(())
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

    use super::*;
    use crate::dogbone::{Side, Style};

    const R: f64 = 1.5;

    fn opts(style: Style) -> Options {
        Options {
            radius: R,
            style,
            max_angle: PI,
        }
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    /// The centres of `reliefs`, each of radius `R`.
    fn centres(reliefs: &[Relief]) -> Vec<P2> {
        reliefs
            .iter()
            .map(|r| {
                assert_eq!(r.radius, R);
                r.centre
            })
            .collect()
    }

    fn assert_near(got: &[P2], want: &[P2]) {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (c, w) in got.iter().zip(want) {
            assert!(
                close(c[0], w[0], 1e-12) && close(c[1], w[1], 1e-12),
                "{c:?} {w:?}"
            );
        }
    }

    #[test]
    fn a_rectangular_hole_gets_four_reliefs_and_an_outline_none() {
        // A 20 x 12 hole runs clockwise: every corner turns right, an inside corner.
        let hole = [[0.0, 0.0], [0.0, 12.0], [20.0, 12.0], [20.0, 0.0]];
        let o = Options {
            radius: R,
            style: Style::Normal,
            max_angle: FRAC_PI_2,
        };
        // Each centre on its corner's bisector, R from the corner.
        let d = R * FRAC_1_SQRT_2;
        assert_near(
            &centres(&ring_reliefs(&hole, &o).unwrap()),
            &[[d, d], [d, 12.0 - d], [20.0 - d, 12.0 - d], [20.0 - d, d]],
        );
        // The same rectangle as an outline (counter-clockwise): four convex corners.
        let outline: Vec<P2> = hole.iter().rev().copied().collect();
        assert!(ring_reliefs(&outline, &o).unwrap().is_empty());
    }

    #[test]
    fn an_l_shaped_outline_has_one_inside_corner() {
        // Counter-clockwise L: five convex corners and the inside one at (10, 10).
        let l = [
            [0.0, 0.0],
            [30.0, 0.0],
            [30.0, 10.0],
            [10.0, 10.0],
            [10.0, 30.0],
            [0.0, 30.0],
        ];
        // The void at (10, 10) is the quadrant x > 10, y > 10.
        let d = R * FRAC_1_SQRT_2;
        assert_near(
            &centres(&ring_reliefs(&l, &opts(Style::Normal)).unwrap()),
            &[[10.0 + d, 10.0 + d]],
        );
    }

    #[test]
    fn a_slot_narrower_than_its_reliefs_still_gets_all_four() {
        // A 2 mm slot: the reliefs at both ends of each short edge overlap, and every corner
        // still gets its own.
        let slot = [[0.0, 0.0], [0.0, 2.0], [20.0, 2.0], [20.0, 0.0]];
        let d = R * FRAC_1_SQRT_2;
        assert_near(
            &centres(&ring_reliefs(&slot, &opts(Style::Normal)).unwrap()),
            &[[d, d], [d, 2.0 - d], [20.0 - d, 2.0 - d], [20.0 - d, d]],
        );
    }

    #[test]
    fn a_t_bone_sits_on_the_wall_it_bites() {
        // A T-bone on the longer (20 mm) walls bites them, not the 12 mm ones: each centre on the
        // line of its corner's 20 mm wall, R from the corner.
        let hole = [[0.0, 0.0], [0.0, 12.0], [20.0, 12.0], [20.0, 0.0]];
        let o = opts(Style::TBone { side: Side::Longer });
        assert_near(
            &centres(&ring_reliefs(&hole, &o).unwrap()),
            &[[R, 0.0], [R, 12.0], [20.0 - R, 12.0], [20.0 - R, 0.0]],
        );
    }

    /// The L-shaped outline of `an_l_shaped_outline_has_one_inside_corner`, with `extra`
    /// inserted after its inside corner (10, 10).
    fn l_with(extra: &[P2]) -> Vec<P2> {
        let mut l = vec![[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [10.0, 10.0]];
        l.extend_from_slice(extra);
        l.extend_from_slice(&[[10.0, 30.0], [0.0, 30.0]]);
        l
    }

    fn refused(ring: &[P2], o: &Options) -> &'static str {
        match ring_reliefs(ring, o) {
            Err(SolidError::InvalidInput { reason, .. }) => reason,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_repeated_point_is_refused() {
        let o = opts(Style::Normal);
        // The inside corner twice: neither copy would be a corner, and its relief would be lost.
        assert_eq!(
            refused(&l_with(&[[10.0, 10.0]]), &o),
            "a ring repeats a point"
        );
        // The last point repeating the first.
        let mut closed = l_with(&[]);
        closed.push([0.0, 0.0]);
        assert_eq!(refused(&closed, &o), "a ring repeats a point");
    }

    #[test]
    fn a_ring_folding_back_is_refused() {
        let o = opts(Style::Normal);
        // A slit of no width from (10, 10) to (15, 10) and back.
        assert_eq!(
            refused(&l_with(&[[15.0, 10.0]]), &o),
            "a ring folds back on itself"
        );
        // A point in line with its neighbours is no corner.
        assert_eq!(
            corner([0.0, 0.0], [1.0, 0.0], [2.0, 0.0], &o).unwrap(),
            None
        );
        // Folded back on itself, past the next point or short of it.
        for next in [[0.0, 0.0], [0.5, 0.0]] {
            assert!(
                corner([0.0, 0.0], [1.0, 0.0], next, &o).is_err(),
                "{next:?}"
            );
        }
    }

    #[test]
    fn a_corner_past_the_largest_angle_gets_none() {
        let o = Options {
            radius: R,
            style: Style::Normal,
            max_angle: 3.0 * PI / 4.0,
        };
        // Inside corners at the origin, the walls leaving along +x and at 150° and 135°.
        let wall = |deg: f64| {
            [
                10.0 * crate::math::det::cos(deg.to_radians()),
                10.0 * crate::math::det::sin(deg.to_radians()),
            ]
        };
        assert_eq!(
            corner([10.0, 0.0], [0.0, 0.0], wall(150.0), &o).unwrap(),
            None
        );
        assert!(corner([10.0, 0.0], [0.0, 0.0], wall(135.0), &o)
            .unwrap()
            .is_some());
    }

    #[test]
    fn turns_are_measured_on_unit_directions() {
        let o = opts(Style::Normal);
        // Along a diagonal: straight on, and folded back.
        assert_eq!(
            corner([0.0, 0.0], [1.0, 1.0], [2.0, 2.0], &o).unwrap(),
            None
        );
        assert!(corner([0.0, 0.0], [1.0, 1.0], [0.5, 0.5], &o).is_err());
        assert_eq!(
            corner([0.0, 0.0], [1.0, 1.0], [1.0, 2.0], &o).unwrap(),
            None
        );
        assert!(corner([0.0, 0.0], [1.0, 1.0], [2.0, 1.0], &o)
            .unwrap()
            .is_some());
        // Long edges turning by less than the straightness threshold (radians, not the cross
        // product of the edges, which is a million times larger here) are in line.
        let tiny = 2e-10f64;
        let long = [
            1000.0 * crate::math::det::cos(tiny),
            1000.0 * crate::math::det::sin(tiny),
        ];
        assert_eq!(corner([-1000.0, 0.0], [0.0, 0.0], long, &o).unwrap(), None);
        // Short edges turning by more than it are corners.
        let small = [
            1e-3 * crate::math::det::cos(1e-6f64),
            1e-3 * crate::math::det::sin(1e-6f64),
        ];
        assert_eq!(corner([-1e-3, 0.0], [0.0, 0.0], small, &o).unwrap(), None);
        // An inside corner of uneven edges is relieved whatever their lengths: a square corner,
        // its centre on the bisector.
        let Some(r) = corner([1000.0, 0.0], [0.0, 0.0], [0.0, 0.01], &o).unwrap() else {
            panic!()
        };
        let d = R * FRAC_1_SQRT_2;
        assert!(
            close(r.centre[0], d, 1e-12) && close(r.centre[1], d, 1e-12),
            "{r:?}"
        );
    }

    #[test]
    fn hostile_options_and_rings_are_refused() {
        let triangle = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        for radius in [0.0, -1.0, f64::NAN, f64::INFINITY, 2e6] {
            let o = Options {
                radius,
                style: Style::Normal,
                max_angle: PI,
            };
            assert!(ring_reliefs(&triangle, &o).is_err(), "{radius}");
        }
        let o = opts(Style::Normal);
        assert!(ring_reliefs(&[[0.0, 0.0], [1.0, 0.0]], &o).is_err());
        assert!(ring_reliefs(&[[0.0, 0.0], [1.0, f64::NAN], [0.0, 1.0]], &o).is_err());
        assert!(ring_reliefs(&[[0.0, 0.0], [1.0, 2e6], [0.0, 1.0]], &o).is_err());
    }
}
