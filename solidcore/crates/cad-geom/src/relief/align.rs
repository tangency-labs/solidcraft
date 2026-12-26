//! Edges turned to follow the relief. The face's triangles were made for the flat face, so their
//! sides cross the image's walls at whatever angle they happen to lie: a wall comes out as a saw
//! of creases. Each pair of the face's triangles takes the diagonal (of the two in their
//! quadrilateral) along which they meet at the flatter angle, which turns sides to run along the
//! walls rather than across them; the triangles stay as many, and the mesh as closed.

use std::collections::{HashMap, HashSet};

use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// The most passes over the face's sides: each pass turns a side at most once per triangle.
const PASSES: usize = 12;

/// A turn must flatten the pair by at least this much (cosine of the angle between normals).
const GAIN: f64 = 1e-6;

/// Turns sides between triangles that `on` takes (by their place in `triangles`) whose pair meets
/// flatter across the other diagonal at the moved points `to`, keeping every triangle facing as it
/// did at the points before the move, `from`, and after it. A pair none of whose points moved is
/// left as it is, and so is one across a side that other triangles are on too. Stops between passes once `stop` says
/// so. Returns how many sides were turned.
pub fn align_edges(
    from: &[Vec3],
    to: &[Vec3],
    triangles: &mut [[u32; 3]],
    on: impl Fn(usize) -> bool,
    stop: impl Fn() -> bool,
) -> usize {
    let on_face = &on;
    let mut sides: HashMap<(u32, u32), usize> = HashMap::with_capacity(triangles.len() * 3);
    // The sides more than two triangles are on: no turn makes one of them (it would need the new
    // side to be there already) or takes one away.
    let mut crowded: HashSet<(u32, u32)> = HashSet::new();
    for (i, t) in triangles.iter().enumerate() {
        for (a, b, _) in super::turns(*t) {
            if sides.insert((a, b), i).is_some() {
                crowded.extend([(a, b), (b, a)]);
            }
        }
    }
    let at = |ps: &[Vec3], i: u32| ps.get(i as usize).copied();
    let normal = |ps: &[Vec3], a: u32, b: u32, c: u32| -> Option<Vec3> {
        let (a, b, c) = (at(ps, a)?, at(ps, b)?, at(ps, c)?);
        Some((b - a).cross(c - a))
    };
    let mut turned = 0;
    for _ in 0..PASSES {
        if stop() {
            break;
        }
        let mut touched = vec![false; triangles.len()];
        let mut this_pass = 0;
        for i in 0..triangles.len() {
            let Some(&t1) = triangles.get(i) else { break };
            if touched.get(i).copied().unwrap_or(true) || !on_face(i) {
                continue;
            }
            for (a, b, c) in super::turns(t1) {
                let Some(&j) = sides.get(&(b, a)) else {
                    continue;
                };
                if j == i
                    || crowded.contains(&(a, b))
                    || touched.get(j).copied().unwrap_or(true)
                    || !on_face(j)
                {
                    continue;
                }
                let Some(&t2) = triangles.get(j) else {
                    continue;
                };
                let Some(d) = t2.iter().copied().find(|&v| v != a && v != b) else {
                    continue;
                };
                if d == c || sides.contains_key(&(c, d)) || sides.contains_key(&(d, c)) {
                    continue;
                }
                // A pair the relief left where it was stays as it is: on a mesh body it is
                // the body's own shape (an earlier relief's wall), which a turn would change.
                let still = |v: u32| at(from, v).is_some_and(|p| at(to, v) == Some(p));
                if [a, b, c, d].into_iter().all(still) {
                    continue;
                }
                let flip = (|| -> Option<bool> {
                    // Before the move: both new triangles face as the pair did, and have area.
                    let (o1, o2) = (normal(from, a, b, c)?, normal(from, b, a, d)?);
                    let (p1, p2) = (normal(from, a, d, c)?, normal(from, d, b, c)?);
                    let o = o1 + o2;
                    let tiny = 1e-9 * o.dot(o);
                    if !(p1.dot(o) > tiny && p2.dot(o) > tiny) {
                        return Some(false);
                    }
                    // After it: the same, and the pair flatter across the new diagonal.
                    let (n1, n2) = (normal(to, a, b, c)?, normal(to, b, a, d)?);
                    let (m1, m2) = (normal(to, a, d, c)?, normal(to, d, b, c)?);
                    let n = n1 + n2;
                    let tiny = 1e-9 * n.dot(n);
                    if !(m1.dot(o) > tiny
                        && m2.dot(o) > tiny
                        && m1.dot(n) > tiny
                        && m2.dot(n) > tiny)
                    {
                        return Some(false);
                    }
                    let before = (n1.normalized()?).dot(n2.normalized()?);
                    let after = (m1.normalized()?).dot(m2.normalized()?);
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
                for (side, t) in [
                    ((a, d), i),
                    ((d, c), i),
                    ((c, a), i),
                    ((d, b), j),
                    ((b, c), j),
                    ((c, d), j),
                ] {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit square folded up along its diagonal a–c (c 1 mm up), as an earlier relief left it:
    /// its pair meets at 60° there and at about 55° across b–d. Unmoved, it is the body's own shape
    /// and stays; raised from flat by the relief, it is turned to the flatter diagonal.
    #[test]
    fn a_pair_turns_only_where_the_relief_moved_it() {
        let flat = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let mut folded = flat;
        folded[2] = Vec3::new(1.0, 1.0, 1.0);
        let pair = [[0, 1, 2], [0, 2, 3]];

        let mut left = pair;
        assert_eq!(
            align_edges(&folded, &folded, &mut left, |_| true, || false),
            0
        );
        assert_eq!(left, pair);

        let mut raised = pair;
        assert_eq!(
            align_edges(&flat, &folded, &mut raised, |_| true, || false),
            1
        );
        let has = |p: u32, q: u32| raised.iter().all(|t| t.contains(&p) && t.contains(&q));
        assert!(has(1, 3) && !has(0, 2), "{raised:?}");
    }
    /// A side with a third triangle on it, though only two run it opposite ways, is not the pair's
    /// to turn: the third would lose its neighbours.
    #[test]
    fn a_side_three_triangles_are_on_stays() {
        let flat = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.5, 0.5, -1.0),
        ];
        let mut raised = flat;
        raised[2] = Vec3::new(1.0, 1.0, 1.0);
        let fin = [[0, 2, 4], [0, 1, 2], [0, 2, 3]];
        let mut left = fin;
        assert_eq!(
            align_edges(&flat, &raised, &mut left, |_| true, || false),
            0
        );
        assert_eq!(left, fin);
    }
}
