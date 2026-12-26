//! The connected parts of a set of triangles, told by the corners they share. A mesh read from a
//! file may hold several shells that have nothing to do with each other, so what is true of one of
//! its triangles (that it lies inside another body, say) is not true of all of them.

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

/// The connected parts of `triangles`, in the order of their first triangles, worked out in `room`
/// bytes: `None` where the parts and what it takes to find them come to more at any time, or to
/// more than there is.
///
/// Triangles are connected through corners at exactly the same place, whichever they share: one,
/// or an edge. Corners that are apart by rounding only are not joined, so a part may be given in
/// several pieces, but no piece holds triangles that do not hang together. A closed surface clear
/// of the triangles therefore has the whole of a part on one side.
#[must_use]
pub fn triangle_parts<T>(triangles: T, room: usize) -> Option<Vec<TrianglePart>>
where
    T: IntoIterator<Item = [Vec3; 3]>,
    T::IntoIter: Clone,
{
    let triangles = triangles.into_iter();
    let count = triangles.clone().count();
    let room = room.checked_sub(bytes_of::<usize>(count))?;
    let mut parent: Vec<usize> = Vec::new();
    parent.try_reserve_exact(count).ok()?;
    parent.extend(0..count);
    // The first triangle met with a corner there.
    let mut first_at: BitsMap<[u64; 3], usize> = BitsMap::default();
    for (t, corners) in triangles.clone().enumerate() {
        for p in corners {
            // Adding 0 makes -0 the 0 it equals.
            let at = [p.x, p.y, p.z].map(|c| (c + 0.0).to_bits());
            if let Some(&taken) = first_at.get(&at) {
                let (a, b) = (root(&mut parent, t), root(&mut parent, taken));
                // The root of a part stays its first triangle.
                if let Some(up) = parent.get_mut(a.max(b)) {
                    *up = a.min(b);
                }
                continue;
            }
            let full = first_at.capacity();
            if first_at.len() == full {
                // The corners move to a larger table, and both are there until they have.
                let larger = table_bytes(full.saturating_add(1));
                if table_bytes(full).saturating_add(larger) > room {
                    return None;
                }
                first_at.try_reserve(1).ok()?;
            }
            first_at.insert(at, t);
        }
    }
    drop(first_at);
    let begun = parent.iter().enumerate().filter(|(t, up)| t == *up).count();
    if bytes_of::<TrianglePart>(begun) > room {
        return None;
    }
    let mut parts: Vec<TrianglePart> = Vec::new();
    parts.try_reserve_exact(begun).ok()?;
    for (t, corners) in triangles.enumerate() {
        let Some(&up) = parent.get(t) else { break };
        // The triangles before this one have the place of their part in `parts` for their parent by
        // now. One that is its own parent begins a part.
        let k = if up == t {
            let [corner, ..] = corners;
            parts.push(TrianglePart {
                bounds: Aabb3::EMPTY,
                corners: [corner; 7],
            });
            parts.len() - 1
        } else {
            parent.get(up).copied().unwrap_or(up)
        };
        if let Some(place) = parent.get_mut(t) {
            *place = k;
        }
        if let Some(part) = parts.get_mut(k) {
            let [_, x0, x1, y0, y1, z0, z1] = &mut part.corners;
            for p in corners {
                part.bounds.add(p);
                for (farther, end) in [
                    (p.x < x0.x, &mut *x0),
                    (p.x > x1.x, &mut *x1),
                    (p.y < y0.y, &mut *y0),
                    (p.y > y1.y, &mut *y1),
                    (p.z < z0.z, &mut *z0),
                    (p.z > z1.z, &mut *z1),
                ] {
                    if farther {
                        *end = p;
                    }
                }
            }
        }
    }
    Some(parts)
}

/// What `n` values of `T` take side by side (bytes).
fn bytes_of<T>(n: usize) -> usize {
    n.saturating_mul(size_of::<T>())
}

/// What the table of the corners takes with room for `n` of them (bytes): std's holds a power of
/// two of places, seven in eight of them to be filled, with a byte beside each, and fewer than 32
/// bytes to line them up and to end them.
fn table_bytes(n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let places = n.saturating_mul(8).div_ceil(7).checked_next_power_of_two();
    let place = size_of::<([u64; 3], usize)>() + 1;
    places.map_or(usize::MAX, |places| {
        places.max(4).saturating_mul(place).saturating_add(32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts with all the room there is.
    fn parts_of<T: IntoIterator<Item = [Vec3; 3], IntoIter: Clone>>(
        triangles: T,
    ) -> Vec<TrianglePart> {
        triangle_parts(triangles, usize::MAX).unwrap()
    }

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
        assert_eq!(parts_of(far.iter().chain(&near).copied()), both);
        let mixed = far.iter().zip(&near).flat_map(|(a, b)| [*a, *b]);
        assert_eq!(parts_of(mixed), both);
        assert_eq!(parts_of(near), both[1..]);
        // The far one reaches from (30, 0, 0) to (32, 2, 2).
        let least = Vec3::new(1.0, 0.0, 0.0);
        let held = |max: Vec3| both.map(|part| part.within(&Aabb3 { min: least, max }));
        assert_eq!(held(Vec3::new(32.0, 6.0, 7.0)), [true, true]);
        assert_eq!(held(Vec3::new(31.9, 6.0, 7.0)), [false, true]);
        assert_eq!(held(Vec3::new(32.0, 5.9, 7.0)), [true, false]);
        assert!(parts_of([]).is_empty());
    }

    /// A cube on the corner of another is one part with it, the box being both cubes'. One a hair
    /// away is not.
    #[test]
    fn a_shared_corner_joins_two_cubes() {
        let on = |x: f64| {
            let triangles = cube([-2.0, -2.0, -2.0], 2.0);
            parts_of(triangles.into_iter().chain(cube([x, 0.0, 0.0], 5.0)))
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
        assert_eq!(parts_of([a, b]).len(), 2);
        let parts = parts_of([a, b, across]);
        assert_eq!(parts.len(), 1);
        // Along x from 0 to 9, along y first up at 0; nothing is off z = 0.
        let first = at(0.0);
        assert_eq!(
            parts[0].corners,
            [first, first, at(9.0), first, up(0.0), first, first]
        );
        assert_eq!(parts[0].bounds.max, Vec3::new(9.0, 1.0, 0.0));
        let minus = [Vec3::new(-0.0, -0.0, 0.0), at(-1.0), up(-1.0)];
        assert_eq!(parts_of([a, minus]).len(), 1);
    }

    /// A thousand triangles take 8 bytes each to be joined. Loose, each is a part of 6 + 7 * 3 = 27
    /// numbers, 216 bytes: 224 000 together, more than it takes to look up their 3000 corners. In one
    /// place they are one part. Round one corner, each with two of its own, they are one part too, of
    /// 2001 corners: a table of 2048 places holds 1792 of those, so they move to one of 4096, and the
    /// 6144 places take 33 bytes each. With less room than that there is no answer.
    #[test]
    fn parts_are_worked_out_in_the_room_there_is_or_not_at_all() {
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let sheet = |apart: f64, fan: bool| {
            (0..1000_u32).map(move |i| {
                let x = f64::from(i) * apart;
                let first = if fan { at(0.0, -1.0) } else { at(x, 1.0) };
                [first, at(x, 0.0), at(x + 0.5, 0.0)]
            })
        };
        let count = |sheet, room| triangle_parts(sheet, room).map(|parts: Vec<_>| parts.len());
        let loose = 1000 * (8 + 216);
        assert_eq!(count(sheet(1.0, false), loose), Some(1000));
        assert_eq!(count(sheet(1.0, false), loose - 1), None);
        let one = 1000 * 8 + 216;
        assert_eq!(count(sheet(0.0, false), one), Some(1));
        // The first table, of 4 places, takes less than the part.
        assert_eq!(count(sheet(0.0, false), one - 1), None);
        let fan = 1000 * 8 + 6144 * 33;
        assert_eq!(count(sheet(1.0, true), fan + 64), Some(1));
        assert_eq!(count(sheet(1.0, true), fan), None);
        assert_eq!(count(sheet(1.0, false), 0), None);
    }
}
