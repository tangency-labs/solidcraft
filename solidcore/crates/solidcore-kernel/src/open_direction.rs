//! Whether a lump of a part, short of some of its faces, still closes round.
//!
//! Not upstream. Delete Face takes a whole boss or pocket away where what is left of it cannot
//! stand as a solid. The test is a direction: the lump is open when some direction leaves it
//! without crossing any face it still has. Each face rules directions out: a plane those that
//! point out through it, a cylinder all but its axis, and any other face every direction (it is
//! treated as closing, so a lump is never called open on its account).
//!
//! The directions left are a polyhedral cone. When it holds a direction it holds one on an edge
//! of it: the negated normal of one plane, or the line where two (or one and a coordinate axis's
//! perpendicular plane) cross. [`open_direction`] tries those. The answer does not depend on which
//! way the normals point as long as they all point the same way (out of the material or out of
//! the air), since flipping every normal flips the cone.

use crate::eval::vec::VecExt as _;
use crate::math::Vec3;

/// How one face of the lump bounds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
    /// A plane, with its outward normal.
    Plane {
        /// The outward normal.
        n: Vec3,
    },
    /// A cylinder (or any face that lets only its axis through), with the axis's direction.
    Axis {
        /// The axis's direction.
        a: Vec3,
    },
    /// A face that closes every direction.
    Closed,
}

/// How many different plane normals a lump may have for [`open_direction`] to try its edges: it
/// tries the pairs of them, each against all, so the work grows with the cube of the count. Past
/// it the lump is not called open.
const MAX_NORMALS: usize = 128;

/// A unit direction leaving a lump bounded by `bounds` without crossing any of them, or `None`
/// where the lump closes round. `tol` bounds the sine of an angle: a direction within it of a
/// plane runs along the plane, which does not close it. No bounds at all are open. Planes with
/// the same normal (within `tol`) count once; a lump with more than [`MAX_NORMALS`] different
/// ones gives `None`, as one that closes round.
pub fn open_direction(bounds: &[Bound], tol: f64) -> Option<Vec3> {
    let mut normals: Vec<Vec3> = Vec::new();
    let mut axes = Vec::new();
    for b in bounds {
        match *b {
            Bound::Plane { n } => {
                let n = n.normalized()?;
                if !normals.iter().any(|m| (n - *m).len() <= tol) {
                    if normals.len() == MAX_NORMALS {
                        return None;
                    }
                    normals.push(n);
                }
            }
            Bound::Axis { a } => axes.push(a.normalized()?),
            Bound::Closed => return None,
        }
    }
    let fits = |d: Vec3| {
        normals.iter().all(|n| n.dot(d) <= tol) && axes.iter().all(|a| a.cross(d).len() <= tol)
    };
    let mut tries: Vec<Vec3> = Vec::new();
    if let Some(a) = axes.first() {
        tries.extend([*a, -*a]);
    } else if normals.is_empty() {
        return Some(Vec3::new(0.0, 0.0, 1.0));
    } else {
        let world = [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ];
        for (i, n) in normals.iter().enumerate() {
            tries.push(-*n);
            let across = normals.iter().skip(i + 1).chain(&world);
            tries.extend(
                across
                    .filter_map(|m| n.cross(*m).normalized())
                    .flat_map(|d| [d, -d]),
            );
        }
    }
    tries.into_iter().find(|d| fits(*d))
}

#[cfg(test)]
mod tests {
    use super::{open_direction, Bound};
    use crate::math::det::{cos, sin};
    use crate::math::Vec3;

    fn plane(x: f64, y: f64, z: f64) -> Bound {
        Bound::Plane {
            n: Vec3::new(x, y, z),
        }
    }

    #[test]
    fn a_box_boss_closes_and_opens_where_a_side_or_its_top_is_missing() {
        // The boss's faces and its base, the base seen from the boss (pointing down).
        let all = [
            plane(1.0, 0.0, 0.0),
            plane(-1.0, 0.0, 0.0),
            plane(0.0, 1.0, 0.0),
            plane(0.0, -1.0, 0.0),
            plane(0.0, 0.0, 1.0),
            plane(0.0, 0.0, -1.0),
        ];
        assert_eq!(open_direction(&all, 1e-9), None);
        for k in 0..5 {
            let short: Vec<Bound> = all
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != k)
                .map(|(_, b)| *b)
                .collect();
            let d = open_direction(&short, 1e-9).unwrap_or_else(|| panic!("{k}"));
            let Bound::Plane { n } = all[k] else {
                unreachable!()
            };
            assert!(n.dot(d) > 0.5, "{k}: {d:?}");
        }
    }

    #[test]
    fn a_tetra_short_of_a_face_is_open_and_whole_is_closed() {
        let sides = [
            plane(0.0, -2.0, 1.0),
            plane(2.0, 1.0, 1.0),
            plane(-2.0, 1.0, 1.0),
            plane(0.0, 0.0, -1.0),
        ];
        assert_eq!(open_direction(&sides, 1e-9), None);
        assert!(open_direction(&sides[1..], 1e-9).is_some());
    }

    #[test]
    fn a_pin_is_open_without_its_wall_or_its_top_and_a_dome_closes() {
        let (wall, top, base) = (
            Bound::Axis {
                a: Vec3::new(0.0, 0.0, 1.0),
            },
            plane(0.0, 0.0, 1.0),
            plane(0.0, 0.0, -1.0),
        );
        assert_eq!(open_direction(&[wall, top, base], 1e-9), None);
        assert_eq!(
            open_direction(&[wall, base], 1e-9),
            Some(Vec3::new(0.0, 0.0, 1.0))
        );
        assert!(open_direction(&[top, base], 1e-9).is_some_and(|d| d.z.abs() < 1e-9));
        assert_eq!(open_direction(&[Bound::Closed, base], 1e-9), None);
    }

    #[test]
    fn a_hex_prism_short_of_a_side_still_closes_and_short_of_two_opens() {
        // Its two sides beside the missing one lean over the gap: the rest closes round (the
        // plain heal makes it a pentagon).
        let h = 3f64.sqrt() / 2.0;
        let mut sides = vec![
            plane(1.0, 0.0, 0.0),
            plane(0.5, h, 0.0),
            plane(-0.5, h, 0.0),
            plane(-1.0, 0.0, 0.0),
            plane(-0.5, -h, 0.0),
            plane(0.5, -h, 0.0),
            plane(0.0, 0.0, 1.0),
            plane(0.0, 0.0, -1.0),
        ];
        assert_eq!(open_direction(&sides, 1e-9), None);
        sides.remove(0);
        assert_eq!(open_direction(&sides, 1e-9), None);
        sides.remove(0);
        assert!(open_direction(&sides, 1e-9).is_some());
    }

    /// A boss whose faces are cut into thousands of coplanar facets has few distinct normals:
    /// the answer is the box's, and it comes at once.
    #[test]
    fn a_boss_of_many_coplanar_facets_is_as_quick_as_a_box() {
        let faces = [
            plane(1.0, 0.0, 0.0),
            plane(-1.0, 0.0, 0.0),
            plane(0.0, 1.0, 0.0),
            plane(0.0, -1.0, 0.0),
            plane(0.0, 0.0, 1.0),
            plane(0.0, 0.0, -1.0),
        ];
        let many = |skip: Option<usize>| -> Vec<Bound> {
            faces
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != skip)
                .flat_map(|(_, b)| std::iter::repeat_n(*b, 300))
                .collect()
        };
        let start = std::time::Instant::now();
        assert_eq!(open_direction(&many(None), 1e-9), None);
        assert!(open_direction(&many(Some(4)), 1e-9).is_some_and(|d| d.z > 0.5));
        assert!(start.elapsed().as_secs_f64() < 1.0, "{:?}", start.elapsed());
    }

    /// A round boss of a thousand sides is more faces than a lump this test is asked of has: past
    /// the cap it is not called open, however quickly that is found out.
    #[test]
    fn a_boss_of_more_distinct_faces_than_the_cap_is_not_called_open() {
        let sides = |n: usize| -> Vec<Bound> {
            (0..n)
                .map(|i| {
                    let t = std::f64::consts::TAU * i as f64 / n as f64;
                    plane(cos(t), sin(t), 0.0)
                })
                .chain([plane(0.0, 0.0, -1.0)])
                .collect()
        };
        // short of its top it is open upward while the sides are few
        assert!(open_direction(&sides(24), 1e-9).is_some());
        let start = std::time::Instant::now();
        assert_eq!(open_direction(&sides(1000), 1e-9), None);
        assert!(start.elapsed().as_secs_f64() < 1.0, "{:?}", start.elapsed());
    }
}
