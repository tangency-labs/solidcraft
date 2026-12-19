//! The shading a mesh body brings along (a normal at each corner of its triangles, from the file it
//! came from), carried over to the mesh a relief makes of it: kept wherever the relief moves
//! nothing, also where it cut the body's triangles into smaller ones.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::HashMap;

use crate::simplify::nearest::{Aabb3, Bvh, closest_on_triangle};
use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// How far from a corner toward the middle of its triangle the shading there is looked up: far
/// enough to tell the triangles that meet at the corner apart.
const INWARD: f64 = 1e-3;

/// A mesh's own triangles and the normals at their corners.
#[derive(Clone, Copy, Debug)]
pub struct Shaded<'a> {
    /// Its triangles, as places in its points.
    pub triangles: &'a [[u32; 3]],
    /// One for each of `triangles`.
    pub normals: &'a [[Vec3; 3]],
}

/// One of a mesh's own triangles: its place, its corners and its normal (of any length).
type Found = (usize, [Vec3; 3], Vec3);

/// The normals at the corners of `triangles`, a mesh cut from the mesh `own` and then moved from
/// the points `from` to `to`; `own`'s points are the first of `from`. A triangle with a corner that
/// moved faces as it lies. One of `own`'s that did not move keeps its normals as they are, and one
/// cut from them takes what they had there, between their corners.
#[must_use]
pub fn carried(
    own: Shaded<'_>,
    from: &[Vec3],
    to: &[Vec3],
    triangles: &[[u32; 3]],
) -> Vec<[Vec3; 3]> {
    let corners = |points: &[Vec3], t: [u32; 3]| -> Option<[Vec3; 3]> {
        let at = |i: u32| points.get(i as usize).copied();
        Some([at(t[0])?, at(t[1])?, at(t[2])?])
    };
    let kept: HashMap<[u32; 3], &[Vec3; 3]> =
        own.triangles.iter().copied().zip(own.normals).collect();
    let boxes: Vec<Aabb3> = (own.triangles.iter())
        .map(|t| {
            let mut b = Aabb3::EMPTY;
            corners(from, *t)
                .into_iter()
                .flatten()
                .for_each(|p| b.add(p));
            b
        })
        .collect();
    let tree = Bvh::new(&boxes);
    // What `own` has at the corner `p` of a triangle facing `facing` with its middle at `middle`.
    let at = |p: Vec3, middle: Vec3, facing: Vec3| -> Option<Vec3> {
        let near = p + (middle - p) * INWARD;
        let best: Cell<(f64, Option<Found>)> = Cell::new((f64::INFINITY, None));
        let reach = |b: &Aabb3| {
            let off = (b.min - near).max(near - b.max).max(Vec3::ZERO);
            off.len2() <= best.get().0
        };
        tree.visit(reach, |i| {
            let i = i as usize;
            let Some(t) = own.triangles.get(i).and_then(|t| corners(from, *t)) else {
                return;
            };
            let [a, b, c] = t;
            let n = (b - a).cross(c - a);
            // The other side of a thin wall is as near where the two touch.
            if n.dot(facing).partial_cmp(&0.0) != Some(Ordering::Greater) {
                return;
            }
            let off = (closest_on_triangle(near, a, b, c) - near).len2();
            let (least, found) = best.get();
            if off < least || (off == least && found.is_some_and(|(f, ..)| i < f)) {
                best.set((off, Some((i, t, n))));
            }
        });
        let (i, [a, b, c], n) = best.get().1?;
        // How much of each corner's normal there is at `p`: the share of the triangle across it.
        let p = closest_on_triangle(p, a, b, c);
        let share = |q: Vec3, r: Vec3| (q - p).cross(r - p).dot(n).max(0.0);
        let normals = own.normals.get(i)?;
        let mixed = [share(b, c), share(c, a), share(a, b)]
            .into_iter()
            .zip(normals)
            // A normal on the far side of its triangle is shown turned round.
            .fold(Vec3::ZERO, |sum, (w, m)| {
                let m = m.normalized().unwrap_or(Vec3::ZERO);
                sum + m * if m.dot(n) < 0.0 { -w } else { w }
            });
        mixed.normalized()
    };
    triangles
        .iter()
        .map(|t| {
            let Some(after) = corners(to, *t) else {
                return [Vec3::Z; 3];
            };
            let [a, b, c] = after;
            let flat = (b - a).cross(c - a).normalized().unwrap_or(Vec3::Z);
            if corners(from, *t) != Some(after) {
                return [flat; 3];
            }
            if let Some(normals) = kept.get(t) {
                return **normals;
            }
            let middle = (a + b + c) * (1.0 / 3.0);
            after.map(|p| at(p, middle, flat).unwrap_or(flat))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// A 2 × 2 square of two triangles whose normals lean out from its middle, (x - 1, y - 1, 4):
    /// the same at a place whichever triangle it is on, as it changes evenly. Cut at the middles of
    /// its sides and its own middle, and one of the points raised: the triangles there are flat as
    /// they lie, and every other has the normal of its place. The triangle left whole keeps its own,
    /// to their length.
    #[test]
    fn shading_is_kept_where_nothing_moves() {
        let own_points = [
            v(0.0, 0.0, 0.0),
            v(2.0, 0.0, 0.0),
            v(2.0, 2.0, 0.0),
            v(0.0, 2.0, 0.0),
        ];
        let lean = |p: Vec3| v(p.x - 1.0, p.y - 1.0, 4.0);
        let unit = |p: Vec3| lean(p).normalized().unwrap();
        let own = [[0, 1, 2], [0, 2, 3]];
        let normals = own.map(|t: [u32; 3]| t.map(|i| lean(own_points[i as usize])));
        let shaded = Shaded {
            triangles: &own,
            normals: &normals,
        };
        // The first triangle cut: 4 between 0 and 1, 5 between 1 and 2, 6 between 0 and 2.
        let mut from = own_points.to_vec();
        from.extend([v(1.0, 0.0, 0.0), v(2.0, 1.0, 0.0), v(1.0, 1.0, 0.0)]);
        let mut to = from.clone();
        to[5].z = 1.0;
        let cut = [[0, 4, 6], [4, 1, 5], [4, 5, 6], [6, 5, 2], [0, 2, 3]];
        let got = carried(shaded, &from, &to, &cut);
        assert_eq!(got[4], normals[1]);
        // Between corners the normals are mixed at unit length: exact halfway, where the two mixed
        // are as long, and at the corners.
        for (n, i) in got[0].iter().zip(cut[0]) {
            let want = match i {
                4 => (unit(from[0]) + unit(from[1])).normalized().unwrap(),
                6 => (unit(from[0]) + unit(from[2])).normalized().unwrap(),
                i => unit(from[i as usize]),
            };
            assert!(n.dist(want) < 1e-12, "{n:?}, not {want:?} at {i}");
        }
        for k in 1..4 {
            let [a, b, c] = cut[k].map(|i| to[i as usize]);
            let flat = (b - a).cross(c - a).normalized().unwrap();
            assert_eq!(got[k], [flat; 3]);
        }
    }

    /// A ridge where two triangles meet with normals of their own: a triangle cut beside it takes
    /// its side's, not the other's, at the corners on the ridge as well.
    #[test]
    fn shading_on_a_ridge_is_its_own_sides() {
        let points = [
            v(0.0, 0.0, 0.0),
            v(2.0, 0.0, 0.0),
            v(1.0, 2.0, 0.0),
            v(1.0, -2.0, 0.0),
            v(1.0, 0.0, 0.0),
        ];
        let own = [[0, 1, 2], [1, 0, 3]];
        let (up, down) = (v(0.0, 0.6, 0.8), v(0.0, -0.6, 0.8));
        let shaded = Shaded {
            triangles: &own,
            normals: &[[up; 3], [down; 3]],
        };
        let cut = [[0, 4, 2], [4, 1, 2], [1, 4, 3], [4, 0, 3]];
        let got = carried(shaded, &points, &points, &cut);
        for (n, want) in got.iter().zip([up, up, down, down]) {
            assert!(
                n.iter().all(|n| n.dist(want) < 1e-12),
                "{n:?}, not {want:?}"
            );
        }
    }
}
