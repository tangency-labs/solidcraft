//! The connected parts of a set of triangles, told by the corners they share. A mesh read from a
//! file may hold several shells that have nothing to do with each other, so what is true of one of
//! its triangles (that it lies inside another body, say) is not true of all of them.

use std::collections::hash_map::Entry;

use cad_values::Vec3;

use crate::blend_groups::root;
use crate::hash::BitsMap;
use crate::values::Aabb3;

/// One connected part of a set of triangles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrianglePart {
    /// The box of its triangles.
    pub bounds: Aabb3,
    /// Corners of it: one of its first triangle, then the least and the greatest in x, in y and in
    /// z, the first met of equal ones. They lie as far apart as the part reaches, so of a part that
    /// comes near a surface with one of them another is clear of it.
    pub corners: [Vec3; 7],
}

impl TrianglePart {
    /// Whether its box lies in `b`, on its sides too.
    #[must_use]
    pub fn within(&self, b: &Aabb3) -> bool {
        b.union(&self.bounds) == *b
    }
}

/// The connected parts of `triangles`, in the order of their first triangles.
///
/// Triangles are connected through corners at exactly the same place, whichever they share: one,
/// or an edge. Corners that are apart by rounding only are not joined, so a part may be given in
/// several pieces, but no piece holds triangles that do not hang together. A closed surface clear
/// of the triangles therefore has the whole of a part on one side.
#[must_use]
pub fn triangle_parts(triangles: impl IntoIterator<Item = [Vec3; 3]>) -> Vec<TrianglePart> {
    let triangles: Vec<[Vec3; 3]> = triangles.into_iter().collect();
    let mut parent: Vec<usize> = (0..triangles.len()).collect();
    // The first triangle met with a corner there.
    let mut first_at: BitsMap<[u64; 3], usize> = BitsMap::default();
    for (t, corners) in triangles.iter().enumerate() {
        for p in corners {
            // Adding 0 makes -0 the 0 it equals.
            match first_at.entry([p.x, p.y, p.z].map(|c| (c + 0.0).to_bits())) {
                Entry::Vacant(free) => {
                    free.insert(t);
                }
                Entry::Occupied(taken) => {
                    let (a, b) = (root(&mut parent, t), root(&mut parent, *taken.get()));
                    // The root of a part stays its first triangle.
                    if let Some(up) = parent.get_mut(a.max(b)) {
                        *up = a.min(b);
                    }
                }
            }
        }
    }
    let mut parts: Vec<TrianglePart> = Vec::new();
    let mut part_of: Vec<usize> = Vec::with_capacity(triangles.len());
    for (t, corners) in triangles.iter().enumerate() {
        // The first triangle of a part has no entry yet: a new part.
        let first = root(&mut parent, t);
        let k = part_of.get(first).copied().unwrap_or(parts.len());
        part_of.push(k);
        if k == parts.len() {
            let [corner, ..] = *corners;
            parts.push(TrianglePart {
                bounds: Aabb3::EMPTY,
                corners: [corner; 7],
            });
        }
        if let Some(part) = parts.get_mut(k) {
            let [_, x0, x1, y0, y1, z0, z1] = &mut part.corners;
            for p in corners {
                part.bounds.add(*p);
                for (farther, end) in [
                    (p.x < x0.x, &mut *x0),
                    (p.x > x1.x, &mut *x1),
                    (p.y < y0.y, &mut *y0),
                    (p.y > y1.y, &mut *y1),
                    (p.z < z0.z, &mut *z0),
                    (p.z > z1.z, &mut *z1),
                ] {
                    if farther {
                        *end = *p;
                    }
                }
            }
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The twelve triangles of the cube of edge `size` with its least corner at `lo`.
    fn cube(lo: [f64; 3], size: f64) -> Vec<[Vec3; 3]> {
        let corner = |i: u32| {
            let side = |bit: u32| if i & bit == 0 { 0.0 } else { size };
            Vec3::new(lo[0] + side(1), lo[1] + side(2), lo[2] + side(4))
        };
        [
            [0, 2, 3],
            [0, 3, 1],
            [4, 5, 7],
            [4, 7, 6],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
        ]
        .map(|t| t.map(corner))
        .to_vec()
    }

    /// The corners of `cube` in the order of its triangles: (0, 0, 0), (0, 1, 0), (1, 1, 0) in the
    /// first one, (1, 0, 0) in the second and (0, 0, 1) in the third. So the first with the
    /// greatest x is (1, 1, 0), with the greatest y (0, 1, 0) and with the greatest z (0, 0, 1).
    fn part(lo: [f64; 3], size: f64) -> TrianglePart {
        let min = Vec3::new(lo[0], lo[1], lo[2]);
        let at = |x: f64, y: f64, z: f64| min + Vec3::new(x * size, y * size, z * size);
        TrianglePart {
            bounds: Aabb3 {
                min,
                max: min + Vec3::new(size, size, size),
            },
            corners: [
                min,
                min,
                at(1.0, 1.0, 0.0),
                min,
                at(0.0, 1.0, 0.0),
                min,
                at(0.0, 0.0, 1.0),
            ],
        }
    }

    /// Two cubes with a gap between them are two parts, whatever the order of their triangles.
    #[test]
    fn cubes_apart_are_two_parts() {
        let (far, near) = (cube([30.0, 0.0, 0.0], 2.0), cube([1.0, 2.0, 3.0], 4.0));
        let both = [part([30.0, 0.0, 0.0], 2.0), part([1.0, 2.0, 3.0], 4.0)];
        assert_eq!(triangle_parts(far.iter().chain(&near).copied()), both);
        let mixed = far.iter().zip(&near).flat_map(|(a, b)| [*a, *b]);
        assert_eq!(triangle_parts(mixed), both);
        assert_eq!(triangle_parts(near), both[1..]);
        // The far one reaches from (30, 0, 0) to (32, 2, 2).
        let least = Vec3::new(1.0, 0.0, 0.0);
        let held = |max: Vec3| both.map(|part| part.within(&Aabb3 { min: least, max }));
        assert_eq!(held(Vec3::new(32.0, 6.0, 7.0)), [true, true]);
        assert_eq!(held(Vec3::new(31.9, 6.0, 7.0)), [false, true]);
        assert_eq!(held(Vec3::new(32.0, 5.9, 7.0)), [true, false]);
        assert!(triangle_parts([]).is_empty());
    }

    /// A cube on the corner of another is one part with it, the box being both cubes'. One a hair
    /// away is not.
    #[test]
    fn a_shared_corner_joins_two_cubes() {
        let on = |x: f64| {
            let triangles = cube([-2.0, -2.0, -2.0], 2.0);
            triangle_parts(triangles.into_iter().chain(cube([x, 0.0, 0.0], 5.0)))
        };
        let joined = on(0.0);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].bounds.min, Vec3::new(-2.0, -2.0, -2.0));
        assert_eq!(joined[0].bounds.max, Vec3::new(5.0, 5.0, 5.0));
        assert_eq!(on(1e-9).len(), 2);
    }

    /// Parts that only a later triangle joins are one, named by the first triangle of all. A
    /// corner at -0 is at 0.
    #[test]
    fn a_later_triangle_joins_two_parts() {
        let at = |x: f64| Vec3::new(x, 0.0, 0.0);
        let up = |x: f64| Vec3::new(x, 1.0, 0.0);
        let (a, b) = ([at(0.0), at(1.0), up(0.0)], [at(8.0), at(9.0), up(8.0)]);
        let across = [at(1.0), at(8.0), up(4.0)];
        assert_eq!(triangle_parts([a, b]).len(), 2);
        let parts = triangle_parts([a, b, across]);
        assert_eq!(parts.len(), 1);
        // Along x from 0 to 9, along y first up at 0; nothing is off z = 0.
        let first = at(0.0);
        assert_eq!(
            parts[0].corners,
            [first, first, at(9.0), first, up(0.0), first, first]
        );
        assert_eq!(parts[0].bounds.max, Vec3::new(9.0, 1.0, 0.0));
        let minus = [Vec3::new(-0.0, -0.0, 0.0), at(-1.0), up(-1.0)];
        assert_eq!(triangle_parts([a, minus]).len(), 1);
    }
}
