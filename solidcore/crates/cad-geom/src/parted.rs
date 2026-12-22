//! Whether one of a few directions parts two sets of points: a quick look before an exact one.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// Whether one of `ways` parts the points `p` from the points `q`, and so their convex hulls:
/// along it, all of one set lies past all of the other but for at most `overlap` (mm). A way may
/// have any length. An empty set is parted from any other; a way with no length, or with a number
/// that is not finite in it or in a point, parts nothing.
#[must_use]
pub fn parted(p: &[Vec3], q: &[Vec3], ways: &[Vec3], overlap: f64) -> bool {
    if p.is_empty() || q.is_empty() {
        return true;
    }
    ways.iter().any(|way| {
        let reach = |points: &[Vec3]| {
            points.iter().map(|x| x.dot(*way)).fold(
                Some((f64::INFINITY, f64::NEG_INFINITY)),
                |ends, at| {
                    ends.filter(|_| at.is_finite())
                        .map(|(lo, hi)| (lo.min(at), hi.max(at)))
                },
            )
        };
        let (Some((p_lo, p_hi)), Some((q_lo, q_hi))) = (reach(p), reach(q)) else {
            return false;
        };
        let length = way.len();
        length > 0.0 && (p_hi - q_lo).min(q_hi - p_lo) <= overlap * length
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// The corners of a 1 mm cube at `at`.
    fn cube(at: Vec3) -> Vec<Vec3> {
        (0..8)
            .map(|k| {
                at + v(
                    f64::from(k & 1),
                    f64::from(k >> 1 & 1),
                    f64::from(k >> 2 & 1),
                )
            })
            .collect()
    }

    #[test]
    fn a_way_parts_two_cubes_only_where_a_gap_or_a_touch_lies_across_it() {
        let ways = [v(1.0, 0.0, 0.0)];
        assert!(parted(
            &cube(Vec3::ZERO),
            &cube(v(1.5, 0.0, 0.0)),
            &ways,
            0.0
        ));
        // Face on face, and either way round.
        assert!(parted(
            &cube(Vec3::ZERO),
            &cube(v(1.0, 0.0, 0.0)),
            &ways,
            0.0
        ));
        assert!(parted(
            &cube(v(1.0, 0.0, 0.0)),
            &cube(Vec3::ZERO),
            &ways,
            0.0
        ));
        // Apart along y only: the way along x does not say so, one along y does.
        assert!(!parted(
            &cube(Vec3::ZERO),
            &cube(v(0.0, 5.0, 0.0)),
            &ways,
            0.0
        ));
        assert!(parted(
            &cube(Vec3::ZERO),
            &cube(v(0.0, 5.0, 0.0)),
            &[v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)],
            0.0
        ));
        assert!(!parted(
            &cube(Vec3::ZERO),
            &cube(v(0.5, 0.5, 0.5)),
            &[v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(1.0, 1.0, 1.0)],
            0.0
        ));
    }

    #[test]
    fn the_allowance_is_in_mm_whatever_the_way_s_length() {
        for length in [1e-3, 1.0, 1e3] {
            let ways = [v(length, 0.0, 0.0)];
            assert!(
                parted(&cube(Vec3::ZERO), &cube(v(0.99, 0.0, 0.0)), &ways, 0.02),
                "{length}"
            );
            assert!(
                !parted(&cube(Vec3::ZERO), &cube(v(0.97, 0.0, 0.0)), &ways, 0.02),
                "{length}"
            );
        }
    }

    #[test]
    fn nothing_to_measure_parts_as_said() {
        let way = [v(1.0, 0.0, 0.0)];
        assert!(parted(&[], &cube(Vec3::ZERO), &way, 0.0));
        assert!(!parted(
            &cube(Vec3::ZERO),
            &cube(v(9.0, 0.0, 0.0)),
            &[Vec3::ZERO],
            0.0
        ));
        assert!(!parted(
            &cube(Vec3::ZERO),
            &cube(v(9.0, 0.0, 0.0)),
            &[v(f64::NAN, 0.0, 0.0)],
            0.0
        ));
        assert!(!parted(
            &cube(Vec3::ZERO),
            &[v(9.0, 0.0, 0.0), v(f64::INFINITY, 0.0, 0.0)],
            &way,
            0.0
        ));
    }
}
