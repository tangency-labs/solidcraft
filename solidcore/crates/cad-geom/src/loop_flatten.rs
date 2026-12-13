//! Snapping nearly planar closed loops onto their planes, for measured outlines.
//!
//! Scanner and survey corners are measured, never exactly coplanar, and a loop is only a planar
//! profile when its points lie on one plane to a tight tolerance. [`flatten_closed_loops`] moves
//! the corners of each loop that is flat within a tolerance onto the loop's best-fit plane and
//! leaves every other loop as measured.

use std::collections::HashMap;

use cad_values::Vec3;

/// Two points no further apart than `tol`.
#[must_use]
pub fn within(a: Vec3, b: Vec3, tol: f64) -> bool {
    let (dx, dy, dz) = (a.x - b.x, a.y - b.y, a.z - b.z);
    (dx * dx + dy * dy + dz * dz).sqrt() <= tol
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
    let sum = ring
        .iter()
        .fold([0.0; 3], |a, p| [a[0] + p.x, a[1] + p.y, a[2] + p.z]);
    let c = Vec3::new(sum[0] / n, sum[1] / n, sum[2] / n);
    let mut nrm = [0.0f64; 3];
    for i in 0..ring.len() {
        let (a, b) = (ring[i], ring[(i + 1) % ring.len()]);
        let (a, b) = (
            [a.x - c.x, a.y - c.y, a.z - c.z],
            [b.x - c.x, b.y - c.y, b.z - c.z],
        );
        nrm[0] += a[1] * b[2] - a[2] * b[1];
        nrm[1] += a[2] * b[0] - a[0] * b[2];
        nrm[2] += a[0] * b[1] - a[1] * b[0];
    }
    let len = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
    if !(len > 1e-9) {
        return None;
    }
    Some((c, Vec3::new(nrm[0] / len, nrm[1] / len, nrm[2] / len)))
}

fn signed_distance(p: [f64; 3], c: Vec3, n: Vec3) -> f64 {
    (p[0] - c.x) * n.x + (p[1] - c.y) * n.y + (p[2] - c.z) * n.z
}

fn bits(p: Vec3) -> [u64; 3] {
    [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]
}

/// Snap each closed polyline (first point equals last, at least four points) that is flat within
/// `tol` onto its best-fit plane, and return how many were flattened and how many were left as
/// measured (deviating more than `tol`, or without area). `tol <= 0` changes nothing.
///
/// The loops are flattened together: a corner that two loops share (identical coordinates) stays
/// one point and settles where its loops' planes meet, by repeatedly projecting every corner onto
/// each of its loops' planes and averaging. The settled corner is written to every polyline that
/// has it, flattened or not, so shared corners stay joined.
pub fn flatten_closed_loops(polys: &mut [&mut Vec<Vec3>], tol: f64) -> (usize, usize) {
    if !(tol > 0.0) {
        return (0, 0);
    }
    struct Flat {
        ring: Vec<usize>,
        c: Vec3,
        n: Vec3,
    }
    let mut index: HashMap<[u64; 3], usize> = HashMap::new();
    let mut pos: Vec<[f64; 3]> = Vec::new();
    let mut loops: Vec<Flat> = Vec::new();
    let mut left = 0usize;
    for v in polys.iter() {
        if v.len() < 4 || v.first() != v.last() {
            continue;
        }
        let ring = &v[..v.len() - 1];
        let Some((c, n)) = newell_plane(ring) else {
            left += 1;
            continue;
        };
        if ring
            .iter()
            .any(|p| signed_distance([p.x, p.y, p.z], c, n).abs() > tol)
        {
            left += 1;
            continue;
        }
        let ids = ring
            .iter()
            .map(|p| {
                *index.entry(bits(*p)).or_insert_with(|| {
                    pos.push([p.x, p.y, p.z]);
                    pos.len() - 1
                })
            })
            .collect();
        loops.push(Flat { ring: ids, c, n });
    }
    // Project every corner onto each plane it lies on and average, until nothing moves.
    for _ in 0..500 {
        let mut acc = vec![[0.0f64; 3]; pos.len()];
        let mut count = vec![0u32; pos.len()];
        for l in &loops {
            let n = [l.n.x, l.n.y, l.n.z];
            for &i in &l.ring {
                let p = pos[i];
                let d = signed_distance(p, l.c, l.n);
                for k in 0..3 {
                    acc[i][k] += p[k] - d * n[k];
                }
                count[i] += 1;
            }
        }
        let mut moved = 0.0f64;
        for i in 0..pos.len() {
            if count[i] == 0 {
                continue;
            }
            let c = f64::from(count[i]);
            let new = [acc[i][0] / c, acc[i][1] / c, acc[i][2] / c];
            for k in 0..3 {
                moved = moved.max((new[k] - pos[i][k]).abs());
            }
            pos[i] = new;
        }
        if moved < 1e-12 {
            break;
        }
    }
    // Write the corners back into every polyline that has them, shared ones to the same place.
    for v in polys.iter_mut() {
        for p in v.iter_mut() {
            if let Some(&i) = index.get(&bits(*p)) {
                *p = Vec3::new(pos[i][0], pos[i][1], pos[i][2]);
            }
        }
    }
    (loops.len(), left)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(z: f64) -> Vec<Vec3> {
        let c = [
            (0.0, 0.0, 0.0),
            (10.0, 0.0, 0.0),
            (10.0, 5.0, z),
            (0.0, 5.0, 0.0),
        ];
        let mut v: Vec<Vec3> = c.iter().map(|&(x, y, z)| Vec3::new(x, y, z)).collect();
        v.push(v[0]);
        v
    }

    #[test]
    fn a_loop_flat_within_the_tolerance_is_snapped_and_a_worse_one_is_left() {
        let (mut near, mut far) = (rect(0.4), rect(3.0));
        let r = flatten_closed_loops(&mut [&mut near], 0.5);
        assert_eq!(r, (1, 0));
        let (c, n) = newell_plane(&near[..4]).unwrap();
        assert!(
            near.iter()
                .all(|p| signed_distance([p.x, p.y, p.z], c, n).abs() < 1e-9)
        );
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
}
