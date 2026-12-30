//! Whether faces of a polygon mesh enclose a space, and how much of it they cover.

use std::collections::{BTreeMap, HashMap};

use crate::{polygon_normals, vector};

/// The corners of each face. `starts` says where each face's corners begin in `corners` and, last,
/// where they end.
fn faces<'a>(starts: &'a [u32], corners: &'a [u32]) -> impl Iterator<Item = &'a [u32]> {
    starts
        .iter()
        .zip(starts.iter().skip(1))
        .map(|(&from, &to)| corners.get(from as usize..to as usize).unwrap_or_default())
}

/// Whether the faces `chosen` picks close: along every edge as many run one way as the other.
/// Points at one place are one point, however often the mesh lists them.
#[must_use]
pub fn is_closed(
    points: &[[f64; 3]],
    starts: &[u32],
    corners: &[u32],
    chosen: impl Fn(usize) -> bool,
) -> bool {
    let mut places: HashMap<[u64; 3], u32> = HashMap::new();
    let mut place = |point: u32| {
        // `+ 0.0` makes a negative zero the same place as a positive one.
        let key = points.get(point as usize)?.map(|v| (v + 0.0).to_bits());
        let next = places.len() as u32;
        Some(*places.entry(key).or_insert(next))
    };
    let mut balance: BTreeMap<(u32, u32), i64> = BTreeMap::new();
    let mut any = false;
    for (_, face) in faces(starts, corners)
        .enumerate()
        .filter(|(i, _)| chosen(*i))
    {
        any = true;
        for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
            let (Some(a), Some(b)) = (place(a), place(b)) else {
                return false;
            };
            if a != b {
                *balance.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
    }
    any && balance.values().all(|&b| b == 0)
}

/// The area of the faces of each group, `group` giving a face's.
#[must_use]
pub fn group_areas(
    points: &[[f64; 3]],
    starts: &[u32],
    corners: &[u32],
    group: impl Fn(usize) -> u32,
) -> BTreeMap<u32, f64> {
    let mut areas = BTreeMap::new();
    for (i, face) in faces(starts, corners).enumerate() {
        let at: Vec<[f64; 3]> = face
            .iter()
            .filter_map(|&p| points.get(p as usize).copied())
            .collect();
        *areas.entry(group(i)).or_insert(0.0) +=
            vector::length(polygon_normals::area_vector(&at)) / 2.0;
    }
    areas
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1 x 2 x 3 box, its last face on points of its own.
    #[test]
    fn a_box_closes_and_its_sides_alone_do_not() {
        let mut points: Vec<[f64; 3]> = (0..8u8)
            .map(|i| [0, 1, 2].map(|axis| f64::from(i >> axis & 1) * f64::from(axis + 1)))
            .collect();
        points.extend([4, 5, 7, 6].map(|i: usize| points[i]));
        points[8][0] = -0.0;
        let starts: Vec<u32> = (0..=6).map(|i| i * 4).collect();
        let corners = [
            0, 4, 6, 2, 1, 3, 7, 5, 0, 1, 5, 4, 2, 6, 7, 3, 0, 2, 3, 1, 8, 9, 10, 11,
        ];
        assert!(is_closed(&points, &starts, &corners, |_| true));
        assert!(!is_closed(&points, &starts, &corners, |f| f < 5));
        assert!(!is_closed(&points, &starts, &corners, |_| false));
        assert!(!is_closed(&points[..8], &starts, &corners, |_| true));
        let turned: Vec<u32> = corners[..20]
            .iter()
            .copied()
            .chain([11, 10, 9, 8])
            .collect();
        assert!(!is_closed(&points, &starts, &turned, |_| true));
        // Sides across X, across Y and across Z.
        let areas = group_areas(&points, &starts, &corners, |f| f as u32 / 2);
        assert_eq!(areas, BTreeMap::from([(0, 12.0), (1, 6.0), (2, 4.0)]));
    }
}
