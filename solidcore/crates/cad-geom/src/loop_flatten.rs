//! Snapping nearly planar closed loops onto their planes, for measured outlines.
//!
//! Scanner and survey corners are measured, never exactly coplanar, and a loop is only a planar
//! profile when its points lie on one plane to a tight tolerance. [`flatten_closed_loops`] moves
//! the corners of each loop that is flat within a tolerance onto the loop's best-fit plane and
//! leaves every other loop as measured.

use std::collections::{HashMap, HashSet};

use cad_values::Vec3;

/// How far, in mm, a flattened loop's corners may lie from its plane after the joint solve. A
/// planar 3D profile needs them within 1e-5, so the solve must reach well inside that.
const PLANAR_RESIDUAL: f64 = 1e-6;

/// Iterations of the joint projection before its residual is checked.
const ITERATIONS: usize = 500;

type Key = [u64; 3];

/// Two points no further apart than `tol`.
#[must_use]
pub fn within(a: Vec3, b: Vec3, tol: f64) -> bool {
    let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
    (dx * dx + dy * dy + dz * dz).sqrt() <= tol
}

/// Whether two stretches, each given by its two ends, end at the same two points within `tol`,
/// whichever way each runs. Two straight ones are then one segment. `false` where a number isn't
/// finite.
#[must_use]
pub fn same_ends([p, q]: [Vec3; 2], [r, s]: [Vec3; 2], tol: f64) -> bool {
    (within(p, r, tol) && within(q, s, tol)) || (within(p, s, tol) && within(q, r, tol))
}

/// A loop's plane: its centroid and the unit normal of Newell's method, taken about the
/// centroid. `ring` has no repeated closing point. `None` when the loop has fewer than three
/// points or no area.
#[must_use]
pub fn newell_plane(ring: &[Vec3]) -> Option<(Vec3, Vec3)> {
    if ring.len() < 3 {
        return None;
    }
    let n = ring.len() as f64;
    let sum = ring.iter().fold(Vec3::new(0.0, 0.0, 0.0), |a, p| {
        Vec3::new(a.x + p.x, a.y + p.y, a.z + p.z)
    });
    let c = Vec3::new(sum.x / n, sum.y / n, sum.z / n);
    let mut nrm = Vec3::new(0.0, 0.0, 0.0);
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let (a, b) = (
            Vec3::new(a.x - c.x, a.y - c.y, a.z - c.z),
            Vec3::new(b.x - c.x, b.y - c.y, b.z - c.z),
        );
        nrm = Vec3::new(
            nrm.x + a.y * b.z - a.z * b.y,
            nrm.y + a.z * b.x - a.x * b.z,
            nrm.z + a.x * b.y - a.y * b.x,
        );
    }
    let len = (nrm.x * nrm.x + nrm.y * nrm.y + nrm.z * nrm.z).sqrt();
    if len.is_nan() || len <= 1e-9 {
        return None;
    }
    Some((c, Vec3::new(nrm.x / len, nrm.y / len, nrm.z / len)))
}

fn signed_distance(p: Vec3, c: Vec3, n: Vec3) -> f64 {
    (p.x - c.x) * n.x + (p.y - c.y) * n.y + (p.z - c.z) * n.z
}

fn key(p: Vec3) -> Key {
    [
        (p.x + 0.0).to_bits(),
        (p.y + 0.0).to_bits(),
        (p.z + 0.0).to_bits(),
    ]
}

/// A loop that is flat within the tolerance: its corners (by the key of their measured place),
/// and its plane.
struct Flat {
    ring: Vec<Key>,
    c: Vec3,
    n: Vec3,
}

/// The farthest any corner of `l` lies from its plane, at the corners' current places.
fn residual(l: &Flat, pos: &HashMap<Key, Vec3>) -> f64 {
    l.ring
        .iter()
        .filter_map(|k| pos.get(k))
        .map(|p| signed_distance(*p, l.c, l.n).abs())
        .fold(0.0, f64::max)
}

/// Project every corner onto each plane it lies on and average, until nothing moves.
fn settle(loops: &[Flat], start: &HashMap<Key, Vec3>) -> HashMap<Key, Vec3> {
    let mut pos = start.clone();
    for _ in 0..ITERATIONS {
        let mut acc: HashMap<Key, (Vec3, u32)> = HashMap::new();
        for l in loops {
            for k in &l.ring {
                let Some(p) = pos.get(k).copied() else {
                    continue;
                };
                let d = signed_distance(p, l.c, l.n);
                let on = Vec3::new(p.x - d * l.n.x, p.y - d * l.n.y, p.z - d * l.n.z);
                let e = acc.entry(*k).or_insert((Vec3::new(0.0, 0.0, 0.0), 0));
                e.0 = Vec3::new(e.0.x + on.x, e.0.y + on.y, e.0.z + on.z);
                e.1 += 1;
            }
        }
        let mut moved = 0.0f64;
        for (k, (sum, count)) in &acc {
            let c = f64::from(*count);
            let new = Vec3::new(sum.x / c, sum.y / c, sum.z / c);
            if let Some(p) = pos.get_mut(k) {
                moved = moved
                    .max((new.x - p.x).abs())
                    .max((new.y - p.y).abs())
                    .max((new.z - p.z).abs());
                *p = new;
            }
        }
        if moved < 1e-12 {
            break;
        }
    }
    pos
}

/// Snap each closed polyline (first point equals last, at least four points) that is flat within
/// `tol` onto its best-fit plane, and return how many were flattened and how many were left as
/// measured (deviating more than `tol`, without area, or not settling onto a plane together with
/// the loops they share corners with). `tol <= 0` changes nothing.
///
/// The loops are flattened together: a corner that two loops share (identical coordinates) stays
/// one point and settles where its loops' planes meet, by repeatedly projecting every corner onto
/// each of its loops' planes and averaging. When the planes cannot all be met, the loop that stays
/// farthest from its plane is left as measured and the rest are solved again, until every loop
/// kept lies on its plane to 1e-6 mm. The settled corner is written to every polyline that has
/// it, flattened or not, so shared corners stay joined.
pub fn flatten_closed_loops(polys: &mut [&mut Vec<Vec3>], tol: f64) -> (usize, usize) {
    if tol.is_nan() || tol <= 0.0 {
        return (0, 0);
    }
    let mut start: HashMap<Key, Vec3> = HashMap::new();
    let mut loops: Vec<Flat> = Vec::new();
    let mut left = 0usize;
    for v in polys.iter() {
        if v.len() < 4 || v.first() != v.last() {
            continue;
        }
        let ring = v.get(..v.len() - 1).unwrap_or_default();
        let Some((c, n)) = newell_plane(ring) else {
            left += 1;
            continue;
        };
        if ring.iter().any(|p| signed_distance(*p, c, n).abs() > tol) {
            left += 1;
            continue;
        }
        let keys = ring
            .iter()
            .map(|p| {
                start.entry(key(*p)).or_insert(*p);
                key(*p)
            })
            .collect();
        loops.push(Flat { ring: keys, c, n });
    }
    let pos = loop {
        let pos = settle(&loops, &start);
        let worst = loops
            .iter()
            .enumerate()
            .map(|(i, l)| (i, residual(l, &pos)))
            .filter(|(_, r)| r.is_nan() || *r > PLANAR_RESIDUAL)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
        let Some(worst) = worst else { break pos };
        let mut i = 0;
        loops.retain(|_| {
            i += 1;
            i - 1 != worst
        });
        left += 1;
    };
    // Write the settled corners back into every polyline that has them, shared ones to the same
    // place. Corners of loops that were left stay as measured unless a kept loop shares them.
    let kept: HashSet<Key> = loops.iter().flat_map(|l| l.ring.iter().copied()).collect();
    for v in polys.iter_mut() {
        for p in v.iter_mut() {
            let k = key(*p);
            if kept.contains(&k)
                && let Some(new) = pos.get(&k)
            {
                *p = *new;
            }
        }
    }
    (loops.len(), left)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(points: &[(f64, f64, f64)]) -> Vec<Vec3> {
        let mut v: Vec<Vec3> = points.iter().map(|&(x, y, z)| Vec3::new(x, y, z)).collect();
        if let Some(first) = v.first().copied() {
            v.push(first);
        }
        v
    }

    fn rect(z: f64) -> Vec<Vec3> {
        closed(&[
            (0.0, 0.0, 0.0),
            (10.0, 0.0, 0.0),
            (10.0, 5.0, z),
            (0.0, 5.0, 0.0),
        ])
    }

    fn deviation(ring: &[Vec3]) -> f64 {
        let (c, n) = newell_plane(ring).unwrap();
        ring.iter()
            .map(|p| signed_distance(*p, c, n).abs())
            .fold(0.0, f64::max)
    }

    /// Either way round, and only where both ends meet: one end 2e-6 off is past 1e-6.
    #[test]
    fn two_stretches_have_the_same_ends_whichever_way_they_run() {
        let v = Vec3::new;
        let (a, b) = (v(0.0, 0.0, 0.0), v(3.0, 4.0, 0.0));
        assert!(same_ends([a, b], [a, b], 0.0) && same_ends([a, b], [b, a], 0.0));
        assert!(same_ends([a, b], [v(3.0, 4.0, 5e-7), a], 1e-6));
        assert!(!same_ends([a, b], [a, v(3.0, 4.0, 2e-6)], 1e-6));
        // Both ends at one of the other's isn't the same stretch, nor is a point that isn't finite.
        assert!(!same_ends([a, b], [a, a], 1e-6) && !same_ends([a, a], [a, b], 1e-6));
        assert!(!same_ends([a, b], [a, v(f64::NAN, 4.0, 0.0)], 1e-6));
    }

    #[test]
    fn a_loop_flat_within_the_tolerance_is_snapped_and_a_worse_one_is_left() {
        let (mut near, mut far) = (rect(0.4), rect(3.0));
        let r = flatten_closed_loops(&mut [&mut near], 0.5);
        assert_eq!(r, (1, 0));
        assert!(deviation(&near[..4]) < 1e-9);
        let before = far.clone();
        assert_eq!(flatten_closed_loops(&mut [&mut far], 0.5), (0, 1));
        assert_eq!(far, before);
        assert_eq!(flatten_closed_loops(&mut [&mut rect(0.4)], 0.0), (0, 0));
    }

    #[test]
    fn within_is_a_euclidean_distance() {
        assert!(within(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.0, 4.0, 0.0),
            5.0
        ));
        assert!(!within(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(3.0, 4.0, 0.0),
            4.9
        ));
    }

    /// Two loops that share an edge and each bend the same way cannot both be met by the joint
    /// projection: whatever is reported as flattened must lie on its plane, and the rest is left.
    #[test]
    fn loops_that_cannot_be_flattened_together_are_not_reported_as_flat() {
        let mut a = closed(&[
            (0.0, 0.0, 0.0),
            (10.0, 0.0, 0.0),
            (10.0, 10.0, 0.0),
            (0.0, 10.0, 0.4),
        ]);
        let mut b = closed(&[
            (10.0, 0.0, 0.0),
            (20.0, 0.0, 0.4),
            (20.0, 10.0, 0.0),
            (10.0, 10.0, 0.0),
        ]);
        let (flat, left) = flatten_closed_loops(&mut [&mut a, &mut b], 0.5);
        assert_eq!(flat + left, 2, "every loop is either flattened or left");
        let flattened = [&a, &b]
            .iter()
            .filter(|r| deviation(&r[..4]) < 1e-5)
            .count();
        assert!(
            flattened >= flat,
            "each loop reported flat lies on its plane: {flat} reported, {flattened} flat"
        );
    }

    #[test]
    fn loops_that_share_a_corner_stay_joined() {
        let mut a = closed(&[
            (0.0, 0.0, 0.0),
            (10.0, 0.0, 0.0),
            (10.0, 10.0, 0.0),
            (0.0, 10.0, 0.1),
        ]);
        let mut b = closed(&[
            (10.0, 0.0, 0.0),
            (10.0, 10.0, 0.0),
            (10.0, 10.0, 5.0),
            (10.0, 0.0, 5.0),
        ]);
        assert_eq!(flatten_closed_loops(&mut [&mut a, &mut b], 0.5), (2, 0));
        assert!(deviation(&a[..4]) < 1e-6 && deviation(&b[..4]) < 1e-6);
        assert_eq!(a.get(1), b.first(), "the shared corner is one point");
    }

    #[test]
    fn shared_and_closing_corners_with_negative_zero_stay_joined() {
        let mut a = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 10.0, 0.0),
            Vec3::new(0.0, 10.0, 0.1),
            // Closing point differs only in signed zero.
            Vec3::new(-0.0, -0.0, -0.0),
        ];
        let mut b = closed(&[
            // Shared corners differ only in signed zero.
            (10.0, -0.0, -0.0),
            (10.0, 10.0, -0.0),
            (10.0, 10.0, 5.0),
            (10.0, -0.0, 5.0),
        ]);
        assert_eq!(flatten_closed_loops(&mut [&mut a, &mut b], 0.5), (2, 0));
        assert_eq!(a.first(), a.last(), "flattened loop must remain closed");
        assert_eq!(
            a.get(1),
            b.first(),
            "shared corner with -0.0 must stay joined"
        );
    }
}
