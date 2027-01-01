//! Triangles of a mesh sorted into groups, such as those behind each face a mesh is rebuilt with: a
//! triangle's corners and middle, the sides between two groups and the places that stand for a
//! group.

use std::collections::HashMap;

use cad_values::Vec3;

use crate::retained_triangle::area_and_signed_volume6;
use crate::vec_geom::Vec3Geom as _;
use crate::Aabb3;

/// The corners of triangle `t`, if the mesh has it.
#[must_use]
pub fn corners(positions: &[Vec3], triangles: &[[u32; 3]], t: u32) -> Option<[Vec3; 3]> {
    let &[a, b, c] = triangles.get(usize::try_from(t).ok()?)?;
    let at = |i: u32| positions.get(usize::try_from(i).ok()?).copied();
    Some([at(a)?, at(b)?, at(c)?])
}

/// The middle of a triangle.
#[must_use]
pub fn middle([a, b, c]: [Vec3; 3]) -> Vec3 {
    a + ((b - a) + (c - a)) / 3.0
}

/// The area of a mesh, without the triangles of corners it does not have.
#[must_use]
pub fn area(positions: &[Vec3], triangles: &[[u32; 3]]) -> f64 {
    let all = (0_u32..).take(triangles.len());
    let twice = |t| Some(area_and_signed_volume6(corners(positions, triangles, t)?, Vec3::ZERO).0);
    all.filter_map(twice).sum::<f64>() / 2.0
}

/// How much of a part to show round a place on it, such as the corner `at` of triangle `t`: half again
/// the distance to the triangle's farthest corner, and no less than a hundredth nor more than an
/// eighth of the mesh's diagonal. Nothing for a mesh without extent.
#[must_use]
pub fn surroundings(positions: &[Vec3], triangles: &[[u32; 3]], t: u32, at: Vec3) -> f64 {
    let whole = positions.iter().fold(Aabb3::EMPTY, |mut whole, p| {
        whole.add(*p);
        whole
    });
    let diagonal = if whole.is_empty() {
        0.0
    } else {
        whole.size().len()
    };
    let own = corners(positions, triangles, t).into_iter().flatten();
    let reach = own.map(|p| p.dist(at)).fold(0.0, f64::max);
    reach.min(diagonal / 8.0).max(diagonal / 100.0) * 1.5
}

/// The sides of the mesh's triangles between two groups, or between a group and a triangle in none.
/// Sides are matched by their corners' positions, so a mesh whose triangles share no corners has
/// them too.
#[must_use]
pub fn borders(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    group_of: &[Option<u32>],
) -> Vec<[Vec3; 2]> {
    let bits = |p: Vec3| [p.x, p.y, p.z].map(|c| (c + 0.0).to_bits());
    let mut open: HashMap<[[u64; 3]; 2], Option<u32>> = HashMap::new();
    let mut out = Vec::new();
    for (t, of) in (0_u32..).zip(group_of) {
        let Some([a, b, c]) = corners(positions, triangles, t) else {
            continue;
        };
        for (p, q) in [(a, b), (b, c), (c, a)] {
            let mut side = [bits(p), bits(q)];
            side.sort_unstable();
            match open.remove(&side) {
                Some(other) if other != *of => out.push([p, q]),
                Some(_) => {}
                None => {
                    open.insert(side, *of);
                }
            }
        }
    }
    out
}

/// Up to `most` triangles of `members` that stand for the group, with their middles: the roomiest
/// one first (the widest inscribed circle), then others spread over the group, for where that one
/// is hidden.
#[must_use]
pub fn places(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    members: &[u32],
    most: usize,
) -> Vec<(u32, Vec3)> {
    let room = |t: u32| {
        let [a, b, c] = corners(positions, triangles, t)?;
        let around = (b - a).len() + (c - b).len() + (a - c).len();
        let wide = (b - a).cross(c - a).len() / around;
        (wide.is_finite() && wide > 0.0).then_some((wide, t))
    };
    let roomiest = members
        .iter()
        .filter_map(|&t| room(t))
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
    let step = members.len().div_ceil(most.saturating_sub(1).max(1)).max(1);
    let spread = members.iter().copied().step_by(step);
    let first = roomiest.map(|(_, t)| t);
    first
        .into_iter()
        .chain(spread.filter(|&t| Some(t) != first))
        .take(most)
        .filter_map(|t| Some((t, middle(corners(positions, triangles, t)?))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2 × 1 strip of four triangles, each with corners of its own.
    fn strip() -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let positions = vec![
            p(0.0, 0.0),
            p(1.0, 0.0),
            p(1.0, 1.0),
            p(0.0, 0.0),
            p(1.0, 1.0),
            p(0.0, 1.0),
            p(1.0, 0.0),
            p(2.0, 0.0),
            p(2.0, 1.0),
            p(1.0, 0.0),
            p(2.0, 1.0),
            p(1.0, 1.0),
        ];
        (
            positions,
            vec![[0, 1, 2], [3, 4, 5], [6, 7, 8], [9, 10, 11]],
        )
    }

    #[test]
    fn borders_are_the_sides_two_groups_share() {
        let (positions, triangles) = strip();
        let between = |groups: [Option<u32>; 4]| borders(&positions, &triangles, &groups);
        assert!(between([Some(0); 4]).is_empty());
        let one = between([Some(0), Some(0), Some(1), Some(1)]);
        assert_eq!(one.len(), 1);
        assert!(one[0].iter().all(|p| p.x == 1.0), "{one:?}");
        assert_eq!(between([Some(0), None, Some(1), Some(1)]).len(), 2);
    }

    /// The unit cube: 6 mm².
    #[test]
    fn the_area_is_that_of_the_triangles() {
        let corner = |k: u32| Vec3::new(f64::from(k & 1), f64::from(k >> 1 & 1), f64::from(k >> 2));
        let positions: Vec<Vec3> = (0..8).map(corner).collect();
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let triangles: Vec<[u32; 3]> = faces
            .iter()
            .flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]])
            .collect();
        assert_eq!(area(&positions, &triangles), 6.0);
        assert_eq!(area(&positions, &[[0, 1, 99]]), 0.0);
    }

    /// Its triangle with a margin; on a fine mesh a hundredth of the part, on a coarse one an eighth; and
    /// nothing, not a broken number, where there is no extent.
    #[test]
    fn surroundings_stay_within_the_part() {
        let p = |x: f64| Vec3::new(x, 0.0, 0.0);
        let positions = [p(0.0), p(100.0), p(5.0), p(0.001), p(0.0)];
        let round = |t: [u32; 3]| surroundings(&positions, &[t], 0, p(0.0));
        assert_eq!(round([0, 2, 3]), 7.5);
        assert_eq!(round([0, 3, 4]), 1.5);
        assert_eq!(round([0, 1, 2]), 18.75);
        assert_eq!(round([0, 1, 99]), 1.5, "a triangle the mesh does not have");
        assert_eq!(surroundings(&[p(3.0); 3], &[[0, 1, 2]], 0, p(3.0)), 0.0);
        assert_eq!(surroundings(&[], &[], 0, p(0.0)), 0.0);
    }

    #[test]
    fn places_start_with_the_roomiest_triangle() {
        let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let positions = [
            p(0.0, 0.0),
            p(10.0, 0.0),
            p(10.0, 0.1),
            p(3.0, 3.0),
            p(0.0, 3.0),
        ];
        let triangles = [[0, 1, 2], [0, 3, 4], [0, 0, 1]];
        let at = places(&positions, &triangles, &[0, 1, 2], 8);
        assert_eq!(at.iter().map(|(t, _)| *t).collect::<Vec<_>>(), [1, 0, 2]);
        assert!((at[0].1 - p(1.0, 2.0)).len() < 1e-12);
        assert_eq!(places(&positions, &triangles, &[0, 1, 2], 1).len(), 1);
        assert!(places(&positions, &triangles, &[], 4).is_empty());
        assert!(
            places(&positions, &triangles, &[9], 4).is_empty(),
            "a triangle the mesh does not have"
        );
    }
}
