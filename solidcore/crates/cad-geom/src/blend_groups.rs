//! Whether several blends made in one call kept apart, judged from the boxes of the faces of the
//! body before and after them (#6478): a pattern's copies of a round, blended together, give the
//! body one blend of each copy after the other gives only where no two copies' blends meet.

use std::collections::{BTreeMap, BTreeSet};

use crate::Aabb3;
use cad_values::Vec3;

/// Whether the faces a set of blends added or changed fall in groups that each lie near the picks
/// of exactly one copy.
///
/// `old` and `new` are the boxes of every face of the body before and after the blends, and
/// `copies` holds each copy's pick points, which lie on the edges it blends. A face of `new` whose
/// box matches an unused box of `old` within `tol` (a box worked out again from a rebuilt body may
/// differ in its last bits) is one the blends left alone. The others, each widened by `tol`, are
/// grouped with every one whose widened box meets theirs. A blend changes only the faces about its
/// edges, so two copies whose blends met would share a face, an edge or a vertex in `new`, and
/// their faces would fall in one group: the boxes hold their faces, so groups apart hold blends
/// apart.
///
/// `false` when a group lies within `tol` of two copies' picks, or of none (a change no copy
/// explains); `true` otherwise, also when nothing changed. Both the matching and the grouping sort
/// the boxes along x and sweep them, so the cost is about `n log n` for `n` faces when the boxes
/// do not pile up along x.
#[must_use]
pub fn blends_kept_apart(old: &[Aabb3], new: &[Aabb3], copies: &[Vec<Vec3>], tol: f64) -> bool {
    let changed = changed_boxes(old, new, tol);
    let groups = groups_of_meeting(&changed);
    // The copy each group lies near: one at most, and at least one.
    let mut owner: BTreeMap<usize, Option<usize>> = BTreeMap::new();
    for (b, group) in changed.iter().zip(groups.iter()) {
        let near: BTreeSet<usize> = copies
            .iter()
            .enumerate()
            .filter(|(_, picks)| picks.iter().any(|p| b.distance_to(*p) <= tol))
            .map(|(c, _)| c)
            .collect();
        let slot = owner.entry(*group).or_insert(None);
        for c in near {
            match *slot {
                None => *slot = Some(c),
                Some(o) if o == c => {}
                Some(_) => return false,
            }
        }
    }
    owner.values().all(Option::is_some)
}

/// The boxes of `new` with no match in `old` within `tol`, each widened by `tol`. Each box of
/// `old` matches one box of `new` at most.
fn changed_boxes(old: &[Aabb3], new: &[Aabb3], tol: f64) -> Vec<Aabb3> {
    let mut old: Vec<Aabb3> = old.to_vec();
    old.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    let mut used = vec![false; old.len()];
    let same = |a: &Aabb3, b: &Aabb3| {
        let (ga, gb) = (a.inflated(tol), b.inflated(tol));
        ga.contains(b.min) && ga.contains(b.max) && gb.contains(a.min) && gb.contains(a.max)
    };
    let mut changed = Vec::new();
    for b in new {
        // The old boxes that can match start within `grown` along x, and stop past it.
        let grown = b.inflated(tol);
        let from = old.partition_point(|o| o.min.x < grown.min.x);
        let found = old
            .iter()
            .zip(used.iter())
            .enumerate()
            .skip(from)
            .take_while(|(_, (o, _))| o.min.x <= grown.max.x)
            .find(|(_, (o, u))| !**u && same(o, b))
            .map(|(i, _)| i);
        match found.and_then(|i| used.get_mut(i)) {
            Some(u) => *u = true,
            None => changed.push(grown),
        }
    }
    changed
}

/// For each box of `boxes`, the group it falls in: boxes whose boxes meet, directly or through
/// others, share one group (a union-find over a sweep along x). A group is named by one of its
/// boxes' places.
#[must_use]
pub fn groups_of_meeting(boxes: &[Aabb3]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    let coordinates = |i: usize| {
        boxes
            .get(i)
            .map(|b| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z])
    };
    order.sort_by(|&a, &b| {
        coordinates(a)
            .into_iter()
            .flatten()
            .zip(coordinates(b).into_iter().flatten())
            .map(|(a, b)| a.total_cmp(&b))
            .find(|o| !o.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut parent: Vec<usize> = (0..boxes.len()).collect();
    // Coincident boxes already belong to one component. Sweep one representative, avoiding
    // a quadratic number of pair visits for repeated geometry before its group can be refused.
    let mut unique = Vec::new();
    let mut previous: Option<usize> = None;
    for i in order {
        match previous.filter(|p| coordinates(*p) == coordinates(i)) {
            Some(p) => {
                if let Some(slot) = parent.get_mut(i) {
                    *slot = p;
                }
            }
            None => {
                unique.push(i);
                previous = Some(i);
            }
        }
    }
    let order = unique;
    for (k, &i) in order.iter().enumerate() {
        let Some(a) = boxes.get(i) else { continue };
        for &j in order.iter().skip(k + 1) {
            let Some(b) = boxes.get(j) else { continue };
            if b.min.x > a.max.x {
                break;
            }
            if a.meets(b) {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                if let Some(slot) = parent.get_mut(ri) {
                    *slot = rj;
                }
            }
        }
    }
    (0..boxes.len()).map(|i| root(&mut parent, i)).collect()
}

/// The root of `i` in the union-find `parent`, halving the path on the way.
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&p) = parent.get(i) {
        if p == i {
            break;
        }
        let up = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(i) {
            *slot = up;
        }
        i = p;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(x: f64, y: f64, z: f64, size: f64) -> Aabb3 {
        Aabb3 {
            min: Vec3::new(x, y, z),
            max: Vec3::new(x + size, y + size, z + size),
        }
    }

    #[test]
    fn coincident_boxes_use_one_sweep_representative() {
        let mut boxes = vec![cube(0.0, 0.0, 0.0, 1.0); 50_000];
        boxes.push(cube(0.5, 0.0, 0.0, 1.0));
        boxes.push(cube(10.0, 0.0, 0.0, 1.0));
        let groups = groups_of_meeting(&boxes);
        assert!(groups.iter().take(50_001).all(|g| *g == groups[0]));
        assert_ne!(groups[50_001], groups[0]);
    }

    /// The plate's top, unchanged, and two copies' rounds (two faces each), each about its own
    /// pick: kept apart. The same two copies' faces meeting (the second copy's round grown into
    /// the first's): not kept.
    #[test]
    fn blends_about_their_own_picks_are_apart_and_meeting_ones_are_not() {
        let tol = 1e-6;
        let top = Aabb3 {
            min: Vec3::new(0.0, 0.0, 10.0),
            max: Vec3::new(60.0, 20.0, 10.0),
        };
        let old = [top];
        let copies = vec![
            vec![Vec3::new(11.0, 10.0, 10.0)],
            vec![Vec3::new(23.0, 10.0, 10.0)],
        ];
        let apart = [
            top,
            cube(10.0, 9.0, 9.0, 2.0),
            cube(10.5, 9.5, 9.0, 1.0),
            cube(22.0, 9.0, 9.0, 2.0),
        ];
        assert!(blends_kept_apart(&old, &apart, &copies, tol));
        let meeting = [
            top,
            cube(10.0, 9.0, 9.0, 2.0),
            cube(11.5, 9.0, 9.0, 11.0),
            cube(22.0, 9.0, 9.0, 2.0),
        ];
        assert!(!blends_kept_apart(&old, &meeting, &copies, tol));
    }

    /// A face whose box moved by less than the tolerance is one the blends left alone; moved by
    /// more, it is a change, and one near no copy's picks keeps the one-by-one path.
    #[test]
    fn a_box_within_the_tolerance_is_unchanged_and_an_unexplained_change_is_not_kept() {
        let tol = 1e-6;
        let wall = cube(100.0, 0.0, 0.0, 5.0);
        let copies = vec![vec![Vec3::new(1.0, 1.0, 1.0)]];
        let round = cube(0.0, 0.0, 0.0, 2.0);
        let nudged = cube(100.0 + 0.5e-6, 0.0, 0.0, 5.0);
        assert!(blends_kept_apart(&[wall], &[nudged, round], &copies, tol));
        let moved = cube(100.1, 0.0, 0.0, 5.0);
        assert!(!blends_kept_apart(&[wall], &[moved, round], &copies, tol));
    }

    /// No face changed (nothing to judge) is kept; a change with no copies is not.
    #[test]
    fn nothing_changed_is_kept() {
        let wall = cube(0.0, 0.0, 0.0, 5.0);
        assert!(blends_kept_apart(&[wall], &[wall], &[], 1e-6));
        assert!(!blends_kept_apart(&[], &[wall], &[], 1e-6));
    }
}
