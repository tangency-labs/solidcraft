//! Edges turned to follow the relief. The face's triangles were made for the flat face, so their
//! sides cross the image's walls at whatever angle they happen to lie: a wall comes out as a saw
//! of creases. Each pair of the face's triangles takes the diagonal (of the two in their
//! quadrilateral) along which they meet at the flatter angle, which turns sides to run along the
//! walls rather than across them; the triangles stay as many, and the mesh as closed.

use std::collections::HashMap;

use cad_values::Vec3;

use crate::{map_cross, map_dot};

/// The most passes over the face's sides: each pass turns a side at most once per triangle.
const PASSES: usize = 12;

/// A turn must flatten the pair by at least this much (cosine of the angle between normals).
const GAIN: f64 = 1e-6;

fn unit(v: Vec3) -> Option<Vec3> {
    let l = map_dot(v, v).sqrt();
    (l > 0.0 && l.is_finite()).then(|| v * (1.0 / l))
}

/// Turns sides of `face`'s triangles (as in [`fold_limit`](crate)) whose pair meets flatter
/// across the other diagonal at the moved points `to`, keeping every triangle facing as it did
/// at the points before the move, `from`, and after it. Returns how many sides were turned.
pub(crate) fn align_edges(from: &[Vec3], to: &[Vec3], triangles: &mut [[u32; 3]], tri_face: &[u32], face: usize) -> usize {
    let on_face = |t: usize| tri_face.get(t).is_some_and(|&f| f as usize == face);
    let mut sides: HashMap<(u32, u32), usize> = HashMap::with_capacity(triangles.len() * 3);
    for (i, t) in triangles.iter().enumerate() {
        for k in 0..3 {
            sides.insert((t[k], t[(k + 1) % 3]), i);
        }
    }
    let at = |ps: &[Vec3], i: u32| ps.get(i as usize).copied();
    let normal = |ps: &[Vec3], a: u32, b: u32, c: u32| -> Option<Vec3> {
        let (a, b, c) = (at(ps, a)?, at(ps, b)?, at(ps, c)?);
        Some(map_cross(b - a, c - a))
    };
    let mut turned = 0;
    for _ in 0..PASSES {
        if solidcraft_kernel::watch::cancelled() {
            break;
        }
        let mut touched = vec![false; triangles.len()];
        let mut this_pass = 0;
        for i in 0..triangles.len() {
            for k in 0..3 {
                let Some(&t1) = triangles.get(i) else { break };
                if touched.get(i).copied().unwrap_or(true) || !on_face(i) {
                    break;
                }
                let (a, b, c) = (t1[k], t1[(k + 1) % 3], t1[(k + 2) % 3]);
                let Some(&j) = sides.get(&(b, a)) else { continue };
                if j == i || touched.get(j).copied().unwrap_or(true) || !on_face(j) {
                    continue;
                }
                let Some(&t2) = triangles.get(j) else { continue };
                let Some(d) = t2.iter().copied().find(|&v| v != a && v != b) else { continue };
                if d == c || sides.contains_key(&(c, d)) || sides.contains_key(&(d, c)) {
                    continue;
                }
                let flip = (|| -> Option<bool> {
                    // Before the move: both new triangles face as the pair did, and have area.
                    let (o1, o2) = (normal(from, a, b, c)?, normal(from, b, a, d)?);
                    let (p1, p2) = (normal(from, a, d, c)?, normal(from, d, b, c)?);
                    let o = o1 + o2;
                    let tiny = 1e-9 * map_dot(o, o);
                    if !(map_dot(p1, o) > tiny && map_dot(p2, o) > tiny) {
                        return Some(false);
                    }
                    // After it: the same, and the pair flatter across the new diagonal.
                    let (n1, n2) = (normal(to, a, b, c)?, normal(to, b, a, d)?);
                    let (m1, m2) = (normal(to, a, d, c)?, normal(to, d, b, c)?);
                    let n = n1 + n2;
                    let tiny = 1e-9 * map_dot(n, n);
                    if !(map_dot(m1, o) > tiny && map_dot(m2, o) > tiny && map_dot(m1, n) > tiny && map_dot(m2, n) > tiny) {
                        return Some(false);
                    }
                    let before = map_dot(unit(n1)?, unit(n2)?);
                    let after = map_dot(unit(m1)?, unit(m2)?);
                    Some(after > before + GAIN)
                })()
                .unwrap_or(false);
                if !flip {
                    continue;
                }
                if let Some(x) = triangles.get_mut(i) {
                    *x = [a, d, c];
                }
                if let Some(y) = triangles.get_mut(j) {
                    *y = [d, b, c];
                }
                sides.remove(&(a, b));
                sides.remove(&(b, a));
                for (side, t) in [((a, d), i), ((d, c), i), ((c, a), i), ((d, b), j), ((b, c), j), ((c, d), j)] {
                    sides.insert(side, t);
                }
                for t in [i, j] {
                    if let Some(x) = touched.get_mut(t) {
                        *x = true;
                    }
                }
                this_pass += 1;
                break;
            }
        }
        turned += this_pass;
        if this_pass == 0 {
            break;
        }
    }
    turned
}
