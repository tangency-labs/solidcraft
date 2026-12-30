//! The separate pieces of an indexed mesh.
//!
//! Triangles that share an edge (the same two vertex indices) belong to one piece; pieces that
//! only touch at a vertex, or not at all, are separate. A shell that closes on itself and looks
//! inward is the wall of a hollow, not a piece of its own: it goes with the smallest piece round
//! it. A shell that looks outward inside another is a solid of its own, as a ball loose in a box
//! is.
//!
//! Deviations: no upstream counterpart.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};

use crate::mesh_reduce::nesting::{file_rounding, met_shells};
use crate::mesh_reduce::volume::{triangle_solid_angle, Volume};
use crate::{Result, SolidError, Vec3};

const OPERATION: &str = "mesh.split";
const MISSING: &str = "a triangle has a corner that is missing or not finite";
/// Triangles read between two looks at the cancel request.
const STRIDE: u64 = 4096;
/// Most triangles read to find the pieces round the hollows: about half a minute.
const MOST_WORK: u64 = 1 << 29;
/// Points of a hollow tried before a piece it touches everywhere is passed over.
const TRIES: usize = 16;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OPERATION, reason)
}

/// What was read so far, polled for a cancel request and held to [`MOST_WORK`].
struct Work<C> {
    done: u64,
    cancel: C,
}

impl<C: FnMut() -> bool> Work<C> {
    fn step(&mut self) -> Result<()> {
        self.done = self.done.saturating_add(1);
        if self.done % STRIDE == 0 && (self.cancel)() {
            return Err(SolidError::cancelled(OPERATION));
        }
        if self.done > MOST_WORK {
            return Err(invalid(
                "the mesh has too many hollows to tell which piece each is in",
            ));
        }
        Ok(())
    }
}

/// The least and greatest coordinates of a piece's corners.
#[derive(Clone, Copy)]
struct Bounds {
    lo: [f64; 3],
    hi: [f64; 3],
}

impl Bounds {
    const EMPTY: Self = Self {
        lo: [f64::INFINITY; 3],
        hi: [f64::NEG_INFINITY; 3],
    };

    fn grow(&mut self, p: Vec3) {
        for ((lo, hi), v) in self.lo.iter_mut().zip(&mut self.hi).zip(p.to_array()) {
            *lo = lo.min(v);
            *hi = hi.max(v);
        }
    }

    fn holds(&self, other: &Self) -> bool {
        self.lo.iter().zip(&other.lo).all(|(a, b)| a <= b)
            && self.hi.iter().zip(&other.hi).all(|(a, b)| a >= b)
    }

    fn size(&self) -> f64 {
        self.lo
            .iter()
            .zip(&self.hi)
            .map(|(lo, hi)| hi - lo)
            .product()
    }
}

/// The first triangle of the group `at` is in, by way of the links in `group`.
fn root(group: &mut [usize], mut at: usize) -> usize {
    while let Some(&next) = group.get(at) {
        if next == at {
            break;
        }
        let further = group.get(next).copied().unwrap_or(next);
        if let Some(slot) = group.get_mut(at) {
            *slot = further;
        }
        at = further;
    }
    at
}

/// One separate piece of a mesh, over its own vertices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshPiece {
    /// The vertices the piece uses, in the order its triangles name them.
    pub positions: Vec<Vec3>,
    /// The piece's triangles, wound as given, over `positions`.
    pub triangles: Vec<[u32; 3]>,
    /// Which triangle of the whole mesh each of `triangles` is.
    pub source_triangles: Vec<usize>,
    /// The marked edges that are sides of the piece, over `positions`, sorted.
    pub marked: Vec<[u32; 2]>,
}

/// The pieces of [`separate_pieces`], each over its own vertices. `marked` are edges, given as
/// pairs of vertex indices, that each piece names among its own sides (a polygon's fan
/// diagonals, say).
///
/// # Errors
/// As [`separate_pieces`].
pub fn split(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    marked: &[[u32; 2]],
    mut cancel: impl FnMut() -> bool,
) -> Result<Vec<MeshPiece>> {
    let marked: HashSet<(u32, u32)> = marked.iter().map(|&[a, b]| (a.min(b), a.max(b))).collect();
    let mut out = Vec::new();
    for piece in separate_pieces(positions, triangles, &mut cancel)? {
        if cancel() {
            return Err(SolidError::cancelled(OPERATION));
        }
        let mut made = MeshPiece::default();
        let mut own: HashMap<u32, u32> = HashMap::new();
        let mut sides = BTreeSet::new();
        for &index in &piece {
            let source = triangles.get(index).ok_or_else(|| invalid(MISSING))?;
            let mut corners = [0; 3];
            for (corner, from) in corners.iter_mut().zip(source) {
                *corner = if let Some(known) = own.get(from) {
                    *known
                } else {
                    let next = u32::try_from(made.positions.len())
                        .map_err(|_| invalid("too many vertices"))?;
                    let at = positions.get(*from as usize);
                    made.positions.push(*at.ok_or_else(|| invalid(MISSING))?);
                    own.insert(*from, next);
                    next
                };
            }
            if !marked.is_empty() {
                let ([a, b, c], [x, y, z]) = (*source, corners);
                for (from, to, p, q) in [(a, b, x, y), (b, c, y, z), (c, a, z, x)] {
                    if marked.contains(&(from.min(to), from.max(to))) {
                        sides.insert([p.min(q), p.max(q)]);
                    }
                }
            }
            made.triangles.push(corners);
        }
        made.source_triangles = piece;
        made.marked = sides.into_iter().collect();
        out.push(made);
    }
    if cancel() {
        return Err(SolidError::cancelled(OPERATION));
    }
    Ok(out)
}

/// The triangles of `triangles` grouped into the separate pieces of the mesh: each piece lists
/// its triangles in the order given, and the pieces come in the order of their first triangle.
/// Every triangle is in exactly one.
///
/// # Errors
/// When `cancel` returns true, a corner is missing or not finite, or the mesh has so many
/// hollows that placing them all would take too long.
pub fn separate_pieces(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    cancel: impl FnMut() -> bool,
) -> Result<Vec<Vec<usize>>> {
    let mut work = Work { done: 0, cancel };
    let finite = |p: &Vec3| p.to_array().iter().all(|v| v.is_finite());
    let corners = |t: &[u32; 3]| -> Option<[Vec3; 3]> {
        let [a, b, c] = t.map(|i| positions.get(i as usize).copied().filter(finite));
        Some([a?, b?, c?])
    };

    // Joined across edges; the smaller index leads, so a group is known by its first triangle.
    let mut group: Vec<usize> = (0..triangles.len()).collect();
    // Each edge: a triangle on it, and how many more run along it one way than the other.
    let mut edges: HashMap<(u32, u32), (usize, i64)> = HashMap::new();
    for (index, triangle) in triangles.iter().enumerate() {
        work.step()?;
        corners(triangle).ok_or_else(|| invalid(MISSING))?;
        let &[a, b, c] = triangle;
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let way = if from < to { 1 } else { -1 };
            let (first, runs) = edges
                .entry((from.min(to), from.max(to)))
                .or_insert((index, 0));
            *runs += way;
            let (x, y) = (root(&mut group, index), root(&mut group, *first));
            if let Some(slot) = group.get_mut(x.max(y)) {
                *slot = x.min(y);
            }
        }
    }

    let mut slot_of: HashMap<usize, usize> = HashMap::new();
    let mut shells: Vec<Vec<usize>> = Vec::new();
    for index in 0..triangles.len() {
        let first = root(&mut group, index);
        let slot = *slot_of.entry(first).or_insert(shells.len());
        match shells.get_mut(slot) {
            Some(shell) => shell.push(index),
            None => shells.push(vec![index]),
        }
    }
    if shells.len() < 2 {
        return Ok(shells);
    }

    let mut closed = vec![true; shells.len()];
    for (first, runs) in edges.values() {
        if *runs != 0 {
            let slot = slot_of.get(&root(&mut group, *first));
            if let Some(closed) = slot.and_then(|slot| closed.get_mut(*slot)) {
                *closed = false;
            }
        }
    }
    drop(edges);

    let mut bounds = vec![Bounds::EMPTY; shells.len()];
    let mut inward: Vec<usize> = Vec::new();
    for (slot, ((shell, bounds), closed)) in shells.iter().zip(&mut bounds).zip(&closed).enumerate()
    {
        let mut volume: Option<Volume> = None;
        for index in shell {
            work.step()?;
            let t = triangles
                .get(*index)
                .and_then(corners)
                .ok_or_else(|| invalid(MISSING))?;
            for p in t {
                bounds.grow(p);
            }
            volume.get_or_insert_with(|| Volume::certified(t[0])).add(t);
        }
        if *closed && volume.and_then(|v| v.sign()) == Some(Ordering::Less) {
            inward.push(slot);
        }
    }

    // The pieces each hollow may be in, by their boxes, the smallest first.
    let mut around: Vec<Vec<usize>> = Vec::new();
    for hollow in &inward {
        let own = bounds.get(*hollow).unwrap_or(&Bounds::EMPTY);
        let mut round: Vec<(f64, usize)> = Vec::new();
        for (slot, b) in bounds.iter().enumerate() {
            work.step()?;
            if inward.binary_search(&slot).is_err() && b.holds(own) {
                round.push((b.size(), slot));
            }
        }
        round.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        around.push(round.into_iter().map(|(_, slot)| slot).collect());
    }
    // One point of a hollow says whether a piece holds all of it only where the two do not cross.
    let walls: BTreeSet<usize> = around.iter().flatten().copied().collect();
    let walls: Vec<usize> = walls.into_iter().collect();
    let mut stopped = None;
    let met = met_shells(
        positions,
        triangles,
        &shells,
        &inward,
        &walls,
        file_rounding,
        || match work.step() {
            Ok(()) => false,
            Err(e) => {
                stopped = Some(e);
                true
            }
        },
    );
    let met = met.map_err(|e| stopped.unwrap_or(e))?;

    // The piece each hollow is in. What holds a hollow is itself no hollow, so none waits for
    // another.
    let mut into: Vec<(usize, usize)> = Vec::new();
    for ((&hollow, round), met) in inward.iter().zip(around).zip(&met) {
        let Some(shell) = shells.get(hollow) else {
            continue;
        };
        for slot in round {
            let Some(wall) = shells.get(slot) else {
                continue;
            };
            if let Some(beside) = met.get(&slot) {
                if beside.outside {
                    continue;
                }
                into.push((hollow, slot));
                break;
            }
            let mut turns = None;
            for index in shell.iter().step_by((shell.len() / TRIES).max(1)) {
                let Some([a, b, c]) = triangles.get(*index).and_then(corners) else {
                    continue;
                };
                turns = turns_round(
                    wall.iter()
                        .filter_map(|i| triangles.get(*i).and_then(corners)),
                    (a + b + c) / 3.0,
                    &mut work,
                )?;
                if turns.is_some() {
                    break;
                }
            }
            if turns.is_some_and(|turns| turns > 0.5) {
                into.push((hollow, slot));
                break;
            }
        }
    }
    for (hollow, slot) in into {
        let wall = shells.get_mut(hollow).map(std::mem::take);
        if let (Some(wall), Some(piece)) = (wall, shells.get_mut(slot)) {
            piece.extend(wall);
            piece.sort_unstable();
        }
    }
    shells.retain(|shell| !shell.is_empty());
    shells.sort_by_key(|shell| shell.first().copied());
    Ok(shells)
}

/// How many times `wall` winds round `at`: about 1 inside a shell that looks outward, also one
/// with a small gap, and 0 outside. `None` when `at` lies on it.
fn turns_round<C: FnMut() -> bool>(
    wall: impl Iterator<Item = [Vec3; 3]>,
    at: Vec3,
    work: &mut Work<C>,
) -> Result<Option<f64>> {
    let mut angle = 0.0;
    for t in wall {
        work.step()?;
        let Some(seen) = triangle_solid_angle(t, at) else {
            return Ok(None);
        };
        angle += seen;
    }
    Ok(Some(angle / (4.0 * std::f64::consts::PI)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mesh of boxes, each `(low corner, size, looks inward)`, 12 triangles a box.
    fn boxes(of: &[([f64; 3], f64, bool)]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        const FACETS: [[u32; 3]; 12] = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let (mut points, mut facets) = (Vec::new(), Vec::new());
        for &([x, y, z], s, inward) in of {
            let base = points.len() as u32;
            for (i, j, k) in [
                (0., 0., 0.),
                (1., 0., 0.),
                (1., 1., 0.),
                (0., 1., 0.),
                (0., 0., 1.),
                (1., 0., 1.),
                (1., 1., 1.),
                (0., 1., 1.),
            ] {
                points.push(Vec3::new(x + s * i, y + s * j, z + s * k));
            }
            facets.extend(FACETS.map(|[a, b, c]| {
                let [b, c] = if inward { [c, b] } else { [b, c] };
                [a + base, b + base, c + base]
            }));
        }
        (points, facets)
    }

    /// The boxes each piece is made of.
    fn pieces(points: &[Vec3], facets: &[[u32; 3]]) -> Vec<Vec<usize>> {
        separate_pieces(points, facets, || false)
            .unwrap()
            .into_iter()
            .map(|piece| {
                let mut of: Vec<usize> = piece.iter().map(|t| t / 12).collect();
                of.dedup();
                of
            })
            .collect()
    }

    #[test]
    fn boxes_apart_are_pieces_in_the_order_given() {
        let (points, facets) = boxes(&[
            ([20., 0., 0.], 5., false),
            ([0., 0., 0.], 5., false),
            ([40., 0., 0.], 5., false),
        ]);
        assert_eq!(pieces(&points, &facets), [[0], [1], [2]]);
        assert_eq!(pieces(&points, &facets[..12]), [[0]]);
        assert!(pieces(&points, &[]).is_empty());
    }

    #[test]
    fn a_hollow_goes_with_the_piece_round_it() {
        // A box with a hollow, in the hollow a smaller box with a hollow of its own, and a solid
        // box far off that comes first.
        let (points, facets) = boxes(&[
            ([100., 0., 0.], 5., false),
            ([4., 4., 4.], 2., true),
            ([1., 1., 1.], 8., true),
            ([3., 3., 3.], 4., false),
            ([0., 0., 0.], 10., false),
        ]);
        assert_eq!(pieces(&points, &facets), [vec![0], vec![1, 3], vec![2, 4]]);
    }

    #[test]
    fn an_inverted_box_with_nothing_round_it_is_a_piece() {
        let (points, facets) = boxes(&[([0., 0., 0.], 5., true), ([3., 3., 20.], 5., false)]);
        assert_eq!(pieces(&points, &facets), [[0], [1]]);
    }

    #[test]
    fn a_hollow_stays_in_a_box_with_a_missing_triangle() {
        let (points, mut facets) = boxes(&[([4., 4., 4.], 1., true), ([0., 0., 0.], 10., false)]);
        facets.pop();
        assert_eq!(pieces(&points, &facets), [[0, 1]]);
    }

    #[test]
    fn an_inward_box_that_crosses_a_wall_is_in_no_order_a_hollow_of_it() {
        // An L-shaped prism whose box holds the inward box, which passes through both sides of
        // the L's notch.
        let foot = [
            [0., 0.],
            [10., 0.],
            [10., 5.],
            [5., 5.],
            [5., 10.],
            [0., 10.],
        ];
        let mut points: Vec<Vec3> = [0., 10.]
            .iter()
            .flat_map(|&z| foot.map(|[x, y]| Vec3::new(x, y, z)))
            .collect();
        let mut facets = Vec::new();
        for [a, b, c] in [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5]] {
            facets.extend([[a, c, b], [a + 6, b + 6, c + 6]]);
        }
        for a in 0..6 {
            let b = (a + 1) % 6;
            facets.extend([[a, b, b + 6], [a, b + 6, a + 6]]);
        }
        let prism = facets.len();
        // One that crosses and one, smaller, that is whole in the prism.
        let (more, inward) = boxes(&[([4., 4., 4.], 4., true), ([1., 1., 1.], 2., true)]);
        points.extend(more);
        let inward: Vec<_> = inward.iter().map(|t| t.map(|i| i + 12)).collect();
        for first in 0..12 {
            let mut all = facets.clone();
            all.extend((0..12).map(|k| inward[(first + k) % 12]));
            all.extend(&inward[12..]);
            let found = separate_pieces(&points, &all, || false).unwrap();
            let sizes: Vec<_> = found.iter().map(Vec::len).collect();
            assert_eq!(sizes, [prism + 12, 12], "first facet {first}");
        }
    }

    #[test]
    fn a_hollow_that_touches_its_wall_stays_with_it() {
        let (points, facets) = boxes(&[([0., 2., 2.], 4., true), ([0., 0., 0.], 10., false)]);
        assert_eq!(pieces(&points, &facets), [[0, 1]]);
    }

    #[test]
    fn boxes_that_share_an_edge_are_one_piece_and_a_corner_two() {
        let (points, facets) = boxes(&[([0., 0., 0.], 5., false), ([5., 5., 0.], 5., false)]);
        // Corner 2 and 6 of the first box are 0 and 4 of the second.
        let joined = |both: bool| -> Vec<[u32; 3]> {
            let onto = |i: u32| match i {
                8 => 2,
                12 if both => 6,
                i => i,
            };
            facets.iter().map(|t| t.map(onto)).collect()
        };
        assert_eq!(pieces(&points, &joined(true)), [[0, 1]]);
        assert_eq!(pieces(&points, &joined(false)), [[0], [1]]);
    }

    #[test]
    fn a_split_names_each_pieces_own_vertices_and_marked_edges() {
        let (points, facets) = boxes(&[([0., 0., 0.], 5., false), ([9., 0., 0.], 5., false)]);
        // The facets of the two boxes take turns; edges 0-2 and 4-6 are diagonals, 8-14 no edge.
        let mixed: Vec<[u32; 3]> = (0..12).flat_map(|k| [facets[12 + k], facets[k]]).collect();
        let marked = [[2, 0], [4, 6], [8, 10], [8, 14]];
        let split = split(&points, &mixed, &marked, || false).unwrap();
        assert_eq!(split.len(), 2);
        for (k, piece) in split.iter().enumerate() {
            assert_eq!(piece.positions.len(), 8);
            assert_eq!(
                piece.source_triangles,
                (0..12).map(|t| 2 * t + k).collect::<Vec<_>>()
            );
            for (own, from) in piece.triangles.iter().zip(&piece.source_triangles) {
                let at = |t: &[u32; 3], points: &[Vec3]| t.map(|i| points[i as usize].to_array());
                assert_eq!(at(own, &piece.positions), at(&mixed[*from], &points));
            }
            let ends: Vec<_> = piece
                .marked
                .iter()
                .map(|e| e.map(|i| piece.positions[i as usize].z))
                .collect();
            assert_eq!(ends, [vec![[0., 0.]], vec![[0., 0.], [5., 5.]]][k]);
        }
    }

    #[test]
    fn a_missing_corner_and_a_cancel_are_refused() {
        let (points, facets) = boxes(&[([0., 0., 0.], 5., false), ([9., 0., 0.], 5., false)]);
        assert!(separate_pieces(&points[..12], &facets, || false).is_err());
        // Also where the mesh is one piece.
        for bad in [f64::NAN, f64::INFINITY] {
            let mut points = points.clone();
            points[3].y = bad;
            assert!(separate_pieces(&points, &facets[..12], || false).is_err());
        }
        assert!(separate_pieces(&points[..7], &facets[..12], || false).is_err());
        // A cancel that comes only once the last piece is made still counts.
        let polls = std::cell::Cell::new(0);
        let made = split(&points, &facets, &[], || {
            polls.set(polls.get() + 1);
            false
        });
        assert_eq!(made.unwrap().len(), 2);
        let last = polls.replace(0);
        let late = split(&points, &facets, &[], || {
            polls.set(polls.get() + 1);
            polls.get() == last
        });
        assert!(late.is_err());
        let many: Vec<_> = facets.iter().copied().cycle().take(5000).collect();
        assert!(separate_pieces(&points, &many, || true).is_err());
    }
}
