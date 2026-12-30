//! Flat caps over the loops of a mesh cut. Each cap reuses the cut's own vertices, so it meets
//! the piece along every edge and adds no point. The nesting, the direction and the check of
//! every triangle are exact, on the coordinates left when the plane's largest one is dropped.
//! The triangulation comes from the caller: the one planar mesher is above this layer.

use super::{dominant, invalid, Cut, Piece, Rim, MEMORY, OPERATION};
use crate::mesh_reduce::orient2;
use crate::{Result, SolidError, Vec3};
use std::collections::HashSet;

/// Why a contour stays open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Uncapped {
    /// It is no loop: the mesh is open where the plane meets it.
    Open,
    /// It ends at a point where more than two contour ends meet.
    Branch,
    /// Triangles along it are wound against each other, so it has no inside.
    Winding,
    /// It is a hole, and the outline round it is open: the material is outside it.
    Hole,
    /// It touches or crosses itself or another loop, or encloses nothing.
    Unclear,
}

/// What [`cap`] added.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capped {
    /// How many triangles each kept piece gained: its last ones.
    pub added: usize,
    /// The contours left open, by their index in [`Cut::rims`].
    pub open: Vec<(usize, Uncapped)>,
}

type Flat = [f64; 2];

/// Fills one outer loop with its holes (the first loop is the outer one): the points, which must
/// be the loops' in their order, and counter-clockwise triangles over them. `None` where it can't.
pub trait Fill: FnMut(&[Vec<Flat>]) -> Option<(Vec<Flat>, Vec<[u32; 3]>)> {}
impl<F: FnMut(&[Vec<Flat>]) -> Option<(Vec<Flat>, Vec<[u32; 3]>)>> Fill for F {}

// A closed contour seen along the plane's normal.
struct Loop {
    rim: usize,
    points: Vec<Flat>,
    // Twice its area, positive when it turns left.
    area: f64,
    low: Flat,
    high: Flat,
}

fn turn(a: Flat, b: Flat, c: Flat) -> Option<i8> {
    let up = |[x, y]: Flat| [x, y, 0.0];
    orient2(up(a), up(b), up(c), 2)
}

fn sides(points: &[Flat]) -> impl Iterator<Item = (Flat, Flat)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
}

impl Loop {
    // `None` where its area is not told from none.
    fn of(rim: usize, points: Vec<Flat>) -> Option<Self> {
        let first = *points.first()?;
        let (mut low, mut high) = (first, first);
        let (mut area, mut size) = (0.0, 0.0);
        for (p, q) in sides(&points) {
            let ([ax, ay], [bx, by]) = (
                [p[0] - first[0], p[1] - first[1]],
                [q[0] - first[0], q[1] - first[1]],
            );
            area += ax * by - ay * bx;
            size += (ax * by).abs() + (ay * bx).abs();
            low = [low[0].min(p[0]), low[1].min(p[1])];
            high = [high[0].max(p[0]), high[1].max(p[1])];
        }
        let noise = f64::EPSILON * (points.len() as f64 + 8.0) * size;
        (area.is_finite() && area.abs() > noise).then_some(Self {
            rim,
            points,
            area,
            low,
            high,
        })
    }

    // Whether `p` is inside; `None` on the loop itself.
    fn holds(&self, p: Flat) -> Option<bool> {
        if (0..2).any(|k| {
            let at = |v: Flat| v.get(k).copied().unwrap_or(f64::NAN);
            at(p) < at(self.low) || at(p) > at(self.high)
        }) {
            return Some(false);
        }
        let mut inside = false;
        for (a, b) in sides(&self.points) {
            if (a[1] > p[1]) != (b[1] > p[1]) {
                match turn(a, b, p)? {
                    0 => return None,
                    side => inside ^= (side > 0) == (b[1] > a[1]),
                }
            } else if a == p || a[1] == p[1] && b[1] == p[1] && (a[0] <= p[0]) != (b[0] < p[0]) {
                return None;
            }
        }
        Some(inside)
    }
}

// An outer loop and the holes in it, as indices of loops.
struct Region {
    outer: usize,
    holes: Vec<usize>,
}

// The triangles over a region's own points, checked: each turns left, and together they have the
// region's sides, each once and running its way, and every other side twice, once each way.
fn filled(loops: &[Vec<Flat>], fill: &mut impl Fill) -> Option<Vec<[u32; 3]>> {
    let count = loops.iter().map(Vec::len).sum::<usize>();
    let (points, triangles) = fill(loops)?;
    if points.len() != count || !points.iter().eq(loops.iter().flatten()) {
        return None;
    }
    let mut open = HashSet::new();
    open.try_reserve(triangles.len().checked_mul(3)?).ok()?;
    for &[a, b, c] in &triangles {
        let [p, q, r] = [a, b, c].map(|i| points.get(i as usize).copied());
        if turn(p?, q?, r?) != Some(1) {
            return None;
        }
        for side in [(a, b), (b, c), (c, a)] {
            if !open.insert(side) {
                return None;
            }
        }
    }
    let mut first = 0u32;
    for ring in loops {
        let len = u32::try_from(ring.len()).ok()?;
        for i in 0..len {
            let next = if i + 1 == len { 0 } else { i + 1 };
            // Once only: a side both a triangle's and its neighbour's is no boundary.
            if !open.remove(&(first + i, first + next)) || open.contains(&(first + next, first + i))
            {
                return None;
            }
        }
        first += len;
    }
    open.iter()
        .all(|&(a, b)| open.contains(&(b, a)))
        .then_some(triangles)
}

fn add(
    piece: &mut Piece,
    triangles: &[[u32; 3]],
    ids: &[u32],
    flip: bool,
    facing: Vec3,
    limit: usize,
) -> Result<()> {
    if limit.saturating_sub(piece.triangles.len()) < triangles.len() {
        return Err(invalid("a cut mesh would exceed the triangle limit"));
    }
    let shaded = !piece.normals.is_empty();
    piece
        .triangles
        .try_reserve(triangles.len())
        .map_err(|_| invalid(MEMORY))?;
    if shaded {
        piece
            .normals
            .try_reserve(triangles.len())
            .map_err(|_| invalid(MEMORY))?;
    }
    for t in triangles {
        let [Some(a), Some(b), Some(c)] = t.map(|i| ids.get(i as usize).copied()) else {
            return Err(invalid("a cap refers to a missing point of the cut"));
        };
        piece
            .triangles
            .push(if flip { [a, c, b] } else { [a, b, c] });
        if shaded {
            piece.normals.push([facing.to_array(); 3]);
        }
    }
    Ok(())
}

/// Fill the closed loops of a cut made with this plane `normal`, holes left open, on every piece
/// kept. A contour that cannot be filled stays open and is named with the reason; the rest are
/// filled all the same. Old openings of the mesh are never filled.
///
/// The largest loop bounds material, as does every loop that turns the same way; the others are
/// holes, each in the smallest loop round it. Two shells that run through each other keep a cap
/// each, as they keep their walls. Where a contour is open the largest loop may be a hole in it,
/// so there the triangles say which loops bound material: they face out of it.
///
/// # Errors
/// More triangles than `limit` in a piece, no memory, or cancellation.
pub fn cap(
    cut: &mut Cut,
    normal: [f64; 3],
    limit: usize,
    mut cancelled: impl FnMut() -> bool,
    mut fill: impl Fill,
) -> Result<Capped> {
    let normal = Vec3::from(normal);
    let axis = dominant(normal);
    let flat = |p: &[f64; 3]| {
        let [x, y, z] = *p;
        match axis {
            0 => [y, z],
            1 => [z, x],
            _ => [x, y],
        }
    };
    let mut capped = Capped::default();
    let mut loops = Vec::new();
    for (index, rim) in cut.rims.iter().enumerate() {
        let why = if !rim.closed {
            Some(if rim.branched {
                Uncapped::Branch
            } else {
                Uncapped::Open
            })
        } else if !rim.oriented {
            Some(Uncapped::Winding)
        } else {
            match Loop::of(index, rim.points.iter().map(flat).collect()) {
                Some(seen) => {
                    loops.push(seen);
                    None
                }
                None => Some(Uncapped::Unclear),
            }
        };
        capped.open.extend(why.map(|why| (index, why)));
    }
    let Some(largest) = loops
        .iter()
        .max_by(|a, b| a.area.abs().total_cmp(&b.area.abs()))
    else {
        return Ok(capped);
    };
    // Which way an outline turns.
    let left = if cut.rims.iter().all(|rim| rim.closed) {
        largest.area > 0.0
    } else {
        normal.to_array().get(axis).is_some_and(|x| *x > 0.0)
    };
    let outline = |l: &Loop| (l.area > 0.0) == left;
    let mut regions: Vec<Region> = Vec::new();
    // From the smallest up, so the first loop found round a hole is the one it is in.
    let mut order: Vec<usize> = (0..loops.len()).collect();
    order.sort_by(|&a, &b| {
        let area = |i: usize| loops.get(i).map_or(0.0, |l| l.area.abs());
        area(a).total_cmp(&area(b)).then(a.cmp(&b))
    });
    for &i in &order {
        if loops.get(i).is_some_and(outline) {
            regions.push(Region {
                outer: i,
                holes: Vec::new(),
            });
        }
    }
    for (i, hole) in loops.iter().enumerate().filter(|(_, l)| !outline(l)) {
        if cancelled() {
            return Err(SolidError::cancelled(OPERATION));
        }
        let Some(&at) = hole.points.first() else {
            continue;
        };
        let round = regions.iter_mut().find_map(|region| {
            let outer = loops.get(region.outer)?;
            match (outer.area.abs() > hole.area.abs()).then(|| outer.holds(at)) {
                Some(Some(true)) => Some(Some(region)),
                Some(None) => Some(None),
                _ => None,
            }
        });
        match round {
            Some(Some(region)) => region.holes.push(i),
            Some(None) => capped.open.push((hole.rim, Uncapped::Unclear)),
            None => capped.open.push((hole.rim, Uncapped::Hole)),
        }
    }
    // Back in the order of the contours, so the result does not hang on their sizes.
    regions.sort_by_key(|r| r.outer);
    // The positive piece's triangles run along the contours, so its caps run against them.
    let along = normal.to_array().get(axis).is_some_and(|x| *x > 0.0) == left;
    let unit = normal.length_and_unit().map_or(normal, |(_, unit)| unit);
    let (up, down) = (unit, unit * -1.0);
    for region in regions {
        if cancelled() {
            return Err(SolidError::cancelled(OPERATION));
        }
        let members: Vec<&Loop> = std::iter::once(region.outer)
            .chain(region.holes)
            .filter_map(|i| loops.get(i))
            .collect();
        // Each loop so that the filled side is to its left.
        let turned = |l: &Loop| {
            let mut points = l.points.clone();
            if !left {
                points.reverse();
            }
            points
        };
        let rings: Vec<Vec<Flat>> = members.iter().map(|l| turned(l)).collect();
        let Some(triangles) = filled(&rings, &mut fill) else {
            capped
                .open
                .extend(members.iter().map(|l| (l.rim, Uncapped::Unclear)));
            continue;
        };
        for (piece, ids, runs_along) in [
            (
                &mut cut.positive,
                (|r: &Rim| &r.positive) as fn(&Rim) -> &Vec<u32>,
                false,
            ),
            (&mut cut.negative, |r: &Rim| &r.negative, true),
        ] {
            let Some(piece) = piece else { continue };
            let ids: Vec<u32> = members
                .iter()
                .filter_map(|l| cut.rims.get(l.rim))
                .flat_map(|r| {
                    let mut ids = ids(r).clone();
                    if !left {
                        ids.reverse();
                    }
                    ids
                })
                .collect();
            // The triangles run along rings that were turned over when the outline turns right.
            let flip = runs_along != left;
            let facing = if runs_along == along { up } else { down };
            add(piece, &triangles, &ids, flip, facing, limit)?;
        }
        capped.added += triangles.len();
    }
    capped.open.sort_by_key(|&(rim, _)| rim);
    Ok(capped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faceted_exchange::triangulate::triangulate;
    use crate::mesh_cut::{cut, Keep, Source};

    type Mesh = (Vec<[f64; 3]>, Vec<[u32; 3]>);

    fn ears(loops: &[Vec<Flat>]) -> Option<(Vec<Flat>, Vec<[u32; 3]>)> {
        Some(triangulate(loops.first()?, loops.get(1..)?))
    }

    // Closed tubes from z = 0 to 2, each square given by its low corner, size and whether it
    // bounds material (else it is a hole through the one before).
    fn tubes(squares: &[(f64, f64, f64, bool)]) -> Mesh {
        let (mut positions, mut triangles) = (Vec::new(), Vec::new());
        for &(x, y, size, solid) in squares {
            let k = positions.len() as u32;
            for z in [0., 2.] {
                positions.extend([
                    [x, y, z],
                    [x + size, y, z],
                    [x + size, y + size, z],
                    [x, y + size, z],
                ]);
            }
            for i in 0..4 {
                let j = (i + 1) % 4;
                for [a, b, c] in [[i, j, j + 4], [i, j + 4, i + 4]] {
                    let t = if solid { [a, b, c] } else { [a, c, b] };
                    triangles.push(t.map(|v| v + k));
                }
            }
        }
        (positions, triangles)
    }

    fn capped(mesh: &Mesh, normal: [f64; 3], normals: &[[[f64; 3]; 3]]) -> (Cut, Capped) {
        let source = Source {
            positions: &mesh.0,
            triangles: &mesh.1,
            normals,
        };
        let mut result = cut(source, [0., 0., 1.], normal, Keep::Both, 1000, || false).unwrap();
        let capped = cap(&mut result, normal, 1000, || false, ears).unwrap();
        (result, capped)
    }

    // The area of the last `count` triangles, along z.
    fn area(piece: &Piece, count: usize) -> f64 {
        let last = &piece.triangles[piece.triangles.len() - count..];
        last.iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| Vec3::from(piece.positions[i as usize]));
                (b - a).cross(c - a).z / 2.0
            })
            .sum()
    }

    // How many directed sides have no partner running the other way.
    fn open_sides(piece: &Piece) -> usize {
        let sides: Vec<_> = piece
            .triangles
            .iter()
            .flat_map(|&[a, b, c]| [(a, b), (b, c), (c, a)])
            .collect();
        let set: HashSet<_> = sides.iter().copied().collect();
        assert_eq!(set.len(), sides.len(), "a side twice the same way");
        sides
            .iter()
            .filter(|&&(a, b)| !set.contains(&(b, a)))
            .count()
    }

    #[test]
    fn caps_leave_holes_and_fill_what_stands_in_them() {
        // A 10 square with a 6 hole that holds a 2 post, and a 3 square beside it.
        let squares = [
            (0., 0., 10., true),
            (2., 2., 6., false),
            (4., 4., 2., true),
            (20., 0., 3., true),
        ];
        let mesh = tubes(&squares);
        for normal in [[0., 0., 1.], [0., 0., -1.], [0.1, 0.2, 3.]] {
            let (cut, added) = capped(&mesh, normal, &[]);
            assert_eq!((cut.contours.loops, added.open.len()), (4, 0));
            let (up, down) = (cut.positive.unwrap(), cut.negative.unwrap());
            // Each wall tube is open at its far end alone: four sides a square.
            assert_eq!((open_sides(&up), open_sides(&down)), (16, 16));
            // 100 - 36 + 4 + 9, facing away from each piece.
            let want = if normal[2] > 0. { 77. } else { -77. };
            assert!((area(&up, added.added) + want).abs() < 1e-9);
            assert!((area(&down, added.added) - want).abs() < 1e-9);
        }
    }

    #[test]
    fn a_mesh_wound_inward_gets_caps_wound_like_it() {
        let (positions, mut triangles) = tubes(&[(0., 0., 10., true), (2., 2., 6., false)]);
        for t in &mut triangles {
            t.swap(1, 2);
        }
        let normals = vec![[[1., 0., 0.]; 3]; triangles.len()];
        let (cut, added) = capped(&(positions, triangles), [0., 0., 2.], &normals);
        let (up, down) = (cut.positive.unwrap(), cut.negative.unwrap());
        assert_eq!((open_sides(&up), open_sides(&down)), (8, 8));
        assert!((area(&up, added.added) - 64.).abs() < 1e-9);
        assert_eq!(up.normals.last(), Some(&[[0., 0., 1.]; 3]));
        assert_eq!(down.normals.last(), Some(&[[0., 0., -1.]; 3]));
    }

    #[test]
    fn what_cannot_be_filled_stays_open_and_says_why() {
        // A tube with a wall missing, beside a whole one.
        let mut mesh = tubes(&[(0., 0., 1., true), (5., 0., 2., true)]);
        mesh.1.drain(0..2);
        let (cut, added) = capped(&mesh, [0., 0., 1.], &[]);
        assert_eq!(added.open, [(0, Uncapped::Open)]);
        assert!((area(&cut.negative.unwrap(), added.added) - 4.).abs() < 1e-9);
        // One wall wound the other way.
        let mut mesh = tubes(&[(0., 0., 1., true)]);
        mesh.1[0].swap(1, 2);
        mesh.1[1].swap(1, 2);
        let (_, added) = capped(&mesh, [0., 0., 1.], &[]);
        assert_eq!((added.added, added.open), (0, vec![(0, Uncapped::Winding)]));
        // A hole in nothing, and one that touches its outline.
        for (hole, why) in [
            ((50., 0., 1., false), Uncapped::Hole),
            ((0., 1., 1., false), Uncapped::Unclear),
        ] {
            let (_, added) = capped(&tubes(&[(0., 0., 4., true), hole]), [0., 0., 1.], &[]);
            assert!(added.open.contains(&(1, why)), "{added:?}");
        }
        // A tube with a wall missing: the hole through it stays one, the post in the hole is capped.
        for normal in [[0., 0., 1.], [0., 0., -1.], [0.1, 0.2, -3.]] {
            let mut mesh = tubes(&[(0., 0., 10., true), (2., 2., 6., false), (4., 4., 2., true)]);
            mesh.1.drain(0..2);
            let (cut, added) = capped(&mesh, normal, &[]);
            let mut reasons: Vec<_> = added.open.iter().map(|&(_, why)| why).collect();
            reasons.sort_by_key(|why| *why as u8);
            assert_eq!(reasons, [Uncapped::Open, Uncapped::Hole], "{normal:?}");
            let post = area(&cut.negative.unwrap(), added.added);
            assert!((post.abs() - 4.).abs() < 1e-9, "{normal:?}: {post}");
        }
        // A bow tie crosses itself: whatever the filler makes of it is not taken.
        let mut mesh = tubes(&[(0., 0., 4., true)]);
        for k in [0, 4] {
            mesh.0.swap(k + 2, k + 3);
            mesh.0[k + 2][0] += 1.;
        }
        let (_, added) = capped(&mesh, [0., 0., 1.], &[]);
        assert_eq!((added.added, added.open), (0, vec![(0, Uncapped::Unclear)]));
    }

    #[test]
    fn a_cap_that_does_not_fit_the_loop_is_refused() {
        let ring = vec![vec![[0., 0.], [4., 0.], [4., 4.], [0., 4.]]];
        let with = |triangles: Vec<[u32; 3]>| {
            let points = ring.concat();
            filled(&ring, &mut move |_: &[Vec<Flat>]| {
                Some((points.clone(), triangles.clone()))
            })
        };
        assert!(with(vec![[0, 1, 2], [0, 2, 3]]).is_some());
        for wrong in [
            vec![[0, 1, 2]],
            vec![[0, 2, 1], [0, 2, 3]],
            vec![[0, 1, 2], [0, 2, 3], [0, 1, 3]],
            vec![[0, 1, 9]],
            vec![],
        ] {
            assert!(with(wrong).is_none());
        }
    }
}
