//! The holes of an indexed triangle mesh and flat fills over them: the loops of its open edges,
//! how far each is from flat, and the triangles that close one over its own corners. No point is
//! added or moved. The planar triangulation comes from the caller.
//!
//! Deviations: no upstream counterpart. No recursion.

use crate::Aabb3;
use crate::prelude::*;
use crate::ring::{Ring, around};
use cad_values::Vec3;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Why open edges that hang together are no hole that can be closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RimFault {
    /// More than two of them meet at a corner.
    Branched,
    /// Triangles along them face opposite ways.
    Wound,
}

/// Open edges that hang together.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    /// The corners in the order a fill's triangles run along them, against the triangles there;
    /// in no useful order with a `fault`.
    pub rim: Vec<u32>,
    /// How many open edges there are.
    pub edges: usize,
    /// The middle of the box round the rim.
    pub center: Vec3,
    /// The diagonal of that box.
    pub size: f64,
    /// Why it can't be closed whatever its shape.
    pub fault: Option<RimFault>,
}

/// The plane a rim lies in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RimPlane {
    /// The mean of the rim's corners.
    pub origin: Vec3,
    /// The unit normal the rim turns about.
    pub normal: Vec3,
    /// The distance of the farthest corner from the plane.
    pub off: f64,
}

/// Why a hole gets no flat fill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoFill {
    /// The rim is no single loop.
    Rim(RimFault),
    /// The rim encloses no area: a crack, or corners in one line.
    NoArea,
    /// The rim is this far from flat, more than the tolerance.
    Off(f64),
    /// Triangles of the mesh lie in the hole, or pass through it.
    InTheWay,
    /// Seen along its normal, the rim touches or crosses itself.
    Crossed,
}

/// The triangles that close a hole, over the corners of its rim.
#[derive(Clone, Debug, PartialEq)]
pub struct FlatFill {
    /// Corners of the mesh, wound as the triangles round the hole are.
    pub facets: Vec<[u32; 3]>,
    /// Their area.
    pub area: f64,
    /// How far the rim is from flat.
    pub off: f64,
}

/// A planar triangulation of outlines, a counter-clockwise one and those of the islands in it: the
/// points used, the outlines' own first and in order, and counter-clockwise triangles over them.
pub type Triangulated = (Vec<[f64; 2]>, Vec<[u32; 3]>);

// Between two looks at whether to stop.
const LOOK: usize = 4096;

fn corners(triangle: [u32; 3]) -> [(u32, u32); 3] {
    let [a, b, c] = triangle;
    [(a, b), (b, c), (c, a)]
}

fn at(positions: &[Vec3], corner: u32) -> Option<Vec3> {
    positions.get(corner as usize).copied()
}

/// The open edges of a mesh whose triangles share their corners' indices, each group that hangs
/// together once, in the order of their lowest corners. The border of an open sheet is one of
/// them. A triangle that names a corner twice, or one that isn't there, is left out. `None` when
/// `stopped`.
pub fn holes(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    stopped: impl Fn() -> bool,
) -> Option<Vec<Hole>> {
    // (lower corner, higher corner, a fill runs from the lower one)
    let mut sides: Vec<(u32, u32, bool)> = Vec::with_capacity(triangles.len().saturating_mul(3));
    for (i, &triangle) in triangles.iter().enumerate() {
        if i % LOOK == 0 && stopped() {
            return None;
        }
        let [a, b, c] = triangle;
        if a == b || b == c || c == a || triangle.iter().any(|&v| at(positions, v).is_none()) {
            continue;
        }
        sides.extend(corners(triangle).map(|(a, b)| (a.min(b), a.max(b), a > b)));
    }
    sides.sort_unstable();
    if stopped() {
        return None;
    }
    // From each corner of an open edge: the other end, and whether a fill runs to it.
    let mut open: BTreeMap<u32, Vec<(u32, bool)>> = BTreeMap::new();
    for edge in sides.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        if let [(low, high, onward)] = *edge {
            open.entry(low).or_default().push((high, onward));
            open.entry(high).or_default().push((low, !onward));
        }
    }
    let mut seen: HashSet<u32> = HashSet::new();
    let mut found = Vec::new();
    for &start in open.keys() {
        if !seen.insert(start) {
            continue;
        }
        let mut group = vec![start];
        let mut next = 0;
        while let Some(&corner) = group.get(next) {
            next += 1;
            for &(other, _) in open.get(&corner).into_iter().flatten() {
                if seen.insert(other) {
                    group.push(other);
                }
            }
        }
        found.extend(hole(positions, &open, group));
    }
    Some(found)
}

// The hole of the corners in `group`, which open edges join.
fn hole(
    positions: &[Vec3],
    open: &BTreeMap<u32, Vec<(u32, bool)>>,
    group: Vec<u32>,
) -> Option<Hole> {
    let ends = |corner: &u32| open.get(corner).map_or(&[][..], Vec::as_slice);
    let count: usize = group.iter().map(|c| ends(c).len()).sum();
    let fault = if group.iter().any(|c| ends(c).len() != 2) {
        Some(RimFault::Branched)
    } else if group
        .iter()
        .any(|c| ends(c).iter().filter(|e| e.1).count() != 1)
    {
        Some(RimFault::Wound)
    } else {
        None
    };
    let around: Aabb3 = group.iter().filter_map(|&c| at(positions, c)).collect();
    let mut rim = group;
    if fault.is_none() {
        // Every corner has one way on, so the walk goes once round the whole group.
        let start = *rim.first()?;
        let mut corner = start;
        for slot in &mut rim {
            *slot = corner;
            corner = ends(&corner).iter().find(|e| e.1)?.0;
        }
        if corner != start {
            return None;
        }
    }
    Some(Hole {
        rim,
        edges: count / 2,
        center: around.center(),
        size: around.diagonal(),
        fault,
    })
}

/// The hole a point names: of those whose middle is no farther from it than half their size, the
/// one whose middle is nearest, and of holes round one middle the smallest.
pub fn hole_at(holes: &[Hole], point: Vec3) -> Option<usize> {
    // A millionth of the size decides between middles that differ by rounding only.
    let rank = |hole: &Hole| {
        let far = (hole.center - point).len();
        (far <= hole.size * 0.5).then_some(far + 1e-6 * hole.size)
    };
    let near = holes.iter().enumerate();
    let near = near.filter_map(|(i, hole)| Some((i, rank(hole)?)));
    near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

/// The plane through the mean of a hole's corners, square to the area they enclose. `None` when
/// they enclose none, or aren't finite.
pub fn rim_plane(positions: &[Vec3], hole: &Hole) -> Option<RimPlane> {
    if hole.fault.is_some() {
        return None;
    }
    let points: Vec<Vec3> = hole
        .rim
        .iter()
        .map(|&c| at(positions, c))
        .collect::<Option<_>>()?;
    let first = *points.first()?;
    let origin =
        first + points.iter().fold(Vec3::ZERO, |s, &p| s + (p - first)) / points.len() as f64;
    let ring = Ring::new(points);
    let area = ring.area_vector();
    // A crack's sides lie on each other: what area they show is rounding.
    if !hole.size.is_finite() || area.len() <= 1e-9 * hole.size * hole.size {
        return None;
    }
    let normal = area.normalized()?;
    let off = ring
        .iter()
        .map(|&p| (p - origin).dot(normal).abs())
        .fold(0.0, f64::max);
    off.is_finite().then_some(RimPlane {
        origin,
        normal,
        off,
    })
}

// The two coordinates left when the plane's largest is dropped, swapped where that keeps a ring
// about the normal counter-clockwise. They are the points' own, so corners in a line stay in one.
fn seen_along(normal: Vec3) -> impl Fn(Vec3) -> [f64; 2] {
    let size = [normal.x.abs(), normal.y.abs(), normal.z.abs()];
    let (axis, along) = if size[0] >= size[1] && size[0] >= size[2] {
        (0, normal.x)
    } else if size[1] >= size[2] {
        (1, normal.y)
    } else {
        (2, normal.z)
    };
    let up = along > 0.0;
    move |p| {
        let [u, v] = match axis {
            0 => [p.y, p.z],
            1 => [p.z, p.x],
            _ => [p.x, p.y],
        };
        if up { [u, v] } else { [v, u] }
    }
}

// A hole on its way to being filled.
struct Work {
    // The corners of the rim and then of each island's, and where each of those ends.
    rim: Vec<u32>,
    ends: Vec<usize>,
    plane: RimPlane,
    // The rim, then the islands'.
    rings: Vec<Ring<[f64; 2]>>,
    low: Vec3,
    high: Vec3,
    // How near the plane a corner off the rim lies in it: as near as the rim itself, or for one
    // beside the rim within rounding.
    near: f64,
    round: f64,
    // The mesh's own edges across the rim.
    chords: HashSet<(u32, u32)>,
    // A point in the hole.
    within: Option<[f64; 2]>,
    blocked: bool,
}

impl Work {
    fn apart(&self, low: Vec3, high: Vec3) -> bool {
        low.x > self.high.x
            || low.y > self.high.y
            || low.z > self.high.z
            || high.x < self.low.x
            || high.y < self.low.y
            || high.z < self.low.z
    }

    // Whether the fill lies over a point: inside the rim and outside every island.
    fn holds(&self, p: Vec3) -> bool {
        self.holds_flat(seen_along(self.plane.normal)(p))
    }

    fn holds_flat(&self, p: [f64; 2]) -> bool {
        let mut rings = self.rings.iter();
        rings.next().is_some_and(|rim| rim.contains(p)) && !rings.any(|island| island.contains(p))
    }

    // Whether two places on the rims are next to each other on one of them.
    fn neighbours(&self, i: usize, j: usize) -> bool {
        let mut from = 0;
        for &end in &self.ends {
            if i < end && j < end {
                let last = end - from - 1;
                return i >= from && j >= from && matches!(i.abs_diff(j), d if d == 1 || d == last);
            }
            from = end;
        }
        false
    }

    // The corners of the rim, then of each island's.
    fn loops(&self) -> impl Iterator<Item = &[u32]> {
        let starts = std::iter::once(0).chain(self.ends.iter().copied());
        let runs = starts.zip(self.ends.iter().copied());
        runs.filter_map(|(from, end)| self.rim.get(from..end))
    }

    // Notes whether a triangle that comes near the hole lies in it or passes through it.
    // `place` tells a corner's place on this rim.
    fn meet(
        &mut self,
        triangle: [u32; 3],
        points: [Vec3; 3],
        place: impl Fn(u32) -> Option<usize>,
    ) {
        let [a, b, c] = points;
        if self.blocked || self.apart(a.min(b).min(c), a.max(b).max(c)) {
            return;
        }
        let beside = triangle.iter().any(|&v| place(v).is_some());
        // A lone triangle: its fill would lie on it.
        let mut blocked = self.rim.len() == 3 && triangle.iter().all(|&v| place(v).is_some());
        let near = if beside { self.round } else { self.near };
        let height = |p: Vec3| (p - self.plane.origin).dot(self.plane.normal);
        // Flat against the plane, its sides count; else the line it cuts the plane in.
        let level = points.iter().all(|&p| height(p).abs() <= near);
        let mut cut: Vec<Vec3> = Vec::new();
        for ((v, w), (p, q)) in corners(triangle).into_iter().zip([(a, b), (b, c), (c, a)]) {
            match (place(v), place(w)) {
                (None, other) => {
                    let (h, k) = (height(p), height(q));
                    blocked |= h.abs() <= near && self.holds(p);
                    if other.is_none() && (h > 0.0) != (k > 0.0) && h != k {
                        let through = p + (q - p) * (h / (h - k));
                        blocked |= self.holds(through);
                        cut.push(through);
                    }
                    blocked |= level && self.enters(p, q);
                }
                (Some(i), Some(j)) => {
                    if !self.neighbours(i, j) {
                        self.chords.insert((v.min(w), v.max(w)));
                        // Farther in than rounding, for a chord along a straight run.
                        let middle = (p + q) * 0.5;
                        blocked |= self.holds(middle) && self.inward(middle, self.round);
                    }
                }
                (Some(_), None) => blocked |= level && self.enters(p, q),
            }
        }
        if let ([one], Some(on_rim)) = (
            &cut[..],
            points
                .iter()
                .zip(triangle)
                .find(|(_, v)| place(*v).is_some()),
        ) {
            cut = vec![*one, *on_rim.0];
        }
        if let [from, to] = cut[..] {
            blocked |= !level && self.enters(from, to);
        }
        self.blocked |= blocked || level && self.lies_over(points);
    }

    // Whether a line between two points of the plane runs through the hole, though it may begin and
    // end outside: by more than the rim is off its plane, so that triangles that only touch the
    // rim, or overlap it by the noise of a scan, are none.
    fn enters(&self, from: Vec3, to: Vec3) -> bool {
        let flat = seen_along(self.plane.normal);
        let ([px, py], [qx, qy]) = (flat(from), flat(to));
        let (dx, dy) = (qx - px, qy - py);
        let mut stops = vec![0.0, 1.0];
        for (&[ax, ay], &[bx, by]) in self.rings.iter().flat_map(Ring::edges) {
            let (a, b) = (
                dx * (ay - py) - dy * (ax - px),
                dx * (by - py) - dy * (bx - px),
            );
            if (a > 0.0) != (b > 0.0) {
                let part = a / (a - b);
                let (x, y) = (ax + (bx - ax) * part, ay + (by - ay) * part);
                let along = ((x - px) * dx + (y - py) * dy) / (dx * dx + dy * dy);
                if along > 0.0 && along < 1.0 {
                    stops.push(along);
                }
            }
        }
        stops.sort_by(f64::total_cmp);
        stops.iter().zip(stops.iter().skip(1)).any(|(a, b)| {
            let middle = from + (to - from) * ((a + b) * 0.5);
            self.holds(middle) && self.inward(middle, self.near)
        })
    }

    // Whether a triangle in the plane whose sides stay out of the hole covers it.
    fn lies_over(&self, points: [Vec3; 3]) -> bool {
        let flat = seen_along(self.plane.normal);
        let cover = Ring::new(points.into_iter().map(flat).collect());
        self.within.is_some_and(|p| cover.contains(p))
    }

    // A point in the hole, just off the middle of one of its sides.
    fn find_within(&mut self) {
        let step = 4.0 * self.near;
        self.within = self
            .rings
            .iter()
            .flat_map(Ring::edges)
            .find_map(|(&[ax, ay], &[bx, by])| {
                let (ux, uy) = (bx - ax, by - ay);
                let long = (ux * ux + uy * uy).sqrt();
                // The rim runs counter-clockwise: the hole is on its left.
                let p = [
                    (ax + bx) * 0.5 - uy / long * step,
                    (ay + by) * 0.5 + ux / long * step,
                ];
                self.holds_flat(p).then_some(p)
            });
    }

    // Whether a point is off the sides of the rim by more than `by`.
    fn inward(&self, p: Vec3, by: f64) -> bool {
        let [x, y] = seen_along(self.plane.normal)(p);
        self.rings
            .iter()
            .flat_map(Ring::edges)
            .all(|(&[ax, ay], &[bx, to_y])| {
                let (ux, uy) = (bx - ax, to_y - ay);
                let along = ((x - ax) * ux + (y - ay) * uy) / (ux * ux + uy * uy);
                let along = along.clamp(0.0, 1.0);
                let (dx, dy) = (x - ax - along * ux, y - ay - along * uy);
                dx * dx + dy * dy > by * by
            })
    }
}

/// A flat fill for each hole of `chosen` (indices of `holes`), or why it gets none, in the order
/// of `chosen`. A rim may be `tolerance` from flat. `triangulate` fills one counter-clockwise
/// outline; what it gives is checked. `None` when `stopped`.
pub fn fill_flat(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    (holes, chosen): (&[Hole], &[usize]),
    tolerance: f64,
    triangulate: impl Fn(Vec<[f64; 2]>) -> Option<Triangulated>,
    stopped: impl Fn() -> bool,
) -> Option<Vec<Result<FlatFill, NoFill>>> {
    let alone: Vec<Vec<usize>> = chosen.iter().map(|&i| vec![i]).collect();
    let one = |outlines: Vec<Vec<[f64; 2]>>| triangulate(outlines.into_iter().next()?);
    fill_round_islands(
        positions,
        triangles,
        (holes, &alone),
        tolerance,
        one,
        stopped,
    )
}

/// The holes of `chosen` (indices of `holes`), each with those that are the borders of islands
/// in it: pieces of the mesh level with its rim, within `tolerance`, such as the inside of a
/// letter O that was taken out of a flat face. An island belongs to the smallest hole round it.
#[must_use]
pub fn with_islands(
    positions: &[Vec3],
    (holes, chosen): (&[Hole], &[usize]),
    tolerance: f64,
) -> Vec<Vec<usize>> {
    let looked: Vec<_> = chosen
        .iter()
        .filter_map(|&i| {
            let hole = holes.get(i)?;
            let work = start(positions, &[hole], tolerance).ok()?;
            Some((i, hole, work))
        })
        .collect();
    let mut within: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut islands = HashSet::new();
    for (i, island, own) in &looked {
        let points: Option<Vec<Vec3>> = island.rim.iter().map(|&c| at(positions, c)).collect();
        let Some(points) = points else { continue };
        let Some(&first) = points.first() else {
            continue;
        };
        let holding = looked.iter().filter(|(_, hole, work)| {
            let height = |p: &Vec3| (*p - work.plane.origin).dot(work.plane.normal).abs();
            hole.size > island.size
                && !work.apart(first, first)
                && work.plane.normal.dot(own.plane.normal) < 0.0
                && points
                    .iter()
                    .all(|p| height(p) <= tolerance.max(work.round))
                && work.holds(first)
        });
        if let Some((hole, ..)) = holding.min_by(|a, b| a.1.size.total_cmp(&b.1.size)) {
            within.entry(*hole).or_default().push(*i);
            islands.insert(*i);
        }
    }
    let alone = chosen.iter().filter(|i| !islands.contains(*i));
    let with = alone.map(|&i| {
        let mut group = vec![i];
        group.extend(within.remove(&i).unwrap_or_default());
        group
    });
    with.collect()
}

/// [`fill_flat`] for holes with islands: each of `chosen` is a hole and the borders of the islands
/// in it, as [`with_islands`] gives them. The fill goes round the islands and joins them.
/// `triangulate` gets the outline of the hole and then those of its islands.
pub fn fill_round_islands(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    (holes, chosen): (&[Hole], &[Vec<usize>]),
    tolerance: f64,
    triangulate: impl Fn(Vec<Vec<[f64; 2]>>) -> Option<Triangulated>,
    stopped: impl Fn() -> bool,
) -> Option<Vec<Result<FlatFill, NoFill>>> {
    let mut work: Vec<Result<Work, NoFill>> = Vec::with_capacity(chosen.len());
    for group in chosen {
        let group: Option<Vec<&Hole>> = group.iter().map(|&i| holes.get(i)).collect();
        let group = group.ok_or(NoFill::NoArea);
        work.push(group.and_then(|group| start(positions, &group, tolerance)));
    }
    look_in(positions, triangles, &mut work, &stopped)?;
    let mut fills = Vec::with_capacity(work.len());
    for hole in work {
        if stopped() {
            return None;
        }
        fills.push(hole.and_then(|w| {
            if w.blocked {
                return Err(NoFill::InTheWay);
            }
            let outlines = w.rings.iter().map(|ring| ring.to_vec()).collect();
            let filled = triangulate(outlines).ok_or(NoFill::Crossed)?;
            let triangles = checked(&w, filled)?;
            let area = triangles
                .iter()
                .filter_map(|t| {
                    let [a, b, c] = t.map(|v| at(positions, v));
                    Some((b? - a?).cross(c? - a?).len() * 0.5)
                })
                .sum();
            Ok(FlatFill {
                facets: triangles,
                area,
                off: w.plane.off,
            })
        }));
    }
    Some(fills)
}

// A hole, first, and the islands in it.
fn start(positions: &[Vec3], group: &[&Hole], tolerance: f64) -> Result<Work, NoFill> {
    let hole = group.first().ok_or(NoFill::NoArea)?;
    if let Some(fault) = group.iter().find_map(|hole| hole.fault) {
        return Err(NoFill::Rim(fault));
    }
    let mut plane = rim_plane(positions, hole).ok_or(NoFill::NoArea)?;
    let round = 1e-7 * hole.size;
    let flat = seen_along(plane.normal);
    let mut around = Aabb3::EMPTY;
    let (mut rim, mut ends, mut rings) = (Vec::new(), Vec::new(), Vec::new());
    for hole in group {
        let points: Vec<Vec3> = hole.rim.iter().filter_map(|&c| at(positions, c)).collect();
        for &p in &points {
            plane.off = plane.off.max((p - plane.origin).dot(plane.normal).abs());
            around.add(p);
        }
        rim.extend_from_slice(&hole.rim);
        ends.push(rim.len());
        rings.push(Ring::new(points.into_iter().map(&flat).collect()));
    }
    // Rounding alone refuses no rim, at a tolerance of nothing.
    if plane.off.max(round) > tolerance.max(round) {
        return Err(NoFill::Off(plane.off));
    }
    let grown = Vec3::new(1.0, 1.0, 1.0) * (plane.off + round);
    let mut work = Work {
        rim,
        ends,
        rings,
        low: around.min - grown,
        high: around.max + grown,
        near: plane.off + round,
        round,
        plane,
        chords: HashSet::new(),
        within: None,
        blocked: false,
    };
    work.find_within();
    Ok(work)
}

// How many slices along x the holes are sorted into, so that a triangle meets only those near it.
const SLICES: usize = 256;

fn look_in(
    positions: &[Vec3],
    triangles: &[[u32; 3]],
    work: &mut [Result<Work, NoFill>],
    stopped: &impl Fn() -> bool,
) -> Option<()> {
    let mut places: HashMap<u32, (usize, usize)> = HashMap::new();
    let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
    for (i, w) in work.iter().enumerate() {
        if let Ok(w) = w {
            places.extend(
                w.rim
                    .iter()
                    .enumerate()
                    .map(|(k, &corner)| (corner, (i, k))),
            );
            (from, to) = (from.min(w.low.x), to.max(w.high.x));
        }
    }
    let wide = (to - from) / SLICES as f64;
    let slice = |x: f64| (((x - from) / wide).max(0.0) as usize).min(SLICES - 1);
    let mut slices: Vec<Vec<(usize, usize)>> = vec![Vec::new(); SLICES];
    for (i, w) in work.iter().enumerate() {
        if let Ok(w) = w {
            let (first, last) = (slice(w.low.x), slice(w.high.x));
            for list in slices.iter_mut().take(last + 1).skip(first) {
                list.push((i, first));
            }
        }
    }
    for (i, &triangle) in triangles.iter().enumerate() {
        if i % LOOK == 0 && stopped() {
            return None;
        }
        let [Some(a), Some(b), Some(c)] = triangle.map(|v| at(positions, v)) else {
            continue;
        };
        let (low, high) = (a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x));
        if high < from || low > to {
            continue;
        }
        let (first, last) = (slice(low), slice(high));
        for (k, list) in slices.iter().enumerate().take(last + 1).skip(first) {
            for &(i, starts) in list {
                // Once, in the first slice that has both.
                if k != first.max(starts) {
                    continue;
                }
                if let Some(Ok(w)) = work.get_mut(i) {
                    let place = |v: u32| places.get(&v).filter(|p| p.0 == i).map(|p| p.1);
                    w.meet(triangle, [a, b, c], place);
                }
            }
        }
    }
    Some(())
}

// The fill as corners of the mesh: over the rims' own points, each triangle turning left, with
// each side of a rim once and every other side twice, once each way, and none the mesh has.
fn checked(w: &Work, filled: Triangulated) -> Result<Vec<[u32; 3]>, NoFill> {
    let (points, triangles) = filled;
    let count = w.rim.len();
    // One triangle more on each side for every island the fill goes round.
    if points.len() != count || triangles.len() + 2 != count + 2 * (w.rings.len() - 1) {
        return Err(NoFill::Crossed);
    }
    let mut sides: BTreeSet<(u32, u32)> = BTreeSet::new();
    let mut fill = Vec::with_capacity(triangles.len());
    for t in triangles {
        let [Some(&p), Some(&q), Some(&r)] = t.map(|i| points.get(i as usize)) else {
            return Err(NoFill::Crossed);
        };
        let turns = (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
        let [Some(&a), Some(&b), Some(&c)] = t.map(|i| w.rim.get(i as usize)) else {
            return Err(NoFill::Crossed);
        };
        if turns.is_nan()
            || turns <= 0.0
            || !corners([a, b, c]).into_iter().all(|s| sides.insert(s))
        {
            return Err(NoFill::Crossed);
        }
        fill.push([a, b, c]);
    }
    for (&a, &b) in w.loops().flat_map(around) {
        if !sides.remove(&(a, b)) {
            return Err(NoFill::Crossed);
        }
    }
    if !sides.iter().all(|&(a, b)| sides.contains(&(b, a))) {
        return Err(NoFill::Crossed);
    }
    if sides
        .iter()
        .any(|&(a, b)| w.chords.contains(&(a.min(b), a.max(b))))
    {
        return Err(NoFill::InTheWay);
    }
    Ok(fill)
}

#[cfg(test)]
#[path = "mesh_holes_tests.rs"]
mod tests;
