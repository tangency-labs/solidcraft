//! The parts of a body joined into one mesh that is closed where the parts are.
//!
//! A body is read from an interchange file part by part: an extrusion, a shell, what a
//! cut left of another. Whoever shows the body takes corners that coincide
//! for one corner, and a closed surface for one whose every edge two
//! triangles share, running opposite ways along it. Parts put side by side
//! as they come fail that in several ways, each of which [`join`] puts
//! right where it can:
//!
//! - **The same triangle twice.** A surface written with both of its sides
//!   (a pane of glass, a duct's sheet) keeps one of them. Two solids that
//!   touch over a whole face lose both: the face is inside their union.
//! - **A face that meets its neighbours part way along its edge.** The
//!   edge is split there, so the faces share whole edges.
//! - **Corners a hair's breadth apart.** They become one corner; along
//!   open edges, corners as far apart as single precision puts them.
//! - **One facet left out** of a shell is put in.
//! - **Solids that touch along an edge, or lie in each other.** Each stays
//!   closed on its own: where they share corners, those are told apart.
//!
//! What still is not closed after that, and has no open edge, is tried two
//! more ways: its faces turned to look outwards (a surface model need not
//! say which way they look), and faces that lie on each other in part cut
//! to what each has alone. Either is kept only when it closes the body.
//!
//! What stays open is a surface that bounds no solid in the interchange file: a
//! surface model, an open shell, a tube without its ends, faces whose
//! edges do not meet.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::difference;
use super::geometry::{bounds_of, Bounds};
use super::mesh::{Mesh, Refusal};
use crate::geom::certified::{next_down, next_up};
use crate::math::det;
use crate::mesh_reduce::volume::winding_number;
use crate::Vec3;

type V3 = [f64; 3];

/// Corners nearer than this (mm) are one corner.
const SAME: f64 = 1e-3;
/// What is open is brought together more freely: corners on edges only one face has are one
/// when nearer than this (mm), and such a corner nearer such an edge than this, between its
/// ends, lies on it. A file written in single precision has its numbers some thousandths of
/// a millimetre off, tens of metres from its origin, and what closes there must not stay open
/// for that; what is closed already is not touched.
const ON_EDGE: f64 = 0.02;
/// Most cells of the search grid one edge is looked up in; a longer
/// edge is checked against every open corner.
const MOST_CELLS: i64 = 512;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(u: V3, v: V3) -> V3 {
    [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ]
}

/// `f` of the matching coordinates of `a` and `b`.
fn zip_with<A: Copy, B: Copy, T>(a: [A; 3], b: [B; 3], f: impl Fn(A, B) -> T) -> [T; 3] {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

/// The item at `at` taken out, the last one put in its place.
fn swap_out<T>(items: &mut Vec<T>, at: usize) {
    if let Some(last) = items.pop() {
        if let Some(slot) = items.get_mut(at) {
            *slot = last;
        }
    }
}

/// A mesh being put together: corners that coincide are one, and each
/// triangle remembers the part it came from.
#[derive(Default)]
struct Joined {
    points: Vec<V3>,
    /// The corners by the cell of a grid of [`SAME`] they lie in.
    cells: HashMap<[i64; 3], Vec<u32>>,
    triangles: Vec<[u32; 3]>,
    part: Vec<u32>,
}

impl Joined {
    /// The corner at `p`: one already there within [`SAME`] of it, whichever cell of the grid
    /// that one fell in, or a new one. The cells are twice [`SAME`] wide, so those to look in
    /// are its own and the nearer neighbour each way: eight.
    fn corner(&mut self, p: V3) -> u32 {
        let at = p.map(|c| c / (2.0 * SAME));
        let cell = at.map(|c| c.floor() as i64);
        let side = at.map(|c| if c - c.floor() < 0.5 { -1 } else { 1 });
        for dx in [0, side[0]] {
            for dy in [0, side[1]] {
                for dz in [0, side[2]] {
                    let near = [
                        cell[0].saturating_add(dx),
                        cell[1].saturating_add(dy),
                        cell[2].saturating_add(dz),
                    ];
                    let Some(there) = self.cells.get(&near) else {
                        continue;
                    };
                    for index in there {
                        let Some(&q) = self.points.get(*index as usize) else {
                            continue;
                        };
                        let d = sub(q, p);
                        if dot(d, d) <= SAME * SAME {
                            return *index;
                        }
                    }
                }
            }
        }
        let index = self.points.len() as u32;
        self.points.push(p);
        self.cells.entry(cell).or_default().push(index);
        index
    }

    fn add(&mut self, mesh: &Mesh, part: u32) {
        for t in &mesh.triangles {
            let corners = t.map(|i| mesh.positions.get(i as usize).copied());
            let [Some(a), Some(b), Some(c)] = corners else {
                continue;
            };
            if ![a, b, c].iter().flatten().all(|x| x.is_finite()) {
                continue;
            }
            let t = [self.corner(a), self.corner(b), self.corner(c)];
            if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                self.triangles.push(t);
                self.part.push(part);
            }
        }
    }

    fn mesh(self) -> Mesh {
        // Only the corners still in use, in their order.
        let mut new = vec![u32::MAX; self.points.len()];
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        'triangles: for t in &self.triangles {
            let mut corners = [0; 3];
            for (slot, i) in corners.iter_mut().zip(t) {
                let (Some(at), Some(p)) = (new.get_mut(*i as usize), self.points.get(*i as usize))
                else {
                    continue 'triangles;
                };
                if *at == u32::MAX {
                    *at = positions.len() as u32;
                    positions.push(*p);
                }
                *slot = *at;
            }
            triangles.push(corners);
        }
        Mesh {
            positions,
            triangles,
        }
    }
}

fn sides(t: [u32; 3]) -> [(u32, u32); 3] {
    [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
}

fn key(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

/// How many triangles use each edge.
fn uses(triangles: &[[u32; 3]]) -> HashMap<(u32, u32), u32> {
    let mut uses: HashMap<(u32, u32), u32> = HashMap::with_capacity(triangles.len() * 2);
    for t in triangles {
        for (a, b) in sides(*t) {
            *uses.entry(key(a, b)).or_default() += 1;
        }
    }
    uses
}

/// Whether every edge is shared by exactly two triangles, and there are some.
fn closed(triangles: &[[u32; 3]]) -> bool {
    !triangles.is_empty() && uses(triangles).values().all(|n| *n == 2)
}

/// What to do with faces that lie on each other.
#[derive(Clone, Copy, PartialEq)]
enum Twice {
    /// One of them stays: a surface given with both its sides.
    KeepOne,
    /// A pair that face opposite ways goes, and of the rest one stays: a face inside a
    /// shape made of blocks.
    Cancel,
    /// A pair that face opposite ways goes, the rest stay: solids that touch there, and
    /// solids that lie in each other.
    Meet,
    /// They stay as they are.
    Leave,
}

fn normal(points: &[V3], t: [u32; 3]) -> Option<V3> {
    let [a, b, c] = t.map(|i| points.get(i as usize).copied());
    let (a, b, c) = (a?, b?, c?);
    let n = cross(sub(b, a), sub(c, a));
    let length = dot(n, n).sqrt();
    (length > 1e-9).then(|| n.map(|x| x / length))
}

/// The flat faces of the parts, of two triangles or more: the triangles of one part that lie
/// in one plane, face the same way and hang together over edges only the two of them share.
/// Triangles `keep` has lost are no part of any.
fn flat_faces(
    points: &[V3],
    triangles: &[[u32; 3]],
    part: &[u32],
    keep: &[bool],
) -> Vec<Vec<usize>> {
    let normals: Vec<Option<V3>> = triangles.iter().map(|t| normal(points, *t)).collect();
    let kept = |index: &usize| keep.get(*index).copied().unwrap_or(false);
    let mut at_edge: HashMap<(u32, u32, u32), Vec<(usize, bool)>> =
        HashMap::with_capacity(triangles.len() * 2);
    for (index, t) in triangles
        .iter()
        .enumerate()
        .filter(|(index, _)| kept(index))
    {
        let Some(&owner) = part.get(index) else {
            continue;
        };
        for (a, b) in sides(*t) {
            at_edge
                .entry((owner, a.min(b), a.max(b)))
                .or_default()
                .push((index, a < b));
        }
    }
    let mut group: Vec<usize> = (0..triangles.len()).collect();
    for pair in at_edge.values() {
        let &[(first, way), (second, other)] = pair.as_slice() else {
            continue;
        };
        // Neighbours of one face run opposite ways along the edge between them.
        if way == other {
            continue;
        }
        if let (Some(Some(n)), Some(Some(m))) = (normals.get(first), normals.get(second)) {
            if dot(*n, *m) > 1.0 - 1e-9 {
                let (a, b) = (root(&mut group, first), root(&mut group, second));
                if let Some(slot) = group.get_mut(a) {
                    *slot = b;
                }
            }
        }
    }
    let mut faces: HashMap<usize, Vec<usize>> = HashMap::new();
    for index in (0..triangles.len()).filter(kept) {
        faces
            .entry(root(&mut group, index))
            .or_default()
            .push(index);
    }
    let mut faces: Vec<Vec<usize>> = faces.into_values().filter(|face| face.len() > 1).collect();
    faces.sort_by_key(|face| face.first().copied());
    faces
}

/// Faces (each a list of triangles) that have the same outline lie on each other: deal with
/// each such group as `rule` says (it is given one triangle of each face). `keep` loses the
/// triangles that go, and `met` gains a triangle of each of two faces that went as a pair.
fn settle(
    points: &[V3],
    triangles: &[[u32; 3]],
    faces: &[Vec<usize>],
    rule: &impl Fn(&[usize]) -> Twice,
    keep: &mut [bool],
    met: &mut Vec<(usize, usize)>,
) {
    // A face by its outline: the edges only one of its triangles has.
    let mut groups: HashMap<Vec<(u32, u32)>, Vec<usize>> = HashMap::with_capacity(faces.len());
    for (at, face) in faces.iter().enumerate() {
        let mut edges: HashMap<(u32, u32), u32> = HashMap::with_capacity(face.len() * 3);
        for t in face.iter().filter_map(|index| triangles.get(*index)) {
            for (a, b) in sides(*t) {
                *edges.entry(key(a, b)).or_default() += 1;
            }
        }
        let mut outline: Vec<(u32, u32)> = edges
            .into_iter()
            .filter(|(_, n)| *n == 1)
            .map(|(edge, _)| edge)
            .collect();
        outline.sort_unstable();
        groups.entry(outline).or_default().push(at);
    }
    let mut groups: Vec<&Vec<usize>> = groups.values().filter(|g| g.len() > 1).collect();
    groups.sort_by_key(|g| g.first().copied());
    let first = |face: &usize| faces.get(*face).and_then(|face| face.first()).copied();
    let normal_of = |face: &usize| {
        first(face)
            .and_then(|t| triangles.get(t))
            .and_then(|t| normal(points, *t))
    };
    for group in groups {
        let Some(facing) = group.first().and_then(normal_of) else {
            continue;
        };
        let (mut one_way, mut other_way): (Vec<usize>, Vec<usize>) = group
            .iter()
            .partition(|face| normal_of(face).is_some_and(|n| dot(n, facing) > 0.0));
        let of_each: Vec<usize> = group.iter().filter_map(first).collect();
        let rule = rule(&of_each);
        if rule == Twice::Leave {
            continue;
        }
        let mut drop = |face: usize| {
            for index in faces.get(face).into_iter().flatten() {
                if let Some(kept) = keep.get_mut(*index) {
                    *kept = false;
                }
            }
        };
        if rule != Twice::KeepOne {
            while let (Some(a), Some(b)) = (one_way.last().copied(), other_way.last().copied()) {
                drop(a);
                drop(b);
                if let (Some(a), Some(b)) = (first(&a), first(&b)) {
                    met.push((a, b));
                }
                one_way.pop();
                other_way.pop();
            }
        }
        if rule != Twice::Meet {
            one_way
                .into_iter()
                .chain(other_way)
                .skip(1)
                .for_each(&mut drop);
        }
    }
}

/// The triangles left when what lies on something else is dealt with as `rule` says: first
/// triangles with the same three corners, then flat faces with the same outline, however each
/// is cut into triangles. With them, a triangle of each of two faces that went as a pair.
fn without_doubles(
    points: &[V3],
    triangles: &[[u32; 3]],
    part: &[u32],
    rule: impl Fn(&[usize]) -> Twice,
) -> (Vec<usize>, Vec<(usize, usize)>) {
    let mut keep = vec![true; triangles.len()];
    let mut met = Vec::new();
    let singly: Vec<Vec<usize>> = (0..triangles.len()).map(|index| vec![index]).collect();
    settle(points, triangles, &singly, &rule, &mut keep, &mut met);
    let faces = flat_faces(points, triangles, part, &keep);
    settle(points, triangles, &faces, &rule, &mut keep, &mut met);
    let kept = keep
        .iter()
        .enumerate()
        .filter(|(_, keep)| **keep)
        .map(|(at, _)| at)
        .collect();
    (kept, met)
}

/// Steps a full turn about an edge is told in: faces nearer than one are at the same angle.
const TURN: f64 = 67_108_864.0;

/// The faces at an edge more than two share, as the pairs that bound what is solid between
/// them: going round the edge, a face that has the solid ahead of it and the next one, that
/// has it behind. `None` when they do not go in such pairs: a surface with a fin.
fn pairs_about(
    points: &[V3],
    triangles: &[[u32; 3]],
    (low, high): (u32, u32),
    faces: &[(usize, bool)],
) -> Option<Vec<(usize, usize)>> {
    let forward = faces.iter().filter(|(_, forward)| *forward).count();
    if faces.len() % 2 != 0 || forward * 2 != faces.len() {
        return None;
    }
    let (from, to) = (*points.get(low as usize)?, *points.get(high as usize)?);
    let axis = sub(to, from);
    let length = dot(axis, axis).sqrt();
    if length < 1e-12 {
        return None;
    }
    let axis = axis.map(|x| x / length);
    // Where each face leaves the edge, square to it.
    let away = |index: usize| -> Option<V3> {
        let third = triangles
            .get(index)?
            .iter()
            .copied()
            .find(|c| *c != low && *c != high)?;
        let to_third = sub(*points.get(third as usize)?, from);
        let along = dot(to_third, axis);
        let square = sub(to_third, axis.map(|x| x * along));
        let length = dot(square, square).sqrt();
        (length > 1e-12).then(|| square.map(|x| x / length))
    };
    let u = away(faces.first()?.0)?;
    let w = cross(axis, u);
    let mut round: Vec<(i64, bool, usize)> = Vec::new();
    for (index, forward) in faces {
        let d = away(*index)?;
        let angle = det::atan2(dot(d, w), dot(d, u)) / std::f64::consts::TAU * TURN;
        // The angle is a whole number of steps within half a turn either way: its remainder
        // is exact.
        round.push((angle.round().rem_euclid(TURN) as i64, !*forward, *index));
    }
    round.sort_unstable();
    // A face that runs along the edge low to high has the solid at lesser angles, one that
    // runs the other way at greater ones: round the edge they take turns. Faces at one
    // angle come in the order that keeps the turns, whichever kind went before them.
    let in_turns = |mut backward: bool| -> Option<Vec<(usize, usize)>> {
        let mut order: Vec<(bool, usize)> = Vec::new();
        let mut rest = round.as_slice();
        while let Some((angle, _, _)) = rest.first() {
            let here = rest.iter().take_while(|(a, _, _)| a == angle).count();
            let (same, after) = rest.split_at_checked(here)?;
            rest = after;
            let mut left: Vec<Option<(bool, usize)>> = same
                .iter()
                .map(|(_, backward, index)| Some((*backward, *index)))
                .collect();
            for _ in 0..left.len() {
                let next = left
                    .iter_mut()
                    .find(|face| face.is_some_and(|(b, _)| b != backward))?;
                order.extend(next.take());
                backward = !backward;
            }
        }
        (order.first()?.0 != order.last()?.0).then_some(())?;
        let mut pairs = Vec::new();
        for (at, (backward, index)) in order.iter().enumerate() {
            if *backward {
                pairs.push((*index, order.get(at + 1).or_else(|| order.first())?.1));
            }
        }
        Some(pairs)
    };
    in_turns(true).or_else(|| in_turns(false))
}

/// An edge with the faces at it, each with whether it runs along the edge low to high.
type FacesAt = ((u32, u32), Vec<(usize, bool)>);

/// Which triangles hang together over the edges at which a solid has only two: a number for
/// each, the same for those that do.
fn sheets(triangles: &[[u32; 3]], at_edge: &[FacesAt]) -> Vec<usize> {
    let mut sheet: Vec<usize> = (0..triangles.len()).collect();
    for (_, faces) in at_edge {
        if let &[(first, _), (second, _)] = faces.as_slice() {
            unite(&mut sheet, first, second);
        }
    }
    (0..triangles.len())
        .map(|index| root(&mut sheet, index))
        .collect()
}

/// The mesh with corners told apart where solids only touch. Whoever shows a mesh takes
/// equal corners for one corner and a closed surface for one whose every edge two triangles
/// share; where solids touch along an edge four share it. There the faces are paired as they
/// bound the solids: those of one solid (`of` tells which a triangle is of) with each other;
/// among them two of one sheet (see [`sheets`]) when each sheet has two, else as they lie
/// round the edge. Each pair gets corners of its own, moved by the least a number can differ
/// from the place they share.
fn apart(points: &[V3], triangles: &[[u32; 3]], of: impl Fn(usize) -> u32) -> Mesh {
    let mut all: HashMap<(u32, u32), Vec<(usize, bool)>> =
        HashMap::with_capacity(triangles.len() * 2);
    for (index, t) in triangles.iter().enumerate() {
        for (a, b) in sides(*t) {
            all.entry(key(a, b)).or_default().push((index, a < b));
        }
    }
    // The faces at each edge, solid by solid; two faces are a pair whosever they are.
    let mut at_edge: Vec<FacesAt> = Vec::new();
    for (edge, faces) in all {
        if faces.len() <= 2 {
            at_edge.push((edge, faces));
            continue;
        }
        let mut solids: BTreeMap<u32, Vec<(usize, bool)>> = BTreeMap::new();
        for face in faces {
            solids.entry(of(face.0)).or_default().push(face);
        }
        at_edge.extend(solids.into_values().map(|faces| (edge, faces)));
    }
    at_edge.sort_unstable_by_key(|(edge, faces)| (*edge, faces.first().copied()));
    let sheet = sheets(triangles, &at_edge);
    let by_sheet = |faces: &[(usize, bool)]| -> Option<Vec<(usize, usize)>> {
        let mut sorted: Vec<(usize, bool, usize)> = faces
            .iter()
            .map(|(index, forward)| (sheet.get(*index).copied().unwrap_or(0), *forward, *index))
            .collect();
        sorted.sort_unstable();
        sorted
            .chunks(2)
            .map(|two| match two {
                [a, b] if a.0 == b.0 && a.1 != b.1 => Some((a.2, b.2)),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .filter(|pairs| {
                // Two of each sheet, and no sheet with four.
                pairs.len() * 2 == faces.len()
                    && sorted
                        .chunks(2)
                        .filter_map(|two| two.first().map(|first| first.0))
                        .collect::<HashSet<_>>()
                        .len()
                        == pairs.len()
            })
    };
    // A triangle's corner, as a number; corners go together across the edges of a pair.
    let slot = |index: usize, corner: u32| {
        index * 3
            + triangles
                .get(index)
                .and_then(|t| t.iter().position(|c| *c == corner))
                .unwrap_or(0)
    };
    let mut group: Vec<usize> = (0..triangles.len() * 3).collect();
    let tie = |group: &mut [usize], first: usize, second: usize, (a, b): (u32, u32)| {
        for corner in [a, b] {
            unite(group, slot(first, corner), slot(second, corner));
        }
    };
    for (edge, faces) in &at_edge {
        let pairs = if faces.len() > 2 {
            by_sheet(faces).or_else(|| pairs_about(points, triangles, *edge, faces))
        } else {
            None
        };
        match pairs {
            Some(pairs) => pairs
                .into_iter()
                .for_each(|(first, second)| tie(&mut group, first, second, *edge)),
            None => faces.windows(2).for_each(|pair| {
                if let [(first, _), (second, _)] = pair {
                    tie(&mut group, *first, *second, *edge);
                }
            }),
        }
    }
    let mut out = Mesh::default();
    let mut taken: HashSet<[u64; 3]> = HashSet::with_capacity(points.len());
    let mut new: HashMap<usize, u32> = HashMap::with_capacity(points.len());
    for (index, t) in triangles.iter().enumerate() {
        let mut corners = [0; 3];
        for (at, (slot, corner)) in corners.iter_mut().zip(t).enumerate() {
            let Some(mut p) = points.get(*corner as usize).copied() else {
                return Mesh::default();
            };
            *slot = *new
                .entry(root(&mut group, index * 3 + at))
                .or_insert_with(|| {
                    let mut upwards = true;
                    while !taken.insert(p.map(|x| (x + 0.0).to_bits())) {
                        let next = next_up(p[0]);
                        if upwards && next.is_finite() {
                            p[0] = next;
                        } else {
                            upwards = false;
                            p[0] = next_down(p[0]);
                        }
                    }
                    out.positions.push(p);
                    out.positions.len() as u32 - 1
                });
        }
        out.triangles.push(corners);
    }
    out
}

fn root(group: &mut [usize], mut i: usize) -> usize {
    loop {
        let Some(&parent) = group.get(i) else {
            return i;
        };
        if parent == i {
            return i;
        }
        let grand = group.get(parent).copied().unwrap_or(parent);
        if let Some(slot) = group.get_mut(i) {
            *slot = grand;
        }
        i = grand;
    }
}

/// The groups of `a` and `b` made one, named by the lesser of their roots.
fn unite(group: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(group, a), root(group, b));
    if let Some(slot) = group.get_mut(a.max(b)) {
        *slot = a.min(b);
    }
}

/// Split triangles where an open corner lies part way along an unpaired edge. A contact
/// edge can have three uses until its fourth use is split into matching segments.
fn split_at_corners(points: &[V3], triangles: &mut Vec<[u32; 3]>, part: &mut Vec<u32>) -> bool {
    let uses = uses(triangles);
    let unpaired = |a: u32, b: u32| uses.get(&key(a, b)).is_some_and(|n| *n % 2 == 1);
    let mut corners: Vec<u32> = uses
        .iter()
        .filter(|(_, n)| **n == 1)
        .flat_map(|((a, b), _)| [*a, *b])
        .collect();
    if corners.is_empty() {
        return false;
    }
    corners.sort_unstable();
    corners.dedup();
    // The open corners by the cell of a grid they lie in.
    let (mut low, mut high) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in corners.iter().filter_map(|c| points.get(*c as usize)) {
        low = zip_with(low, *p, f64::min);
        high = zip_with(high, *p, f64::max);
    }
    let cell = (zip_with(high, low, |h, l| h - l)
        .into_iter()
        .fold(0.0, f64::max)
        / 48.0)
        .max(1.0);
    let at = |p: V3| zip_with(p, low, |x, l| ((x - l) / cell).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    for c in &corners {
        if let Some(p) = points.get(*c as usize) {
            grid.entry(at(*p)).or_default().push(*c);
        }
    }
    let mut split = false;
    let mut found: Vec<(f64, u32)> = Vec::new();
    for index in 0..triangles.len() {
        let Some(&[t0, t1, t2]) = triangles.get(index) else {
            continue;
        };
        for (a, b, c) in [(t0, t1, t2), (t1, t2, t0), (t2, t0, t1)] {
            if !unpaired(a, b) {
                continue;
            }
            let (Some(&pa), Some(&pb)) = (points.get(a as usize), points.get(b as usize)) else {
                continue;
            };
            let ab = sub(pb, pa);
            let length2 = dot(ab, ab);
            if length2 < SAME * SAME {
                continue;
            }
            found.clear();
            let mut check = |v: u32| {
                if v == a || v == b || v == c {
                    return;
                }
                let Some(&pv) = points.get(v as usize) else {
                    return;
                };
                let av = sub(pv, pa);
                let along = dot(av, ab) / length2;
                let margin = ON_EDGE / length2.sqrt();
                if along <= margin || along >= 1.0 - margin {
                    return;
                }
                let off = sub(av, ab.map(|x| x * along));
                if dot(off, off) < ON_EDGE * ON_EDGE {
                    found.push((along, v));
                }
            };
            let (from, to) = (at(pa.map(|x| x - ON_EDGE)), at(pb.map(|x| x - ON_EDGE)));
            let (from, to) = (
                zip_with(from, to, |f, t| f.min(t) - 1),
                zip_with(from, to, |f, t| f.max(t) + 1),
            );
            let cells = zip_with(from, to, |f, t| t - f + 1)
                .into_iter()
                .product::<i64>();
            if cells > MOST_CELLS {
                for v in &corners {
                    check(*v);
                }
            } else {
                for x in from[0]..=to[0] {
                    for y in from[1]..=to[1] {
                        for z in from[2]..=to[2] {
                            for v in grid.get(&[x, y, z]).into_iter().flatten() {
                                check(*v);
                            }
                        }
                    }
                }
            }
            if found.is_empty() {
                continue;
            }
            found.sort_by(|x, y| x.0.total_cmp(&y.0));
            found.dedup_by_key(|x| x.1);
            let Some(&owner) = part.get(index) else {
                break;
            };
            // A fan from the corner across: the same turn as the triangle had.
            let mut from = a;
            let mut first = true;
            for (_, v) in found.iter().copied().chain([(1.0, b)]) {
                let piece = [from, v, c];
                if first {
                    if let Some(slot) = triangles.get_mut(index) {
                        *slot = piece;
                    }
                    first = false;
                } else {
                    triangles.push(piece);
                    part.push(owner);
                }
                from = v;
            }
            split = true;
            // Its other edges are looked at when the triangles are gone through again.
            break;
        }
    }
    split
}

/// Close the holes one triangle would fill: three edges that only one face each has, running
/// round three corners. A shell written as closed with one facet left out is closed again.
/// Returns whether any was filled.
fn fill_triangles(triangles: &mut Vec<[u32; 3]>) -> bool {
    let edge_uses = uses(triangles);
    // Each open edge as the face that is missing would run along it: against the one there.
    let mut onward: HashMap<u32, Vec<u32>> = HashMap::new();
    for t in &*triangles {
        for (a, b) in sides(*t) {
            if edge_uses.get(&key(a, b)) == Some(&1) {
                onward.entry(b).or_default().push(a);
            }
        }
    }
    if onward.is_empty() {
        return false;
    }
    let runs = |from: u32, to: u32| onward.get(&from).is_some_and(|ends| ends.contains(&to));
    let mut starts: Vec<u32> = onward.keys().copied().collect();
    starts.sort_unstable();
    let known: HashSet<_> = triangles.iter().copied().map(sorted).collect();
    let mut candidates = Vec::new();
    for u in starts {
        for v in onward
            .get(&u)
            .into_iter()
            .flatten()
            .copied()
            .filter(|v| *v > u)
        {
            for w in onward
                .get(&v)
                .into_iter()
                .flatten()
                .copied()
                .filter(|w| *w > u && *w != v)
            {
                if runs(w, u) && !known.contains(&sorted([u, v, w])) {
                    candidates.push([u, v, w]);
                }
            }
        }
    }
    let demand = uses(&candidates);
    let before = triangles.len();
    triangles.extend(candidates.into_iter().filter(|t| {
        sides(*t)
            .iter()
            .all(|&(a, b)| demand.get(&key(a, b)) == Some(&1))
    }));
    triangles.len() != before
}

/// Join nearby ends of opposed open edges, without collapsing an existing edge.
/// Returns whether any corners were joined.
fn weld_open(points: &[V3], triangles: &mut Vec<[u32; 3]>, part: &mut Vec<u32>) -> bool {
    let uses = uses(triangles);
    let mut adjacent: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(a, b) in uses.keys() {
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    let mut boundary: HashMap<u32, Vec<(u32, bool)>> = HashMap::new();
    for &t in &*triangles {
        for (a, b) in sides(t) {
            if uses.get(&key(a, b)) == Some(&1) {
                boundary.entry(a).or_default().push((b, true));
                boundary.entry(b).or_default().push((a, false));
            }
        }
    }
    let seam = |a: u32, b: u32| {
        let (Some(&p), Some(&q)) = (points.get(a as usize), points.get(b as usize)) else {
            return false;
        };
        boundary
            .get(&a)
            .into_iter()
            .flatten()
            .any(|&(end_a, forward)| {
                boundary
                    .get(&b)
                    .into_iter()
                    .flatten()
                    .any(|&(end_b, other_way)| {
                        let (Some(&end_a), Some(&end_b)) =
                            (points.get(end_a as usize), points.get(end_b as usize))
                        else {
                            return false;
                        };
                        let (u, v) = (Vec3::from(end_a) - p.into(), Vec3::from(end_b) - q.into());
                        let (a, b) = (u.length(), v.length());
                        if forward == other_way
                            || !a.is_finite()
                            || !b.is_finite()
                            || a <= ON_EDGE
                            || b <= ON_EDGE
                        {
                            return false;
                        }
                        let (u, v) = (u / a, v / b);
                        u.dot(v) > 0. && u.cross(v).length() * a.min(b) <= ON_EDGE
                    })
            })
    };
    let mut open: Vec<u32> = uses
        .iter()
        .filter(|(_, n)| **n == 1)
        .flat_map(|((a, b), _)| [*a, *b])
        .collect();
    open.sort_unstable();
    open.dedup();
    let mut cells: HashMap<[i64; 3], Vec<u32>> = HashMap::with_capacity(open.len());
    let mut one: HashMap<u32, u32> = HashMap::new();
    for corner in open {
        let Some(p) = points.get(corner as usize).copied() else {
            continue;
        };
        let cell = p.map(|c| (c / ON_EDGE).floor() as i64);
        let mut found = None;
        'cells: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let near = [
                        cell[0].saturating_add(dx),
                        cell[1].saturating_add(dy),
                        cell[2].saturating_add(dz),
                    ];
                    for other in cells.get(&near).into_iter().flatten() {
                        let collapses = adjacent
                            .get(&corner)
                            .into_iter()
                            .flatten()
                            .any(|next| one.get(next).unwrap_or(next) == other);
                        if collapses || !seam(corner, *other) {
                            continue;
                        }
                        let Some(&q) = points.get(*other as usize) else {
                            continue;
                        };
                        let d = sub(q, p);
                        if dot(d, d) <= ON_EDGE * ON_EDGE {
                            found = Some(*other);
                            break 'cells;
                        }
                    }
                }
            }
        }
        match found {
            Some(other) => {
                one.insert(corner, other);
            }
            None => cells.entry(cell).or_default().push(corner),
        }
    }
    if one.is_empty() {
        return false;
    }
    let mut at = 0;
    while let Some(t) = triangles
        .get(at)
        .map(|t| t.map(|c| one.get(&c).copied().unwrap_or(c)))
    {
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            swap_out(triangles, at);
            swap_out(part, at);
        } else {
            if let Some(slot) = triangles.get_mut(at) {
                *slot = t;
            }
            at += 1;
        }
    }
    true
}

/// Faces that meet part way along each other's edges made to share whole edges, and holes of
/// one facet closed.
fn mend(points: &[V3], triangles: &mut Vec<[u32; 3]>, part: &mut Vec<u32>) {
    weld_open(points, triangles, part);
    // A split leaves triangles whose other open edges may need one too: a triangle has
    // three edges, so a few rounds do.
    for _ in 0..6 {
        if !split_at_corners(points, triangles, part) {
            break;
        }
    }
    if fill_triangles(triangles) {
        let owner = part.last().copied().unwrap_or(0);
        part.resize(triangles.len(), owner);
    }
}

fn sorted(mut t: [u32; 3]) -> [u32; 3] {
    t.sort_unstable();
    t
}

/// One part put right on its own: what lies on something else, and faces meeting part way
/// along edges. With it, whether it is closed once solids that only touch are told apart.
fn tidy(mesh: &Mesh) -> (Mesh, bool) {
    let mut joined = Joined::default();
    joined.add(mesh, 0);
    if closed(&joined.triangles) {
        return (joined.mesh(), true);
    }
    let take = |kept: &[usize]| -> Vec<[u32; 3]> {
        kept.iter()
            .filter_map(|at| joined.triangles.get(*at).copied())
            .collect()
    };
    let mended = |mut triangles: Vec<[u32; 3]>| {
        let mut owner = vec![0; triangles.len()];
        mend(&joined.points, &mut triangles, &mut owner);
        triangles
    };
    let shut = |triangles: &[[u32; 3]]| closed(&apart(&joined.points, triangles, |_| 0).triangles);
    let single = || {
        mended(take(
            &without_doubles(&joined.points, &joined.triangles, &joined.part, |_| {
                Twice::KeepOne
            })
            .0,
        ))
    };
    let cancelled = take(
        &without_doubles(&joined.points, &joined.triangles, &joined.part, |_| {
            Twice::Cancel
        })
        .0,
    );
    let (triangles, is_shut) = if cancelled.is_empty() {
        // Nothing but a surface given with both its sides: one of them is the surface.
        (single(), false)
    } else if shut(&joined.triangles) {
        // Solids that touch, or a solid and a sheet: all of it stays.
        return (joined.mesh(), true);
    } else {
        // Faces inside a shape made of blocks, when taking them out closes it; else what
        // is there twice is there once.
        let cancelled = mended(cancelled);
        if shut(&cancelled) {
            (cancelled, true)
        } else {
            let single = single();
            let is_shut = shut(&single);
            (single, is_shut)
        }
    };
    joined.triangles = triangles;
    (joined.mesh(), is_shut)
}

/// Most pieces one triangle may be cut into by those that lie on it.
const MOST_PIECES: usize = 256;

/// A corner of a piece of a triangle: where it lies in the triangle's plane, and in space.
type Corner = ([f64; 2], V3);

fn area2(piece: &[Corner]) -> f64 {
    piece
        .iter()
        .zip(piece.iter().cycle().skip(1))
        .map(|((a, _), (b, _))| a[0] * b[1] - b[0] * a[1])
        .sum()
}

/// A piece that turns left, cut along the line from `a` to `b`: what of it lies to the left
/// of the line, and what to the right.
fn split(piece: &[Corner], a: [f64; 2], b: [f64; 2]) -> (Vec<Corner>, Vec<Corner>) {
    const ON: f64 = 1e-7;
    let along = [b[0] - a[0], b[1] - a[1]];
    let length = det::hypot(along[0], along[1]).max(1e-300);
    let side = |p: &Corner| (along[0] * (p.0[1] - a[1]) - along[1] * (p.0[0] - a[0])) / length;
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for (p, q) in piece.iter().zip(piece.iter().cycle().skip(1)) {
        let (s, t) = (side(p), side(q));
        if s >= -ON {
            left.push(*p);
        }
        if s <= ON {
            right.push(*p);
        }
        if (s > ON && t < -ON) || (s < -ON && t > ON) {
            let k = s / (s - t);
            let at = (
                [
                    p.0[0] + (q.0[0] - p.0[0]) * k,
                    p.0[1] + (q.0[1] - p.0[1]) * k,
                ],
                zip_with(p.1, q.1, |x, y| x + (y - x) * k),
            );
            left.push(at);
            right.push(at);
        }
    }
    (left, right)
}

/// Whether a piece is more than a sliver: wider than a tenth of a micrometre.
fn wide(piece: &[Corner]) -> bool {
    let round: f64 = piece
        .iter()
        .zip(piece.iter().cycle().skip(1))
        .map(|((a, _), (b, _))| det::hypot(b[0] - a[0], b[1] - a[1]))
        .sum();
    piece.len() >= 3 && area2(piece) > 1e-4 * round
}

/// A piece less what of it a triangle (turning left) covers: the piece itself when the
/// triangle covers none of it.
fn minus(piece: Vec<Corner>, triangle: &[[f64; 2]; 3]) -> Vec<Vec<Corner>> {
    let [p, q, r] = *triangle;
    let edges = [(p, q), (q, r), (r, p)];
    let mut covered = piece.clone();
    for (a, b) in edges {
        covered = split(&covered, a, b).0;
        if !wide(&covered) {
            return vec![piece];
        }
    }
    let (mut out, mut rest) = (Vec::new(), piece);
    for (a, b) in edges {
        let (left, right) = split(&rest, a, b);
        if wide(&right) {
            out.push(right);
        }
        rest = left;
        if !wide(&rest) {
            break;
        }
    }
    out
}

/// Faces that lie on each other in part put right, in each plane: where two look opposite
/// ways (solids that touch over part of a face; a face a cut left lying on the one it was
/// cut from) both lose what they share, and where two look the same way the later loses it.
/// What [`settle`] does for faces with the same outline, for any that overlap. The pieces
/// meet their neighbours part way along edges, which [`mend`] puts right after. Returns
/// whether anything was cut.
fn flatten(
    points: &mut Vec<V3>,
    triangles: &mut Vec<[u32; 3]>,
    part: &mut Vec<u32>,
    tolerance: f64,
) -> bool {
    struct Flat {
        index: usize,
        /// Whether it looks the way its plane's normal does.
        up: bool,
        /// Its corners in the plane, turning left, and in space.
        corners: [Corner; 3],
        low: [f64; 2],
        high: [f64; 2],
    }
    // The triangles by the plane they lie in: its normal, the one of the two that has its
    // largest part positive, and how far it is from the origin. Ordered, so the triangles of
    // one plane come in the same order on every run.
    let mut planes: Vec<Option<V3>> = Vec::new();
    let mut buckets: BTreeMap<([i32; 3], i64), Vec<usize>> = BTreeMap::new();
    for (index, t) in triangles.iter().enumerate() {
        let facing = normal(points, *t).map(|n| {
            let most = n.into_iter().max_by(|x, y| x.abs().total_cmp(&y.abs()));
            if most.is_some_and(|most| most < 0.0) {
                n.map(|x| -x)
            } else {
                n
            }
        });
        if let (Some(n), Some(&corner)) = (facing, points.get(t[0] as usize)) {
            let level = dot(n, corner);
            buckets
                .entry((
                    n.map(|x| (x * 1e4).round() as i32),
                    (level / tolerance).floor() as i64,
                ))
                .or_default()
                .push(index);
        }
        planes.push(facing);
    }
    let mut group: Vec<usize> = (0..triangles.len()).collect();
    for ((facing, level), members) in &buckets {
        let Some(&head) = members.first() else {
            continue;
        };
        let next = buckets
            .get(&(*facing, level.saturating_add(1)))
            .and_then(|above| above.first());
        for other in members.iter().skip(1).chain(next) {
            unite(&mut group, head, *other);
        }
    }
    let mut in_plane: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for index in buckets.values().flatten() {
        in_plane
            .entry(root(&mut group, *index))
            .or_default()
            .push(*index);
    }

    let mut cut: HashMap<usize, (bool, Vec<Vec<Corner>>)> = HashMap::new();
    for members in in_plane.values().filter(|members| members.len() > 1) {
        let Some(&head) = members.first() else {
            continue;
        };
        let Some(Some(n)) = planes.get(head).copied() else {
            continue;
        };
        let Some(&origin) = triangles.get(head).and_then(|t| points.get(t[0] as usize)) else {
            continue;
        };
        let least = (0..3)
            .zip(n)
            .min_by(|(_, x), (_, y)| x.abs().total_cmp(&y.abs()))
            .map_or(0, |(at, _)| at);
        let seed = [0, 1, 2].map(|at| if at == least { 1.0 } else { 0.0 });
        let u = cross(n, seed);
        let length = dot(u, u).sqrt();
        let u = u.map(|x| x / length);
        let v = cross(n, u);
        let mut flats: Vec<Flat> = Vec::new();
        for index in members {
            let Some(t) = triangles.get(*index) else {
                continue;
            };
            let [Some(a), Some(b), Some(c)] = t.map(|c| points.get(c as usize).copied()) else {
                continue;
            };
            let corners = [a, b, c].map(|p| {
                let from = sub(p, origin);
                ([dot(from, u), dot(from, v)], p)
            });
            if corners
                .iter()
                .any(|(_, p)| dot(sub(*p, origin), n).abs() > tolerance)
            {
                continue;
            }
            let up = area2(&corners) > 0.0;
            let corners = if up {
                corners
            } else {
                [corners[0], corners[2], corners[1]]
            };
            let low = corners.iter().fold([f64::MAX; 2], |low, (p, _)| {
                [low[0].min(p[0]), low[1].min(p[1])]
            });
            let high = corners.iter().fold([f64::MIN; 2], |high, (p, _)| {
                [high[0].max(p[0]), high[1].max(p[1])]
            });
            flats.push(Flat {
                index: *index,
                up,
                corners,
                low,
                high,
            });
        }
        // Visit possible takers lazily: retaining every overlapping pair is quadratic storage.
        flats.sort_by(|a, b| a.low[0].total_cmp(&b.low[0]));
        for flat in &flats {
            let mut pieces = vec![flat.corners.to_vec()];
            let mut changed = false;
            for taker in flats.iter().take_while(|other| other.low[0] < flat.high[0]) {
                if taker.index == flat.index
                    || (taker.up == flat.up && taker.index > flat.index)
                    || taker.high[0] <= flat.low[0]
                    || taker.low[1] >= flat.high[1]
                    || taker.high[1] <= flat.low[1]
                    || !overlap(&flat.corners.map(|c| c.0), &taker.corners.map(|c| c.0))
                {
                    continue;
                }
                changed = true;
                let triangle = taker.corners.map(|c| c.0);
                pieces = pieces
                    .into_iter()
                    .flat_map(|piece| minus(piece, &triangle))
                    .collect();
                if pieces.len() > MOST_PIECES {
                    return false;
                }
                if pieces.is_empty() {
                    break;
                }
            }
            if changed {
                cut.insert(flat.index, (flat.up, pieces));
            }
        }
    }
    if cut.is_empty() {
        return false;
    }
    // The triangles again, those that were cut as their pieces.
    let mut known: HashMap<[u64; 3], u32> = HashMap::new();
    let (was, owners) = (std::mem::take(triangles), std::mem::take(part));
    for (index, (t, owner)) in was.iter().zip(&owners).enumerate() {
        let Some((up, pieces)) = cut.get(&index) else {
            triangles.push(*t);
            part.push(*owner);
            continue;
        };
        for piece in pieces {
            let corners: Vec<u32> = piece
                .iter()
                .map(|(_, p)| {
                    let bits = p.map(|x| (x + 0.0).to_bits());
                    // Its own corners are the ones it had; a new one is new once.
                    t.iter()
                        .copied()
                        .find(|c| {
                            points
                                .get(*c as usize)
                                .is_some_and(|q| q.map(|x| (x + 0.0).to_bits()) == bits)
                        })
                        .unwrap_or_else(|| {
                            *known.entry(bits).or_insert_with(|| {
                                points.push(*p);
                                points.len() as u32 - 1
                            })
                        })
                })
                .collect();
            let (Some(&a), Some(&first)) = (corners.first(), piece.first()) else {
                continue;
            };
            for (pair, ends) in corners.windows(2).zip(piece.windows(2)).skip(1) {
                let (&[b, c], &[at_b, at_c]) = (pair, ends) else {
                    continue;
                };
                if a != b && b != c && a != c && wide(&[first, at_b, at_c]) {
                    triangles.push(if *up { [a, b, c] } else { [a, c, b] });
                    part.push(*owner);
                }
            }
        }
    }
    true
}

/// Most triangles a surface may have for its sheets to be turned outward: each sheet is
/// looked at against all of it.
const MOST_TO_TURN: usize = 40_000;

/// The sheets of a surface that has no open edge, each turned to face out of what the surface
/// bounds: a surface model need not say which way its faces look, and where several solids'
/// skins meet along an edge, the faces there pair up only when each looks outwards. A sheet
/// is what hangs together over the edges two faces share; whether it looks outwards is told
/// by what a line from just in front of it crosses on its way out. Returns whether any
/// triangle was turned.
fn turn_outward(points: &[V3], triangles: &mut [[u32; 3]]) -> bool {
    const WAYS: [V3; 3] = [
        [0.371_390_7, 0.557_086_0, 0.742_781_4],
        [-0.666_666_7, 0.333_333_3, 0.666_666_7],
        [0.267_261_2, -0.801_783_7, 0.534_522_5],
    ];
    if triangles.len() > MOST_TO_TURN {
        return false;
    }
    let mut at_edge: HashMap<(u32, u32), Vec<(usize, bool)>> =
        HashMap::with_capacity(triangles.len() * 2);
    for (index, t) in triangles.iter().enumerate() {
        for (a, b) in sides(*t) {
            at_edge.entry(key(a, b)).or_default().push((index, a < b));
        }
    }
    if at_edge.values().any(|faces| faces.len() < 2) {
        return false;
    }
    // The sheets, each triangle turned to agree with the first of its sheet.
    let mut sheet = vec![usize::MAX; triangles.len()];
    let mut turned = vec![false; triangles.len()];
    let mut sheets: Vec<Vec<usize>> = Vec::new();
    for seed in 0..triangles.len() {
        match sheet.get_mut(seed) {
            Some(slot) if *slot == usize::MAX => *slot = sheets.len(),
            _ => continue,
        }
        let mut members = vec![seed];
        let mut at = 0;
        while let Some(index) = members.get(at).copied() {
            at += 1;
            let Some(&t) = triangles.get(index) else {
                continue;
            };
            for (a, b) in sides(t) {
                let Some(&[first, second]) = at_edge.get(&key(a, b)).map(Vec::as_slice) else {
                    continue;
                };
                let (other, way) = if first.0 == index { second } else { first };
                // Neighbours of one way round run opposite ways along the edge between them.
                let turn = turned.get(index).copied().unwrap_or(false) ^ ((a < b) == way);
                let Some(&there) = sheet.get(other) else {
                    continue;
                };
                if there == usize::MAX {
                    if let Some(slot) = sheet.get_mut(other) {
                        *slot = sheets.len();
                    }
                    if let Some(slot) = turned.get_mut(other) {
                        *slot = turn;
                    }
                    members.push(other);
                } else if turned.get(other) != Some(&turn) {
                    // A strip with a half turn in it has no outside.
                    return false;
                }
            }
        }
        sheets.push(members);
    }
    let corners = |t: &[u32; 3]| -> Option<[V3; 3]> {
        let [a, b, c] = t.map(|c| points.get(c as usize).copied());
        Some([a?, b?, c?])
    };
    // How many triangles a line from `from` along `way` crosses; `None` when it grazes one.
    let crossed = |from: V3, way: V3| -> Option<usize> {
        let mut count = 0;
        for [a, b, c] in triangles.iter().filter_map(corners) {
            let (e1, e2) = (sub(b, a), sub(c, a));
            let p = cross(way, e2);
            let det = dot(e1, p);
            let size = dot(e1, e1).sqrt() * dot(e2, e2).sqrt();
            if det.abs() <= 1e-9 * size {
                continue;
            }
            let s = sub(from, a);
            let u = dot(s, p) / det;
            let q = cross(s, e1);
            let v = dot(way, q) / det;
            let along = dot(e2, q) / det;
            if along <= 0.0 || u < -1e-9 || v < -1e-9 || u + v > 1.0 + 1e-9 {
                continue;
            }
            if u < 1e-9 || v < 1e-9 || u + v > 1.0 - 1e-9 {
                return None;
            }
            count += 1;
        }
        Some(count)
    };
    let mut turn_these: Vec<usize> = Vec::new();
    for members in &sheets {
        // Its largest triangles speak for it.
        let mut largest: Vec<(f64, usize)> = members
            .iter()
            .filter_map(|index| {
                let [a, b, c] = triangles.get(*index).and_then(corners)?;
                let n = cross(sub(b, a), sub(c, a));
                Some((dot(n, n), *index))
            })
            .collect();
        largest.sort_by(|x, y| y.0.total_cmp(&x.0));
        let (mut inwards, mut outwards) = (0, 0);
        for (area, index) in largest.into_iter().take(5) {
            let Some([a, b, c]) = triangles.get(index).and_then(corners) else {
                continue;
            };
            let n = cross(sub(b, a), sub(c, a));
            let length = area.sqrt();
            if length < 1e-9 {
                continue;
            }
            let facing = if turned.get(index) == Some(&true) {
                -1.0
            } else {
                1.0
            };
            let ahead =
                |a: f64, b: f64, c: f64, n: f64| (a + b + c) / 3.0 + n / length * facing * 1e-4;
            let from = [
                ahead(a[0], b[0], c[0], n[0]),
                ahead(a[1], b[1], c[1], n[1]),
                ahead(a[2], b[2], c[2], n[2]),
            ];
            // A point in front of a face that looks outwards is outside: a line from it
            // crosses the surface an even number of times.
            match WAYS.iter().find_map(|way| crossed(from, *way)) {
                Some(count) if count % 2 == 1 => inwards += 1,
                Some(_) => outwards += 1,
                None => {}
            }
        }
        let turn = inwards > outwards;
        turn_these.extend(
            members
                .iter()
                .copied()
                .filter(|index| turned.get(*index).is_some_and(|turned| *turned != turn)),
        );
    }
    for index in &turn_these {
        if let Some(t) = triangles.get_mut(*index) {
            let [a, b, c] = *t;
            *t = [a, c, b];
        }
    }
    !turn_these.is_empty()
}

/// A mesh as its shells: what of it hangs together over the corners its triangles name and
/// is closed, each on its own, and the rest of it as one. A reader hands over an item's
/// shells side by side in one mesh, their corners their own (a surface model of several
/// solids' skins); told apart here, each closed one is a solid whatever it lies against.
fn shells(mesh: &Mesh) -> Vec<Mesh> {
    let mut group: Vec<usize> = (0..mesh.positions.len()).collect();
    let within = |t: &[u32; 3]| t.iter().all(|c| (*c as usize) < mesh.positions.len());
    for t in mesh.triangles.iter().filter(|t| within(t)) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2])] {
            unite(&mut group, a as usize, b as usize);
        }
    }
    let mut pieces: BTreeMap<usize, Vec<[u32; 3]>> = BTreeMap::new();
    for t in mesh.triangles.iter().filter(|t| within(t)) {
        pieces
            .entry(root(&mut group, t[0] as usize))
            .or_default()
            .push(*t);
    }
    if pieces.len() < 2 {
        return vec![mesh.clone()];
    }
    // The triangles with the corners they use, and no others.
    let cut = |triangles: &[[u32; 3]]| {
        let mut new: HashMap<u32, u32> = HashMap::with_capacity(triangles.len());
        let mut out = Mesh::default();
        for t in triangles {
            out.triangles.push(t.map(|c| {
                *new.entry(c).or_insert_with(|| {
                    // `within` let only corners the mesh has through.
                    out.positions
                        .push(mesh.positions.get(c as usize).copied().unwrap_or_default());
                    out.positions.len() as u32 - 1
                })
            }));
        }
        out
    };
    let mut out = Vec::new();
    let mut rest: Vec<[u32; 3]> = Vec::new();
    for piece in pieces.into_values() {
        if closed(&piece) {
            out.push(cut(&piece));
        } else {
            rest.extend(piece);
        }
    }
    if !rest.is_empty() {
        out.push(cut(&rest));
    }
    out
}

/// The parts of a body as one mesh: each put right on its own; solids that touch over whole
/// faces made one solid; what is given twice kept once; and solids that only touch along an
/// edge told apart (see [`apart`]).
pub fn join(parts: &[Mesh]) -> Mesh {
    join_parts(parts, false)
}

/// Fragments of one cut solid joined without retaining their artificial partial interfaces.
/// Independent source solids should use [`join`] instead.
pub fn join_cut_parts(parts: &[Mesh]) -> Mesh {
    join_parts(parts, true)
}

fn join_parts(parts: &[Mesh], cut_parts: bool) -> Mesh {
    let parts: Vec<Mesh> = parts.iter().flat_map(shells).collect();
    let tidied: Vec<(Mesh, bool)> = parts
        .iter()
        .filter(|part| !part.triangles.is_empty())
        .map(tidy)
        .collect();
    let mut joined = Joined::default();
    for (at, (mesh, _)) in tidied.iter().enumerate() {
        joined.add(mesh, at as u32);
    }
    let solid = |part: u32| tidied.get(part as usize).is_some_and(|(_, closed)| *closed);
    // Solids that lost the face between them are one solid.
    let mut one: Vec<usize> = (0..tidied.len()).collect();
    if tidied.len() > 1 {
        // A part given twice is there once.
        let mut own: Vec<Vec<[u32; 3]>> = vec![Vec::new(); tidied.len()];
        for (t, part) in joined.triangles.iter().zip(&joined.part) {
            if let Some(own) = own.get_mut(*part as usize) {
                own.push(sorted(*t));
            }
        }
        let mut known: HashSet<Vec<[u32; 3]>> = HashSet::new();
        let again: Vec<bool> = own
            .into_iter()
            .map(|mut own| {
                own.sort_unstable();
                !known.insert(own)
            })
            .collect();
        let once = |part: &u32| !again.get(*part as usize).copied().unwrap_or(false);
        joined.triangles = joined
            .triangles
            .iter()
            .zip(&joined.part)
            .filter(|(_, part)| once(part))
            .map(|(t, _)| *t)
            .collect();
        joined.part.retain(once);

        let (kept, met) =
            without_doubles(&joined.points, &joined.triangles, &joined.part, |group| {
                // Solids that touch share the face inside their union; open parts that have
                // the same face have it twice. What one part has twice is as that part was put
                // right, and a solid keeps its face whatever lies on it.
                let part_of = |at: &usize| joined.part.get(*at).copied();
                let apart = group
                    .windows(2)
                    .any(|pair| matches!(pair, [a, b] if part_of(a) != part_of(b)));
                let solids = group
                    .iter()
                    .filter(|at| part_of(at).is_some_and(solid))
                    .count();
                match (apart, solids) {
                    (true, 0) => Twice::KeepOne,
                    (true, all) if all == group.len() => Twice::Meet,
                    _ => Twice::Leave,
                }
            });
        for (a, b) in met {
            if let (Some(&a), Some(&b)) = (joined.part.get(a), joined.part.get(b)) {
                unite(&mut one, a as usize, b as usize);
            }
        }
        if kept.len() < joined.triangles.len() {
            joined.triangles = kept
                .iter()
                .filter_map(|at| joined.triangles.get(*at).copied())
                .collect();
            joined.part = kept
                .iter()
                .filter_map(|at| joined.part.get(*at).copied())
                .collect();
        }
        let (mut triangles, mut part) = (
            std::mem::take(&mut joined.triangles),
            std::mem::take(&mut joined.part),
        );
        mend(&joined.points, &mut triangles, &mut part);
        joined.triangles = triangles;
        joined.part = part;
    }
    // A solid stays closed whatever touches it; the open parts may close each other.
    let of: Vec<u32> = (0..tidied.len() as u32)
        .map(|part| {
            if solid(part) {
                root(&mut one, part as usize) as u32
            } else {
                u32::MAX
            }
        })
        .collect();
    let told = |points: &[V3], triangles: &[[u32; 3]], part: &[u32]| {
        apart(points, triangles, |index| {
            part.get(index)
                .and_then(|part| of.get(*part as usize))
                .copied()
                .unwrap_or(u32::MAX)
        })
    };
    let mut made = told(&joined.points, &joined.triangles, &joined.part);
    let mut made_closed = shown_closed(&made);
    if made_closed && !cut_parts {
        return made.outwards();
    }
    // What has no open edge and still is not closed may have faces that look the wrong way.
    if !made_closed {
        let mut turned = joined.triangles.clone();
        if turn_outward(&joined.points, &mut turned) {
            let again = told(&joined.points, &turned, &joined.part);
            if shown_closed(&again) {
                if !cut_parts {
                    return again.outwards();
                }
                made = again;
                made_closed = true;
                joined.triangles = turned;
            }
        }
    }
    // Closed cut fragments can still share partial faces. Contact uses the corner precision,
    // not the looser repair distance that could bridge a real gap between them.
    let tolerance = if made_closed { SAME } else { ON_EDGE };
    let Joined {
        mut points,
        mut triangles,
        mut part,
        ..
    } = joined;
    if flatten(&mut points, &mut triangles, &mut part, tolerance) {
        mend(&points, &mut triangles, &mut part);
        let again = told(&points, &triangles, &part);
        if shown_closed(&again) {
            return again.outwards();
        }
        if turn_outward(&points, &mut triangles) {
            let again = told(&points, &triangles, &part);
            if shown_closed(&again) {
                return again.outwards();
            }
        }
    }
    if made_closed {
        made.outwards()
    } else {
        made
    }
}

/// Whether a mesh is closed as whoever shows it sees it: corners the same when exactly equal,
/// every edge shared by two triangles that run opposite ways along it.
pub fn shown_closed(mesh: &Mesh) -> bool {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::with_capacity(mesh.positions.len());
    let mut ways: HashMap<(u32, u32), (u32, i32)> =
        HashMap::with_capacity(mesh.triangles.len() * 2);
    for t in &mesh.triangles {
        let mut c = [0; 3];
        for (slot, i) in c.iter_mut().zip(t) {
            let Some(p) = mesh.positions.get(*i as usize) else {
                return false;
            };
            let next = ids.len() as u32;
            *slot = *ids.entry(p.map(|x| (x + 0.0).to_bits())).or_insert(next);
        }
        for (a, b) in sides(c) {
            let way = ways.entry(key(a, b)).or_default();
            way.0 += 1;
            way.1 += if a < b { 1 } else { -1 };
        }
    }
    !ways.is_empty() && ways.values().all(|(count, net)| *count == 2 && *net == 0)
}

/// The closed pieces of a closed mesh [`join`] made: what hangs together over corners that
/// are exactly equal. A mesh that is open comes back whole.
pub fn islands(mesh: &Mesh) -> Vec<Mesh> {
    if !shown_closed(mesh) {
        return vec![mesh.clone()];
    }
    let mut ids: HashMap<[u64; 3], usize> = HashMap::with_capacity(mesh.positions.len());
    let corner: Vec<usize> = mesh
        .positions
        .iter()
        .map(|p| {
            let next = ids.len();
            *ids.entry(p.map(|x| (x + 0.0).to_bits())).or_insert(next)
        })
        .collect();
    let mut group: Vec<usize> = (0..ids.len()).collect();
    let of = |i: u32| corner.get(i as usize).copied().unwrap_or(0);
    for t in &mesh.triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2])] {
            unite(&mut group, of(a), of(b));
        }
    }
    let mut pieces: BTreeMap<usize, Mesh> = BTreeMap::new();
    for t in &mesh.triangles {
        let piece = pieces.entry(root(&mut group, of(t[0]))).or_default();
        let corners: Vec<V3> = t
            .iter()
            .filter_map(|i| mesh.positions.get(*i as usize).copied())
            .collect();
        if corners.len() == 3 {
            piece.push_face(&corners, &[[0, 1, 2]]);
        }
    }
    pieces
        .into_values()
        .map(|piece| exactly_welded(&piece))
        .collect()
}

/// Assign inward shells of a closed boundary to the smallest enclosing outward shell.
/// A separate inside-out solid is not a void. Material boundaries have disjoint shells;
/// once their extents fit, a point on the inner shell determines which side it lies on:
/// the outward shell owns it when it winds round that point (a winding number above one
/// half). A shell with no corners is no cavity.
///
/// Refuses ([`Refusal::Invalid`]) when an outward shell that is weighed as an owner has a
/// triangle naming a corner it does not have, or a corner that is not finite.
pub fn cavity_owners(shells: &[Mesh]) -> Result<Vec<Option<usize>>, Refusal> {
    let mut owners = vec![None; shells.len()];
    if shells.len() < 2 {
        return Ok(owners);
    }
    let volumes: Vec<f64> = shells.iter().map(Mesh::volume_mm3).collect();
    if !volumes.iter().any(|v| *v < 0.0) {
        return Ok(owners);
    }
    let bounds: Vec<Option<Bounds>> = shells
        .iter()
        .map(|shell| {
            bounds_of(
                shell
                    .triangles
                    .iter()
                    .flatten()
                    .filter_map(|&i| shell.positions.get(i as usize).copied()),
            )
        })
        .collect();
    // The outward shells, smallest first.
    let mut positive: Vec<(f64, usize)> = volumes
        .iter()
        .enumerate()
        .filter(|(_, v)| **v > 0.0)
        .map(|(i, v)| (*v, i))
        .collect();
    positive.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut solids: Vec<Option<Vec<[Vec3; 3]>>> = vec![None; shells.len()];
    let holes = volumes
        .iter()
        .enumerate()
        .zip(owners.iter_mut())
        .filter(|((_, v), _)| **v < 0.0);
    for ((hole, &volume), owner) in holes {
        let (Some(Some((a, b))), Some(corner)) = (
            bounds.get(hole),
            shells.get(hole).and_then(|shell| {
                shell
                    .triangles
                    .first()
                    .and_then(|t| shell.positions.get(t[0] as usize))
            }),
        ) else {
            continue;
        };
        for &(size, i) in &positive {
            let (Some(Some((lo, hi))), Some(shell), Some(solid)) =
                (bounds.get(i), shells.get(i), solids.get_mut(i))
            else {
                continue;
            };
            let fits = lo
                .iter()
                .zip(hi)
                .zip(a.iter().zip(b))
                .all(|((lo, hi), (a, b))| lo <= a && b <= hi);
            if size <= -volume || !fits {
                continue;
            }
            if solid.is_none() {
                *solid = Some(solid_triangles(shell)?);
            }
            let triangles = solid.as_deref().unwrap_or_default();
            if winding_number(triangles.iter().copied(), Vec3::from(*corner)).abs() > 0.5 {
                *owner = Some(i);
                break;
            }
        }
    }
    Ok(owners)
}

/// A shell's triangles by their corners, refused when one names a corner the shell does not
/// have or a corner is not finite.
fn solid_triangles(shell: &Mesh) -> Result<Vec<[Vec3; 3]>, Refusal> {
    shell
        .triangles
        .iter()
        .map(|t| {
            let [Some(a), Some(b), Some(c)] = t.map(|i| shell.positions.get(i as usize).copied())
            else {
                return Err(Refusal::Invalid);
            };
            if ![a, b, c].iter().flatten().all(|x| x.is_finite()) {
                return Err(Refusal::Invalid);
            }
            Ok([a, b, c].map(Vec3::from))
        })
        .collect()
}

/// A closed boundary that looks out of the material it bounds. The mesh is welded and taken
/// apart into its shells ([`islands`]); when some inside-out shell is a cavity of another
/// ([`cavity_owners`]), every shell stays as it is but a separate inside-out solid, which is
/// turned. Otherwise every sheet is oriented as [`difference::orient`] does it.
///
/// Refuses a mesh with corners that are not finite or triangles naming corners it does not
/// have.
pub fn outward(mesh: &Mesh) -> Result<Mesh, Refusal> {
    let mut mesh = mesh.clone();
    mesh.weld()?;
    let shells = islands(&mesh);
    let owners = cavity_owners(&shells)?;
    if owners.iter().any(Option::is_some) {
        let mut boundary = Mesh::default();
        for (mut shell, owner) in shells.into_iter().zip(owners) {
            if owner.is_none() && shell.volume_mm3() < 0.0 {
                shell.turn_inside_out();
            }
            boundary.append(&shell);
        }
        return Ok(boundary);
    }
    difference::orient(&mesh.positions, &mut mesh.triangles)?;
    Ok(mesh)
}

/// The solids of a closed mesh [`join`] made, each a mesh of its own: its closed pieces, those
/// that lie against each other over a face taken together (a wall cut into the blocks round
/// its window is one solid; the two halves a doorway leaves are two). A mesh that is open, or
/// that has a sheet of no volume among its pieces, comes back whole.
/// Refuses with [`Refusal::Limit`] when contact cannot be established within the pair budget.
pub fn solids(mesh: &Mesh) -> Result<Vec<Mesh>, Refusal> {
    let pieces = islands(mesh);
    if pieces.len() < 2 || pieces.iter().any(|piece| piece.volume_mm3().abs() < 1e-6) {
        return Ok(vec![mesh.clone()]);
    }
    let faces: Vec<Vec<Flat>> = pieces.iter().map(flats).collect();
    let boxes: Vec<Option<Bounds>> = pieces.iter().map(Mesh::bounds).collect();
    let mut group: Vec<usize> = (0..pieces.len()).collect();
    let mut remaining = MOST_PAIRS;
    for (first, (first_box, first_faces)) in boxes.iter().zip(&faces).enumerate() {
        for (second, (second_box, second_faces)) in
            boxes.iter().zip(&faces).enumerate().skip(first + 1)
        {
            let near = match (first_box, second_box) {
                (Some(first_box), Some(second_box)) => near(*first_box, *second_box),
                _ => false,
            };
            if near
                && root(&mut group, first) != root(&mut group, second)
                && lie_against(first_faces, second_faces, &mut remaining)?
            {
                unite(&mut group, first, second);
            }
        }
    }
    let mut solids: BTreeMap<usize, Mesh> = BTreeMap::new();
    for (at, piece) in pieces.iter().enumerate() {
        solids
            .entry(root(&mut group, at))
            .or_default()
            .append(piece);
    }
    Ok(solids.into_values().collect())
}

/// Whether two boxes come within [`ON_EDGE`] of each other on every axis.
fn near((low, high): Bounds, (l, h): Bounds) -> bool {
    low.into_iter()
        .zip(high)
        .zip(l.into_iter().zip(h))
        .all(|((low, high), (l, h))| low <= h + ON_EDGE && l <= high + ON_EDGE)
}

/// A triangle as it lies in its plane: the plane's unit normal and distance from the origin,
/// and its corners.
struct Flat {
    normal: V3,
    level: f64,
    corners: [V3; 3],
}

fn flats(mesh: &Mesh) -> Vec<Flat> {
    let mut faces: Vec<_> = mesh
        .triangles
        .iter()
        .filter_map(|t| {
            let corners = [
                *mesh.positions.get(t[0] as usize)?,
                *mesh.positions.get(t[1] as usize)?,
                *mesh.positions.get(t[2] as usize)?,
            ];
            let n = cross(sub(corners[1], corners[0]), sub(corners[2], corners[0]));
            let length = dot(n, n).sqrt();
            let normal = (length > 1e-9).then(|| n.map(|x| x / length))?;
            Some(Flat {
                normal,
                level: dot(normal, corners[0]),
                corners,
            })
        })
        .collect();
    faces.sort_by(|a, b| a.level.total_cmp(&b.level));
    faces
}

/// Most candidate pairs examined while grouping a boundary's shells.
const MOST_PAIRS: usize = 4_000_000;

/// Whether two closed pieces lie against each other over some area: a triangle of each in
/// one plane, facing opposite ways, that overlap.
fn lie_against(first: &[Flat], second: &[Flat], remaining: &mut usize) -> Result<bool, Refusal> {
    for a in first {
        // The two coordinates the plane is seen in most squarely.
        let drop = (0..3)
            .zip(a.normal)
            .max_by(|(_, x), (_, y)| x.abs().total_cmp(&y.abs()))
            .map_or(2, |(at, _)| at);
        let seen = |p: V3| match drop {
            0 => [p[1], p[2]],
            1 => [p[2], p[0]],
            _ => [p[0], p[1]],
        };
        let mine = a.corners.map(seen);
        let start = second.partition_point(|b| b.level < -a.level - ON_EDGE);
        for b in second
            .get(start..)
            .ok_or(Refusal::Invalid)?
            .iter()
            .take_while(|b| b.level <= -a.level + ON_EDGE)
        {
            *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
            if dot(a.normal, b.normal) < -1.0 + 1e-9
                && (a.level + b.level).abs() < ON_EDGE
                && overlap(&mine, &b.corners.map(seen))
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether two triangles in a plane overlap over some area: no edge of either has them on
/// opposite sides of it.
fn overlap(first: &[[f64; 2]; 3], second: &[[f64; 2]; 3]) -> bool {
    let apart = |of: &[[f64; 2]; 3]| {
        let [p, q, r] = *of;
        [(p, q), (q, r), (r, p)].into_iter().any(|(from, to)| {
            let across = [to[1] - from[1], from[0] - to[0]];
            let length = det::hypot(across[0], across[1]);
            if length < 1e-12 {
                return false;
            }
            let along = |p: &[f64; 2]| (p[0] * across[0] + p[1] * across[1]) / length;
            let span = |t: &[[f64; 2]; 3]| {
                t.iter()
                    .map(along)
                    .fold((f64::MAX, f64::MIN), |(low, high), x| {
                        (low.min(x), high.max(x))
                    })
            };
            let ((low, high), (l, h)) = (span(first), span(second));
            high.min(h) - low.max(l) <= SAME
        })
    };
    !apart(first) && !apart(second)
}

/// The mesh with corners that are exactly equal made one.
fn exactly_welded(mesh: &Mesh) -> Mesh {
    let mut ids: HashMap<[u64; 3], u32> = HashMap::with_capacity(mesh.positions.len());
    let mut out = Mesh::default();
    for t in &mesh.triangles {
        let mut corners = [0; 3];
        for (slot, i) in corners.iter_mut().zip(t) {
            let Some(p) = mesh.positions.get(*i as usize).copied() else {
                return mesh.clone();
            };
            *slot = *ids
                .entry(p.map(|x| (x + 0.0).to_bits()))
                .or_insert_with(|| {
                    out.positions.push(p);
                    out.positions.len() as u32 - 1
                });
        }
        out.triangles.push(corners);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::faceted_exchange::geometry::{Placement, ProfileExtrusion};

    #[test]
    fn reversed_duplicate_solids_are_kept_once() {
        let first = block(0., 0., 0., [10., 10., 10.]);
        let mut reverse = first.clone();
        reverse.turn_inside_out();
        let joined = join(&[first, reverse]);
        assert!(shown_closed(&joined));
        assert!((joined.volume_mm3() - 1000.).abs() < 1e-9);
    }

    #[test]
    fn open_edge_welding_does_not_erase_a_narrow_sheet() {
        let pane = Mesh::new(
            vec![[0., 0., 0.], [10., 0., 0.], [10., 0.01, 0.], [0., 0.01, 0.]],
            vec![[0, 1, 2], [0, 2, 3]],
        );
        let joined = join(&[pane]);
        assert_eq!(joined.triangles.len(), 2);
        assert!((joined.area_mm2() - 0.1).abs() < 1e-12);
        assert!(!shown_closed(&joined));
    }

    #[test]
    fn paired_open_edges_still_close_a_single_precision_seam() {
        let box_mesh = block(0., 0., 0., [100., 100., 100.]);
        let mut cracked = Mesh::default();
        for t in &box_mesh.triangles {
            let mut points = t.map(|i| box_mesh.positions[i as usize]);
            if points.iter().all(|p| p[2] == 100.) {
                for p in &mut points {
                    p[2] += 0.005;
                }
            }
            cracked.push_face(&points, &[[0, 1, 2]]);
        }
        assert!(!shown_closed(&cracked));
        let joined = join(&[cracked]);
        assert!(shown_closed(&joined));
        assert_eq!(joined.triangles.len(), 12);
    }

    #[test]
    fn an_open_seam_splits_the_shared_edge_of_touching_solids() {
        let mesh = Mesh::new(
            vec![
                [0., 0., 0.],
                [10., 0., 0.],
                [0., 10., 0.],
                [0., 0., 10.],
                [-10., 0., 0.],
                [0., -10., 0.],
                [0., 0., 4.],
            ],
            vec![
                [0, 2, 1],
                [0, 1, 3],
                [0, 3, 2],
                [1, 2, 3],
                [0, 5, 4],
                [0, 4, 6],
                [6, 4, 3],
                [0, 3, 5],
                [4, 5, 3],
            ],
        );
        let joined = join(&[mesh]);
        assert!(shown_closed(&joined));
        assert_eq!(islands(&joined).len(), 2);
        assert!((joined.volume_mm3() - 1000. / 3.).abs() < 1e-9);
        assert!((joined.area_mm2() - (300. + 100. * 3_f64.sqrt())).abs() < 1e-9);
    }

    #[test]
    fn contact_budget_exhaustion_is_not_a_contact() {
        let first = flats(&block(0., 0., 0., [10., 10., 10.]));
        let second = flats(&block(10., 0., 0., [10., 10., 10.]));
        assert_eq!(lie_against(&first, &second, &mut 0), Err(Refusal::Limit));
        assert_eq!(lie_against(&first, &second, &mut 100), Ok(true));
    }

    #[test]
    fn many_overlapping_facets_do_not_need_a_pair_table() {
        let mut points = Vec::new();
        let mut triangles = Vec::new();
        for i in 0..20_000 {
            let side = 1000. - f64::from(i) * 0.01;
            let base = points.len() as u32;
            points.extend([[0., 0., 0.], [side, 0., 0.], [0., side, 0.]]);
            triangles.push([base, base + 1, base + 2]);
        }
        let mut part = vec![0; triangles.len()];
        assert!(flatten(&mut points, &mut triangles, &mut part, ON_EDGE));
        assert_eq!(triangles.len(), 1);
        assert_eq!(part.len(), 1);
        assert_eq!(Mesh::new(points, triangles).area_mm2(), 500_000.);
    }

    #[test]
    fn competing_triangle_fillers_leave_the_boundary_open() {
        let mut triangles = vec![[1, 0, 4], [2, 1, 5], [0, 2, 6], [3, 1, 7], [0, 3, 8]];
        let before = triangles.clone();
        assert!(!fill_triangles(&mut triangles));
        assert_eq!(triangles, before);
    }

    #[test]
    fn separating_corner_groups_at_the_largest_coordinate_terminates() {
        let points = [
            [f64::MAX, 0., 0.],
            [f64::MAX, 1., 0.],
            [f64::MAX, 0., 1.],
            [f64::MAX, -1., 0.],
            [f64::MAX, 0., -1.],
            [f64::MAX, 2., 2.],
            [f64::MAX, 3., 2.],
        ];
        let separated = apart(&points, &[[0, 1, 2], [0, 3, 4], [0, 5, 6]], |i| i as u32);
        assert_eq!(separated.triangles.len(), 3);
        assert!(separated.positions.iter().flatten().all(|x| x.is_finite()));
        assert_eq!(
            separated
                .positions
                .iter()
                .map(|p| p.map(f64::to_bits))
                .collect::<HashSet<_>>()
                .len(),
            9
        );
    }

    #[test]
    fn dense_nested_shells_are_not_contacting_solids() {
        let subdivide = |mut mesh: Mesh, steps: usize| {
            for _ in 0..steps {
                let faces = std::mem::take(&mut mesh.triangles);
                for [a, b, c] in faces {
                    let middle = [a, b, c]
                        .map(|i| Vec3::from(mesh.positions[i as usize]))
                        .into_iter()
                        .fold(Vec3::ZERO, |sum, p| sum + p)
                        / 3.;
                    let at = mesh.positions.len() as u32;
                    mesh.positions.push(middle.to_array());
                    mesh.triangles.extend([[a, b, at], [b, c, at], [c, a, at]]);
                }
            }
            mesh
        };
        let mut mesh = subdivide(block(0., 0., 0., [10., 10., 10.]), 5);
        mesh.append(&subdivide(block(2., 2., 2., [2., 2., 2.]), 5));
        assert!(shown_closed(&mesh));
        let separate = solids(&mesh).unwrap();
        assert_eq!(separate.len(), 2);
        assert!(separate.iter().all(shown_closed));

        let mut mesh = subdivide(block(0., 0., 0., [10., 10., 10.]), 6);
        mesh.append(&subdivide(block(2., 2., 0., [2., 2., 2.]), 6));
        assert!(shown_closed(&mesh));
        assert_eq!(solids(&mesh), Err(Refusal::Limit));
    }

    fn block(x: f64, y: f64, z: f64, size: [f64; 3]) -> Mesh {
        ProfileExtrusion {
            profile: &[
                [0.0, 0.0],
                [size[0], 0.0],
                [size[0], size[1]],
                [0.0, size[1]],
            ],
            holes: &[],
            analytic_rings: &[],
            depth_mm: size[2],
            direction: [0.0, 0.0, 1.0],
            placement: &Placement {
                origin: [x, y, z],
                ..Placement::default()
            },
        }
        .to_mesh()
        .unwrap()
    }

    #[test]
    fn only_cut_parts_lose_their_partial_contact_faces() {
        let parts = [
            block(0., 0., 0., [10., 10., 10.]),
            block(10., 2., 2., [5., 6., 6.]),
        ];
        let source = join(&parts);
        assert!(shown_closed(&source));
        assert_eq!(islands(&source).len(), 2);
        assert!((source.area_mm2() - 792.).abs() < 1e-9);
        let joined = join_cut_parts(&parts);
        assert!(shown_closed(&joined));
        assert_eq!(islands(&joined).len(), 1);
        assert!((joined.volume_mm3() - 1180.).abs() < 1e-9);
        assert!((joined.area_mm2() - 720.).abs() < 1e-9);

        let mut hollow = parts[0].clone();
        let mut void = block(2., 2., 2., [6., 6., 6.]);
        void.turn_inside_out();
        hollow.append(&void);
        let joined = join_cut_parts(&[hollow, parts[1].clone()]);
        assert!(shown_closed(&joined));
        assert_eq!(islands(&joined).len(), 2);
        assert!((joined.volume_mm3() - 964.).abs() < 1e-9);
        assert!((joined.area_mm2() - 936.).abs() < 1e-9);
    }

    #[test]
    fn closed_solids_with_a_resolved_gap_keep_their_faces() {
        let joined = join_cut_parts(&[
            block(0., 0., 0., [10., 10., 10.]),
            block(10. + ON_EDGE / 4., 2., 2., [5., 6., 6.]),
        ]);
        assert!(shown_closed(&joined));
        assert_eq!(islands(&joined).len(), 2);
        assert!((joined.volume_mm3() - 1180.).abs() < 1e-9);
        assert!((joined.area_mm2() - 792.).abs() < 1e-9);
    }

    #[test]
    fn solids_that_touch_over_a_whole_face_become_one_solid() {
        let parts = [
            block(0.0, 0.0, 0.0, [100.0, 100.0, 100.0]),
            block(100.0, 0.0, 0.0, [50.0, 100.0, 100.0]),
        ];
        // Side by side as they come, the face between them is there twice.
        let mut side_by_side = parts[0].clone();
        side_by_side.push_face(&parts[1].positions, &parts[1].triangles);
        assert!(!shown_closed(&side_by_side));

        let joined = join(&parts);
        assert!(shown_closed(&joined));
        assert_eq!(joined.triangles.len(), 24 - 4);
        assert!(
            (joined.volume_mm3() - 1.5e6).abs() < 1e-3,
            "{}",
            joined.volume_mm3()
        );
    }

    #[test]
    fn a_surface_given_with_both_sides_keeps_one() {
        let mut pane = Mesh::default();
        let corners = [
            [0.0, 0.0, 0.0],
            [1000.0, 0.0, 0.0],
            [1000.0, 0.0, 1500.0],
            [0.0, 0.0, 1500.0],
        ];
        pane.push_face(&corners, &[[0, 1, 2], [0, 2, 3]]);
        pane.push_face(&corners, &[[0, 2, 1], [0, 3, 2]]);
        let joined = join(&[pane]);
        assert_eq!((joined.triangles.len(), joined.positions.len()), (2, 4));
        // And a closed box given twice is that box once, not nothing.
        let twice = join(&[
            block(0.0, 0.0, 0.0, [10.0, 10.0, 10.0]),
            block(0.0, 0.0, 0.0, [10.0, 10.0, 10.0]),
        ]);
        assert!(shown_closed(&twice));
        assert!((twice.volume_mm3() - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn faces_that_meet_part_way_along_an_edge_share_whole_edges() {
        // A box whose top is two rectangles, while the sides run the whole length: the
        // sides' top edges meet the rectangles' corners half way.
        let mut mesh = Mesh::default();
        let p = |x: f64, y: f64, z: f64| [x, y, z];
        let quad = |mesh: &mut Mesh, a: V3, b: V3, c: V3, d: V3| {
            mesh.push_face(&[a, b, c, d], &[[0, 1, 2], [0, 2, 3]]);
        };
        quad(
            &mut mesh,
            p(0., 0., 0.),
            p(0., 10., 0.),
            p(20., 10., 0.),
            p(20., 0., 0.),
        );
        quad(
            &mut mesh,
            p(0., 0., 5.),
            p(10., 0., 5.),
            p(10., 10., 5.),
            p(0., 10., 5.),
        );
        quad(
            &mut mesh,
            p(10., 0., 5.),
            p(20., 0., 5.),
            p(20., 10., 5.),
            p(10., 10., 5.),
        );
        quad(
            &mut mesh,
            p(0., 0., 0.),
            p(20., 0., 0.),
            p(20., 0., 5.),
            p(0., 0., 5.),
        );
        quad(
            &mut mesh,
            p(20., 10., 0.),
            p(0., 10., 0.),
            p(0., 10., 5.),
            p(20., 10., 5.),
        );
        quad(
            &mut mesh,
            p(0., 10., 0.),
            p(0., 0., 0.),
            p(0., 0., 5.),
            p(0., 10., 5.),
        );
        quad(
            &mut mesh,
            p(20., 0., 0.),
            p(20., 10., 0.),
            p(20., 10., 5.),
            p(20., 0., 5.),
        );
        mesh.weld().expect("valid mesh");
        assert!(!shown_closed(&mesh));
        let joined = join(&[mesh]);
        assert!(shown_closed(&joined), "{joined:?}");
        assert!(
            (joined.volume_mm3() - 1000.0).abs() < 1e-6,
            "{}",
            joined.volume_mm3()
        );
    }

    #[test]
    fn solids_that_touch_along_an_edge_stay_two_solids_in_one_mesh() {
        // Two boxes corner to corner, sharing the edge at x = 100, y = 100.
        let parts = [
            block(0.0, 0.0, 0.0, [100.0, 100.0, 100.0]),
            block(100.0, 100.0, 0.0, [100.0, 100.0, 100.0]),
        ];
        let mut side_by_side = parts[0].clone();
        side_by_side.push_face(&parts[1].positions, &parts[1].triangles);
        assert!(!shown_closed(&side_by_side));

        let joined = join(&parts);
        assert!(shown_closed(&joined));
        assert_eq!((joined.triangles.len(), joined.positions.len()), (24, 16));
        assert!(
            (joined.volume_mm3() - 2e6).abs() < 1e-3,
            "{}",
            joined.volume_mm3()
        );
        // The corners told apart are where they were, to all but the last bit.
        let far = joined
            .positions
            .iter()
            .map(|p| p.iter().map(|c| (c - c.round()).abs()).fold(0.0, f64::max))
            .fold(0.0, f64::max);
        assert!(far < 1e-9, "{far}");
        // One shell given as both boxes comes apart the same way.
        assert!(shown_closed(&join(&[side_by_side])));
        // And each is a solid of its own for whoever wants them apart.
        let apart = solids(&joined).unwrap();
        assert_eq!(apart.len(), 2);
        assert!(apart.iter().all(|one| shown_closed(one)
            && (one.volume_mm3() - 1e6).abs() < 1e-3
            && one.positions.len() == 8));
        // A box alone is one, and an open sheet is no solids to take apart.
        assert_eq!(solids(&parts[0]).unwrap().len(), 1);
    }

    #[test]
    fn blocks_that_lie_against_each_other_are_one_solid_and_a_block_apart_is_another() {
        // As a wall comes cut round a window: a block, a narrower one standing on part of
        // its top; and a third that touches neither.
        let parts = [
            block(0.0, 0.0, 0.0, [100.0, 100.0, 100.0]),
            block(0.0, 0.0, 100.0, [50.0, 100.0, 100.0]),
            block(300.0, 0.0, 0.0, [100.0, 100.0, 100.0]),
        ];
        let joined = join(&parts);
        assert!(shown_closed(&joined));
        assert_eq!(islands(&joined).len(), 3);
        let mut apart = solids(&joined).unwrap();
        apart.sort_by(|a, b| a.volume_mm3().total_cmp(&b.volume_mm3()));
        assert_eq!(apart.len(), 2);
        assert!(
            (apart[0].volume_mm3() - 1e6).abs() < 1e-3
                && (apart[1].volume_mm3() - 1.5e6).abs() < 1e-3
        );
        assert!(apart.iter().all(shown_closed));
    }

    #[test]
    fn a_solid_that_touches_itself_along_an_edge_is_closed() {
        // A square ring of four blocks, the last a step short, so that the first and the last
        // meet along one edge only: one solid, with four faces at that edge.
        let parts = [
            block(0.0, 0.0, 0.0, [100.0, 100.0, 100.0]),
            block(100.0, 0.0, 0.0, [100.0, 100.0, 100.0]),
            block(100.0, 100.0, 0.0, [100.0, 100.0, 100.0]),
            block(0.0, 100.0, 0.0, [100.0, 100.0, 100.0]),
        ];
        let mut shell = Mesh::default();
        for part in &parts[..3] {
            shell.push_face(&part.positions, &part.triangles);
        }
        let three = join(std::slice::from_ref(&shell));
        assert!(shown_closed(&three));
        assert!(
            (three.volume_mm3() - 3e6).abs() < 1e-3,
            "{}",
            three.volume_mm3()
        );
        // All four meet along the edge in the middle, two and two across it.
        let four = join(&parts);
        assert!(shown_closed(&four));
        assert!(
            (four.volume_mm3() - 4e6).abs() < 1e-3,
            "{}",
            four.volume_mm3()
        );
    }

    #[test]
    fn a_fin_of_no_area_on_an_edge_leaves_the_solid_closed() {
        // A box, and on one of its edges a triangle with its third corner on that edge,
        // there both ways round: what a face with a vertex on a straight run leaves.
        let mut shell = block(0.0, 0.0, 0.0, [100.0, 100.0, 100.0]);
        let fin = [[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [40.0, 0.0, 0.0]];
        shell.push_face(&fin, &[[0, 1, 2], [1, 0, 2]]);
        let joined = join(&[shell.clone()]);
        assert!(shown_closed(&joined));
        assert!(
            (joined.volume_mm3() - 1e6).abs() < 1e-3,
            "{}",
            joined.volume_mm3()
        );
        // The same beside another solid.
        let joined = join(&[shell, block(300.0, 0.0, 0.0, [10.0, 10.0, 10.0])]);
        assert!(shown_closed(&joined));
    }

    #[test]
    fn corners_a_hair_apart_are_one_whichever_side_of_a_grid_line_they_fall() {
        // Two boxes face to face, the second written with its numbers a few tenths of a
        // micrometre off, at a place where rounding to the micrometre parts them.
        let first = block(0.0, 0.0, 0.0, [100.0004, 100.0, 100.0]);
        let mut second = block(100.0, 0.0, 0.0, [50.0, 100.0, 100.0]);
        for p in &mut second.positions {
            if p[0] < 101.0 {
                p[0] = 100.0006;
            }
        }
        let joined = join(&[first, second]);
        assert!(shown_closed(&joined));
        assert_eq!(joined.triangles.len(), 24 - 4);
    }

    #[test]
    fn a_shell_with_one_facet_left_out_is_closed_with_it() {
        let mut shell = block(0.0, 0.0, 0.0, [100.0, 100.0, 100.0]);
        shell.triangles.pop();
        assert!(!shown_closed(&shell));
        let joined = join(&[shell]);
        assert!(shown_closed(&joined));
        assert!(
            (joined.volume_mm3() - 1e6).abs() < 1e-3,
            "{}",
            joined.volume_mm3()
        );
    }

    #[test]
    fn a_surface_whose_faces_look_either_way_is_closed_once_each_looks_outwards() {
        // A box with one of its faces written the other way round, as a surface model's
        // faces may be; and one written inside out altogether.
        let mut one_wrong = block(0.0, 0.0, 0.0, [100.0, 100.0, 100.0]);
        for t in one_wrong.triangles.iter_mut().take(2) {
            t.swap(1, 2);
        }
        let mut inside_out = block(0.0, 0.0, 0.0, [100.0, 100.0, 100.0]);
        inside_out.triangles.iter_mut().for_each(|t| t.swap(1, 2));
        for surface in [one_wrong, inside_out] {
            assert!(!shown_closed(&surface) || surface.volume_mm3() < 0.0);
            let joined = join(&[surface]);
            assert!(shown_closed(&joined));
            assert!(
                (joined.volume_mm3() - 1e6).abs() < 1e-3,
                "{}",
                joined.volume_mm3()
            );
        }
    }

    #[test]
    fn faces_that_lie_on_each_other_in_part_lose_what_they_share() {
        let area = |points: &[V3], triangles: &[[u32; 3]]| -> f64 {
            triangles
                .iter()
                .map(|t| t.map(|i| points[i as usize]))
                .map(|[a, b, c]| {
                    ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0
                })
                .sum()
        };
        // A square of two triangles looking up, and inside it a smaller one looking down:
        // a face a cut left lying on the one it was cut from.
        let square = [
            [0.0, 0.0, 5.0],
            [100.0, 0.0, 5.0],
            [100.0, 100.0, 5.0],
            [0.0, 100.0, 5.0],
        ];
        let small = [
            [20.0, 20.0, 5.0],
            [60.0, 20.0, 5.0],
            [60.0, 70.0, 5.0],
            [20.0, 70.0, 5.0],
        ];
        let mut points: Vec<V3> = square.iter().chain(&small).copied().collect();
        let mut triangles = vec![[0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6]];
        let mut part = vec![0; 4];
        assert!(flatten(&mut points, &mut triangles, &mut part, ON_EDGE));
        // What is left is the square less the small one, all looking up.
        assert!(
            (area(&points, &triangles) - (10_000.0 - 2_000.0)).abs() < 1e-6,
            "{}",
            area(&points, &triangles)
        );
        assert!(triangles
            .iter()
            .all(|t| area(&points, std::slice::from_ref(t)) > 0.0));
        assert_eq!(part.len(), triangles.len());

        // Looking the same way, the later gives way: the square is there once.
        let mut points: Vec<V3> = square.iter().chain(&small).copied().collect();
        let mut triangles = vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]];
        let mut part = vec![0; 4];
        assert!(flatten(&mut points, &mut triangles, &mut part, ON_EDGE));
        assert!(
            (area(&points, &triangles) - 10_000.0).abs() < 1e-6,
            "{}",
            area(&points, &triangles)
        );
        // And faces that only meet along an edge are left alone.
        let mut triangles = vec![[0, 1, 2], [0, 2, 3]];
        assert!(!flatten(
            &mut points,
            &mut triangles,
            &mut vec![0; 2],
            ON_EDGE
        ));
    }

    #[test]
    fn what_is_open_in_the_file_stays_as_it_is() {
        let mut open = block(0.0, 0.0, 0.0, [10.0, 10.0, 10.0]);
        open.triangles.truncate(10);
        let joined = join(&[open.clone()]);
        assert_eq!(joined.triangles.len(), 10);
        assert!(!shown_closed(&joined));
        assert!(join(&[]).triangles.is_empty() && join(&[Mesh::default()]).triangles.is_empty());
    }

    #[test]
    fn a_cavity_belongs_to_the_solid_that_winds_round_it() {
        // An L-shaped solid: a cavity in its material is its own; one in the notch of the L
        // lies within its box but outside it, and a separate inside-out box is no cavity.
        let host = ProfileExtrusion {
            profile: &[
                [0.0, 0.0],
                [100.0, 0.0],
                [100.0, 40.0],
                [40.0, 40.0],
                [40.0, 100.0],
                [0.0, 100.0],
            ],
            holes: &[],
            analytic_rings: &[],
            depth_mm: 100.0,
            direction: [0.0, 0.0, 1.0],
            placement: &Placement::default(),
        }
        .to_mesh()
        .unwrap();
        let inside_out = |mut mesh: Mesh| {
            mesh.turn_inside_out();
            mesh
        };
        let cavity = inside_out(block(5.0, 5.0, 5.0, [10.0, 10.0, 10.0]));
        let in_notch = inside_out(block(60.0, 60.0, 20.0, [20.0, 20.0, 20.0]));
        let away = inside_out(block(300.0, 0.0, 0.0, [10.0, 10.0, 10.0]));
        let shells = [host.clone(), cavity.clone(), in_notch, away.clone()];
        assert_eq!(cavity_owners(&shells), Ok(vec![None, Some(0), None, None]));
        for unused in [[60., 60., 20.], [1e100; 3]] {
            let mut with_unused = cavity.clone();
            with_unused.positions.insert(0, unused);
            for t in &mut with_unused.triangles {
                *t = t.map(|i| i + 1);
            }
            assert_eq!(
                cavity_owners(&[host.clone(), with_unused]),
                Ok(vec![None, Some(0)])
            );
        }
        // An owner that names a corner it does not have is refused.
        let mut broken = host.clone();
        broken.triangles.push([0, 1, 999]);
        assert_eq!(
            cavity_owners(&[broken, cavity.clone()]),
            Err(Refusal::Invalid)
        );
        // Outward keeps the cavity looking into the solid and turns the separate box.
        let mut all = host;
        all.append(&cavity);
        all.append(&away);
        let outward = outward(&all).unwrap();
        let expected = (100.0 * 40.0 + 40.0 * 60.0) * 100.0 - 1000.0 + 1000.0;
        assert!(
            (outward.volume_mm3() - expected).abs() < 1e-6,
            "{}",
            outward.volume_mm3()
        );
        assert_eq!(islands(&outward).len(), 3);
    }
}
