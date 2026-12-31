//! Join, cut and intersect two closed meshes into one mesh.
//!
//! The order of work is that of mesh arrangements (Zhou, Grinspun, Zorin and Jacobson, *Mesh
//! Arrangements for Solid Geometry*, 2016): find where triangles of the two meshes meet, split
//! them along it, decide for each piece whether it is inside the other mesh, and keep the pieces
//! the operation needs.
//!
//! **What is exact.** Every decision is the sign of a whole number: the coordinates are whole
//! multiples of one power of two, and a point where an edge passes a triangle is a quotient of
//! such numbers ([`Point`]). A point is known by the edges, triangles and corners it lies on
//! ([`Key`]), so the triangles on both sides of an edge get the very same points on it and no
//! crack opens. Only the coordinates written at the end are rounded, each once; there, corners
//! closer than rounding can tell apart become one ([`NOISE`]).
//!
//! **Surfaces that lie on each other.** The first mesh speaks for both. Where both face one way,
//! Join and Intersect keep one; where they face each other, Join drops both (the wall between two
//! boxes side by side) and Cut keeps the first mesh's.
//!
//! **Meshes that touch or pass through themselves**, as a mesh cut many times over comes to do when
//! its corners are rounded. [`arrange`] splits every triangle against every other, those of its own
//! mesh too, and asks how often each mesh goes round either side of each piece.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use self::spread::{each, spread, spread_heavy};
use crate::faceted_exchange::mesh::{weld_mapped, Refusal};
use crate::faceted_exchange::repair::exact::Wide;
use crate::mesh_reduce::collision::{orient2, orient3, Bounds, Bvh};

mod arrange;
mod clean;
mod patch;
mod spread;
#[cfg(test)]
mod tests;

type P = [f64; 3];
type Tri = [u32; 3];
type Edge = [u32; 2];

/// Most triangles in one of the two meshes.
pub const MOST_TRIANGLES: usize = 200_000;

/// Most steps of work for one result, unless a longer calculation is asked for. A step is about one triangle looked at: a pair of triangles
/// tried, a triangle passed on the way to a point. Two balls of nearly [`MOST_TRIANGLES`] each take
/// 8 million. Two combs of 600 each, whose teeth all cross, take 20 million, and with twice the teeth
/// eight times as many.
pub const MOST_WORK: u64 = 50_000_000;

/// What to make of two meshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// What either holds.
    Join,
    /// What the first holds and the second does not.
    Cut,
    /// What both hold.
    Intersect,
}

/// Why two meshes were not combined. `second` says which of them, `at` where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CombineError {
    /// A triangle over a corner the mesh lacks, or a coordinate that is not finite.
    Invalid,
    /// More than [`MOST_TRIANGLES`].
    Limit {
        /// The second mesh.
        second: bool,
    },
    /// The meshes meet in so many places that it takes more steps than the caller gave.
    TooMuch,
    /// An edge that is not between two triangles.
    Open {
        /// The second mesh.
        second: bool,
        /// One end of the edge.
        at: P,
    },
    /// Stopped by the caller.
    Cancelled,
    /// A step of the work contradicts another.
    Internal,
}

/// The part of the largest coordinate below which a distance is rounding (2^-44). A mesh whose
/// corner should lie on a face of the other one stands off it by about this much, and the exact cut
/// then leaves triangles that narrow, which nothing that reads the mesh can turn a side to.
const NOISE: f64 = 5.7e-14;

type Result<T> = std::result::Result<T, CombineError>;

/// A closed mesh, wound outward; no triangles where nothing is left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Combined {
    /// Its corners.
    pub positions: Vec<P>,
    /// Its triangles over them.
    pub triangles: Vec<Tri>,
    /// The triangle each one is a piece of: whether of the second mesh, and which.
    pub sources: Vec<(bool, u32)>,
    /// Edges of more than two triangles, where the surface touches itself: the mesh is closed and
    /// holds what it should, but a tool that goes from triangle to triangle cannot pass there.
    pub touching: usize,
}

/// A point as whole numbers: its coordinates are `at` over `over`, which is more than 0, in the
/// steps of the [`Points`] it belongs to.
#[derive(Clone, Debug)]
struct Point {
    at: [Wide; 3],
    over: Wide,
}

impl Point {
    /// The point `p + (q - p) dp / (dp + dq)`: where the line between two corners passes what
    /// they are `dp` and `dq` away from, on opposite sides.
    fn between(p: &Self, dp: &Wide, q: &Self, dq: &Wide) -> Self {
        let (dp, dq) = (dp.size(), dq.size());
        let mix = |a: &Wide, b: &Wide| a.times(&dq).plus(&b.times(&dp));
        let ([px, py, pz], [qx, qy, qz]) = (&p.at, &q.at);
        Self {
            at: [mix(px, qx), mix(py, qy), mix(pz, qz)],
            over: mix(&p.over, &q.over),
        }
    }

    /// The middle of three points.
    fn middle([a, b, c]: [&Self; 3]) -> Self {
        let (ab, bc, ca) = (
            a.over.times(&b.over),
            b.over.times(&c.over),
            c.over.times(&a.over),
        );
        let sum =
            |x: &Wide, y: &Wide, z: &Wide| x.times(&bc).plus(&y.times(&ca)).plus(&z.times(&ab));
        let ([ax, ay, az], [bx, by, bz], [cx, cy, cz]) = (&a.at, &b.at, &c.at);
        let one = Wide::one();
        let three = one.plus(&one).plus(&one);
        Self {
            at: [sum(ax, bx, cx), sum(ay, by, cy), sum(az, bz, cz)],
            over: ab.times(&c.over).times(&three),
        }
    }
}

/// The vector from `a` to `b`, times both their `over`s.
fn from_to(a: &Point, b: &Point) -> [Wide; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (&a.at, &b.at);
    [
        bx.times(&a.over).minus(&ax.times(&b.over)),
        by.times(&a.over).minus(&ay.times(&b.over)),
        bz.times(&a.over).minus(&az.times(&b.over)),
    ]
}

fn cross(a: &[Wide; 3], b: &[Wide; 3]) -> [Wide; 3] {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [
        ay.times(bz).minus(&az.times(by)),
        az.times(bx).minus(&ax.times(bz)),
        ax.times(by).minus(&ay.times(bx)),
    ]
}

/// Six times the volume of `a b c d`, times all their `over`s and `a`'s twice more.
fn volume(a: &Point, b: &Point, c: &Point, d: &Point) -> Wide {
    let [nx, ny, nz] = cross(&from_to(a, b), &from_to(a, c));
    let [x, y, z] = from_to(a, d);
    nx.times(&x).plus(&ny.times(&y)).plus(&nz.times(&z))
}

/// Twice the area of `a b c` seen along `axis`, times all their `over`s and `a`'s once more.
fn area(a: &Point, b: &Point, c: &Point, axis: usize) -> Wide {
    let [x, y, z] = cross(&from_to(a, b), &from_to(a, c));
    match axis {
        0 => x,
        1 => y,
        _ => z,
    }
}

fn wide_sign(x: &Wide) -> i8 {
    match x.sign() {
        0 => 0,
        s if s > 0 => 1,
        _ => -1,
    }
}

/// What a crossing lies on. Within a mesh that does not pass through itself, two crossings are
/// one point exactly where their keys are equal.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Key {
    /// Two edges, the lower one first.
    Edges(Edge, Edge),
    /// An edge and the inside of a triangle, its corners in order.
    Face(Edge, Tri),
    /// Two lines in one triangle.
    Lines(Edge, Edge),
}

/// The steps taken for a result, on all cores together, so that the sum is the same on any of them.
#[derive(Default)]
struct Work {
    done: AtomicU64,
    most: u64,
}

/// The points in each cell of a grid.
type Cells = HashMap<[i64; 3], Vec<u32>>;

/// The corners of both meshes, one for each position, and the crossings found so far.
#[derive(Default)]
struct Points {
    /// Each point as a double: exact for a corner, a few last digits off for a crossing.
    near: Vec<P>,
    /// The crossings; `None` for a corner.
    exact: Vec<Option<Point>>,
    crossings: HashMap<Key, u32>,
    step: u64,
    /// The points by the cell they are in and its width, where meshes may pass through themselves:
    /// a point can then have several keys, and is looked for by where it is.
    cells: Option<(f64, Cells)>,
    work: Arc<Work>,
}

impl Points {
    fn new(work: &Arc<Work>) -> Self {
        Self {
            work: Arc::clone(work),
            ..Self::default()
        }
    }

    /// Count steps of work.
    fn spend(&self, steps: usize) -> Result<()> {
        let steps = u64::try_from(steps).unwrap_or(u64::MAX);
        let before = self.work.done.fetch_add(steps, Ordering::Relaxed);
        if before.saturating_add(steps) > self.work.most {
            return Err(CombineError::TooMuch);
        }
        Ok(())
    }

    fn near(&self, id: u32) -> Result<P> {
        self.near
            .get(id as usize)
            .copied()
            .ok_or(CombineError::Internal)
    }

    fn corners(&self, [a, b, c]: Tri) -> Result<[P; 3]> {
        Ok([self.near(a)?, self.near(b)?, self.near(c)?])
    }

    fn exact(&self, id: u32) -> Result<Point> {
        if let Some(Some(point)) = self.exact.get(id as usize) {
            return Ok(point.clone());
        }
        let steps = |x| Wide::in_steps(x, self.step).ok_or(CombineError::Internal);
        let [x, y, z] = self.near(id)?;
        Ok(Point {
            at: [steps(x)?, steps(y)?, steps(z)?],
            over: Wide::one(),
        })
    }

    fn is_corner(&self, id: u32) -> bool {
        matches!(self.exact.get(id as usize), Some(None))
    }

    /// The side of the triangle `t` that `p` is on, all of them corners: 1 where `t` faces.
    fn side(&self, [a, b, c]: Tri, p: u32) -> Result<i8> {
        let near = [self.near(a)?, self.near(b)?, self.near(c)?, self.near(p)?];
        let [pa, pb, pc, pp] = near;
        if let Some(sign) = orient3(pa, pb, pc, pp) {
            return Ok(sign);
        }
        let (a, b, c, p) = (
            self.exact(a)?,
            self.exact(b)?,
            self.exact(c)?,
            self.exact(p)?,
        );
        Ok(wide_sign(&volume(&a, &b, &c, &p)))
    }

    /// Whether all of `t` is on one side of the plane of `s`.
    fn beside(&self, s: Tri, [a, b, c]: Tri) -> Result<bool> {
        let side = self.side(s, a)?;
        Ok(side != 0 && side == self.side(s, b)? && side == self.side(s, c)?)
    }

    /// The turn `a b c` seen along `axis`, exactly.
    fn turn(&self, a: u32, b: u32, c: u32, axis: usize) -> Result<i8> {
        if a == b || b == c || c == a {
            return Ok(0);
        }
        let (pa, pb, pc) = (self.near(a)?, self.near(b)?, self.near(c)?);
        let sure = if self.is_corner(a) && self.is_corner(b) && self.is_corner(c) {
            orient2(pa, pb, pc, axis)
        } else {
            near_turn(pa, pb, pc, axis)
        };
        if let Some(sign) = sure {
            return Ok(sign);
        }
        Ok(wide_sign(&area(
            &self.exact(a)?,
            &self.exact(b)?,
            &self.exact(c)?,
            axis,
        )))
    }

    /// The number of the crossing `key`, made by `point` the first time.
    fn crossing(&mut self, key: Key, point: impl FnOnce(&Self) -> Result<Point>) -> Result<u32> {
        if let Some(&id) = self.crossings.get(&key) {
            return Ok(id);
        }
        let point = point(self)?;
        let [x, y, z] = &point.at;
        let round = |w: &Wide| w.over(&point.over, self.step).ok_or(CombineError::Internal);
        let near = [round(x)?, round(y)?, round(z)?];
        if let Some(id) = self.same(&point, near)? {
            self.crossings.insert(key, id);
            return Ok(id);
        }
        let id = u32::try_from(self.near.len()).map_err(|_| CombineError::Internal)?;
        self.near.push(near);
        self.exact.push(Some(point));
        self.crossings.insert(key, id);
        self.file(id)?;
        Ok(id)
    }

    /// The point that is where `point` is, which rounds to about `near`.
    fn same(&self, point: &Point, near: P) -> Result<Option<u32>> {
        let Some((width, cells)) = &self.cells else {
            return Ok(None);
        };
        let at = near.map(|x| x / width);
        let low = at.map(|x| (x - 0.25).floor() as i64);
        let high = at.map(|x| (x + 0.25).floor() as i64);
        let ([x0, y0, z0], [x1, y1, z1]) = (low, high);
        for x in x0..=x1 {
            for y in y0..=y1 {
                for z in z0..=z1 {
                    for &id in cells.get(&[x, y, z]).into_iter().flatten() {
                        let other = self.exact(id)?;
                        let alike = point.at.iter().zip(&other.at).all(|(p, q)| {
                            wide_sign(&p.times(&other.over).minus(&q.times(&point.over))) == 0
                        });
                        if alike {
                            return Ok(Some(id));
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    /// Put a point into the cell it is in.
    fn file(&mut self, id: u32) -> Result<()> {
        let near = self.near(id)?;
        if let Some((width, cells)) = &mut self.cells {
            let cell = near.map(|x| (x / *width).floor() as i64);
            cells.entry(cell).or_default().push(id);
        }
        Ok(())
    }
}

/// The two coordinates seen along `axis`, as [`orient2`] takes them.
fn seen([x, y, z]: P, axis: usize) -> [f64; 2] {
    match axis {
        0 => [y, z],
        1 => [z, x],
        _ => [x, y],
    }
}

/// The turn `a b c` where it is certain although each coordinate may be a few last digits off.
fn near_turn(a: P, b: P, c: P, axis: usize) -> Option<i8> {
    let ([ax, ay], [bx, by], [cx, cy]) = (seen(a, axis), seen(b, axis), seen(c, axis));
    let largest = [ax, ay, bx, by, cx, cy]
        .into_iter()
        .fold(0.0, |m: f64, x| m.max(x.abs()));
    if !(1.0e-100..=1.0e100).contains(&largest) {
        return None;
    }
    let (ux, uy, vx, vy) = (bx - ax, by - ay, cx - ax, cy - ay);
    let (p, q) = (ux * vy, uy * vx);
    let doubt = 1.0e-14
        * (p.abs()
            + q.abs()
            + largest * (ux.abs() + uy.abs() + vx.abs() + vy.abs() + 1.0e-14 * largest));
    let turn = p - q;
    (turn.abs() > doubt).then_some(if turn > 0.0 { 1 } else { -1 })
}

/// Where on a triangle a point of its plane is. An edge goes by the corner it starts at.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Inside,
    Edge(usize),
    Corner(usize),
}

/// The place that lies on these sides of the edges 0-1, 1-2 and 2-0; `None` outside.
fn place(sides: [i8; 3]) -> Option<Place> {
    if sides.contains(&1) && sides.contains(&-1) {
        return None;
    }
    match sides.map(|s| s == 0) {
        [false, false, false] => Some(Place::Inside),
        [true, false, false] => Some(Place::Edge(0)),
        [false, true, false] => Some(Place::Edge(1)),
        [false, false, true] => Some(Place::Edge(2)),
        [true, false, true] => Some(Place::Corner(0)),
        [true, true, false] => Some(Place::Corner(1)),
        [false, true, true] => Some(Place::Corner(2)),
        // Only a triangle with no area.
        [true, true, true] => None,
    }
}

const fn edges([a, b, c]: Tri) -> [Edge; 3] {
    [[a, b], [b, c], [c, a]]
}

fn undirected([a, b]: Edge) -> Edge {
    [a.min(b), a.max(b)]
}

/// One of the two meshes over [`Points`].
#[derive(Default)]
struct Mesh {
    triangles: Vec<Tri>,
    /// The caller's triangle each came from.
    sources: Vec<u32>,
    /// The axis each is seen along, never edge-on, and the sign of its turn seen so.
    views: Vec<(usize, i8)>,
    /// What the other mesh does to each triangle it meets.
    cuts: BTreeMap<u32, Cuts>,
    /// The points on the inside of its edges.
    on_edges: HashMap<Edge, BTreeSet<u32>>,
}

/// The points and lines to split a triangle along, and the other mesh's triangles in its plane.
#[derive(Default)]
struct Cuts {
    points: BTreeSet<u32>,
    lines: BTreeSet<Edge>,
    flush: Vec<u32>,
}

impl Mesh {
    fn triangle(&self, i: u32) -> Result<(Tri, usize, i8)> {
        match (self.triangles.get(i as usize), self.views.get(i as usize)) {
            (Some(&t), Some(&(axis, sign))) => Ok((t, axis, sign)),
            _ => Err(CombineError::Internal),
        }
    }

    /// Note on the triangle `i` where the triangle `j` of the other mesh meets it, which is the
    /// first of the two in `met` unless `turned`.
    fn add(&mut self, i: u32, j: u32, met: &Met, turned: bool) -> Result<()> {
        let (t, ..) = self.triangle(i)?;
        let cuts = self.cuts.entry(i).or_default();
        cuts.lines.extend(&met.lines);
        if met.flush {
            cuts.flush.push(j);
        }
        for &(id, first, second) in &met.at {
            let place = if turned { second } else { first };
            match place {
                Place::Corner(_) => {}
                Place::Inside => {
                    cuts.points.insert(id);
                }
                Place::Edge(k) => {
                    if let Some(&edge) = edges(t).get(k) {
                        self.on_edges
                            .entry(undirected(edge))
                            .or_default()
                            .insert(id);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Combine two closed meshes, each the corners and the triangles over them. A mesh wound inward
/// as a whole is turned round first. `cancel` is asked now and then whether to stop. `work` is how
/// many steps it may take ([`MOST_WORK`]), and is less by those taken afterwards.
///
/// A mesh may touch or pass through itself: it holds the space its surface goes round more often
/// outward than inward. Two meshes that are each [`plain`] need less work; [`arrange`] does the rest.
pub fn combine(
    first: (&[P], &[Tri]),
    second: (&[P], &[Tri]),
    operation: Operation,
    work: &mut u64,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Combined> {
    let taken = Arc::new(Work {
        done: AtomicU64::new(0),
        most: *work,
    });
    let made = match clear(first, second, operation, &taken, cancel) {
        Ok(None) | Err(CombineError::Internal) => arrange::arrange(
            &[first, second],
            &|turns| {
                let (a, b) = (turns.first() > Some(&0), turns.get(1) > Some(&0));
                match operation {
                    Operation::Join => a || b,
                    Operation::Cut => a && !b,
                    Operation::Intersect => a && b,
                }
            },
            &taken,
            cancel,
        ),
        Ok(Some(done)) => Ok(done),
        Err(e) => Err(e),
    };
    *work = work.saturating_sub(taken.done.load(Ordering::Relaxed));
    made
}

/// Whether `mesh` parts space into an outside it goes round 0 times and an inside it goes round
/// once: it does not pass through itself, and no shell of it lies the same way round in another.
fn plain(
    mesh: &Mesh,
    tree: Option<&Bvh>,
    points: &mut Points,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<bool> {
    let pairs = {
        let points = &*points;
        let also = |i: u32, s: Tri, j: u32, t: Tri| -> Result<bool> {
            let (_, axis, _) = mesh.triangle(i)?;
            Ok(i < j
                && !arrange::neighbours(points, s, t, axis)?
                && !round_a_corner(points, s, t, axis)?)
        };
        apart(mesh, tree, (mesh, points), cancel, &also)?
    };
    for (n, (i, j)) in pairs.into_iter().enumerate() {
        pace(n, cancel)?;
        points.spend(MEETING)?;
        let ((s, axis_s, _), (t, axis_t, _)) = (mesh.triangle(i)?, mesh.triangle(j)?);
        let Some(met) = meet(points, (s, axis_s), (t, axis_t))? else {
            continue;
        };
        // Triangles round one corner have only that in common.
        if met.at.len() > 1 || !met.at.iter().all(|m| s.contains(&m.0) && t.contains(&m.0)) {
            return Ok(false);
        }
    }
    let whole: Vec<(Tri, u32)> = mesh.triangles.iter().copied().zip(0u32..).collect();
    let mut group = groups(&whole, &[], |n| n == 2, cancel)?;
    for (n, &(t, i)) in whole.iter().enumerate() {
        pace(n, cancel)?;
        if root(&mut group, n) != n {
            continue;
        }
        stop(cancel)?;
        let [p, q, r] = t;
        let middle = Point::middle([&points.exact(p)?, &points.exact(q)?, &points.exact(r)?]);
        let (mut turns, mut lost) = (0, false);
        ray(mesh, tree, points, &middle, cancel, &mut |j, facing| {
            if j != i {
                turns += facing;
                lost |= facing == 0;
            }
        })?;
        // The ray starts outside the shell where the triangle faces that way, else inside.
        let starts = i32::from(shows(t, points)? < 0);
        if lost || turns != starts {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `s`, seen along `axis`, and `t` have one corner in common and are plainly apart but for
/// it: one is on one side of the other's plane, or, in one plane, of a line of the other through
/// the corner. False also where that does not tell.
fn round_a_corner(points: &Points, s: Tri, t: Tri, axis: usize) -> Result<bool> {
    // The two corners after `c`, in order.
    let after = |[x, y, z]: Tri, c: u32| match c {
        _ if c == x => [y, z],
        _ if c == y => [z, x],
        _ => [x, y],
    };
    let mut shared = s.into_iter().filter(|x| t.contains(x));
    let (Some(c), None) = (shared.next(), shared.next()) else {
        return Ok(false);
    };
    let ([a, b], [p, q]) = (after(s, c), after(t, c));
    let of_t = [points.side(s, p)?, points.side(s, q)?];
    if of_t != [0; 2] {
        return Ok(of_t == [1; 2]
            || of_t == [-1; 2]
            || points.side(t, a)? * points.side(t, b)? > 0);
    }
    for ([a, b], [p, q]) in [([a, b], [p, q]), ([p, q], [a, b])] {
        for (on, off) in [(a, b), (b, a)] {
            let own = points.turn(c, on, off, axis)?;
            if points.turn(c, on, p, axis)? * own < 0 && points.turn(c, on, q, axis)? * own < 0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The way `t` faces as a ray that starts a hair along x, then y, then z of it sees: 1 where the
/// ray starts on the side its normal points to.
fn shows([a, b, c]: Tri, points: &Points) -> Result<i8> {
    for axis in 0..3 {
        let faces = points.turn(a, b, c, axis)?;
        if faces != 0 {
            return Ok(faces);
        }
    }
    Ok(0)
}

/// [`combine`] for two meshes that are each [`plain`]; `None` where one is not.
fn clear(
    first: (&[P], &[Tri]),
    second: (&[P], &[Tri]),
    operation: Operation,
    work: &Arc<Work>,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Option<Combined>> {
    let mut points = Points::new(work);
    let mut numbers = HashMap::new();
    let mut a = read(first, false, &mut points, &mut numbers, cancel)?;
    let mut b = read(second, true, &mut points, &mut numbers, cancel)?;
    points.step = points
        .near
        .iter()
        .flatten()
        .filter_map(|&x| Wide::step(x))
        .min()
        .unwrap_or(0);
    stop(cancel)?;
    for mesh in [&mut a, &mut b] {
        unfold(mesh, &points, cancel)?;
        look(mesh, &points, cancel)?;
    }
    let mut trees = each(&[&a, &b], cancel, &|mesh, cancel| {
        tree(mesh, &points, cancel)
    })?;
    let (tree_b, tree_a) = (trees.pop().flatten(), trees.pop().flatten());
    for (mesh, tree) in [(&a, &tree_a), (&b, &tree_b)] {
        if !plain(mesh, tree.as_ref(), &mut points, cancel)? {
            return Ok(None);
        }
    }
    let pairs = apart(&a, tree_b.as_ref(), (&b, &points), cancel, &|_, _, _, _| {
        Ok(true)
    })?;
    for (n, (i, j)) in pairs.into_iter().enumerate() {
        pace(n, cancel)?;
        points.spend(MEETING)?;
        let ((s, axis_s, _), (t, axis_t, _)) = (a.triangle(i)?, b.triangle(j)?);
        if let Some(met) = meet(&mut points, (s, axis_s), (t, axis_t))? {
            a.add(i, j, &met, false)?;
            b.add(j, i, &met, true)?;
        }
    }
    let (pieces_a, lines_a) = split(&a, &points, cancel)?;
    let (pieces_b, lines_b) = split(&b, &points, cancel)?;
    let mut lines: Vec<Edge> = lines_a.into_iter().chain(lines_b).collect();
    lines.sort_unstable();
    let halves = [
        (&a, &pieces_a, (&b, tree_b.as_ref())),
        (&b, &pieces_b, (&a, tree_a.as_ref())),
    ];
    let mut sides = each(&halves, cancel, &|&(mesh, pieces, other), cancel| {
        sort(mesh, pieces, &lines, other, &points, cancel)
    })?;
    let (sides_b, sides_a) = (sides.pop(), sides.pop());
    // The caller's triangle that the triangle `i` came from.
    let source = |mesh: &Mesh, i: u32| {
        let source = mesh.sources.get(i as usize).copied();
        source.ok_or(CombineError::Internal)
    };
    let mut kept = Vec::new();
    stop(cancel)?;
    for (&(t, i), side) in pieces_a.iter().zip(sides_a.into_iter().flatten()) {
        let keep = match operation {
            Operation::Join => matches!(side, Side::Outside | Side::With),
            Operation::Cut => matches!(side, Side::Outside | Side::Against),
            Operation::Intersect => matches!(side, Side::Within | Side::With),
        };
        if keep {
            kept.push((t, (false, source(&a, i)?)));
        }
    }
    stop(cancel)?;
    for (&([p, q, r], i), side) in pieces_b.iter().zip(sides_b.into_iter().flatten()) {
        match (operation, side) {
            (Operation::Join, Side::Outside) | (Operation::Intersect, Side::Within) => {
                kept.push(([p, q, r], (true, source(&b, i)?)));
            }
            (Operation::Cut, Side::Within) => {
                kept.push(([p, r, q], (true, source(&b, i)?)));
            }
            _ => {}
        }
    }
    write(&points, &clean::clean(&points, kept, cancel)?, cancel).map(Some)
}

fn stop(cancel: &mut dyn FnMut() -> bool) -> Result<()> {
    if cancel() {
        return Err(CombineError::Cancelled);
    }
    Ok(())
}

/// The steps two triangles that meet take.
const MEETING: usize = 16;

/// [`stop`] at every so many of the small steps of a long loop, `n` counting them.
fn pace(n: usize, cancel: &mut dyn FnMut() -> bool) -> Result<()> {
    if n % 1024 == 1023 {
        stop(cancel)?;
    }
    Ok(())
}

/// The mesh over `points`, one number for each position, wound outward and seen to be closed.
fn read(
    (positions, triangles): (&[P], &[Tri]),
    second: bool,
    points: &mut Points,
    numbers: &mut HashMap<[u64; 3], u32>,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Mesh> {
    if triangles.len() > MOST_TRIANGLES {
        return Err(CombineError::Limit { second });
    }
    points.spend(triangles.len())?;
    let mut mesh = Mesh::default();
    let mut sides: Vec<(Edge, bool)> = Vec::new();
    // The number of each corner given, once a triangle has it.
    let mut known: Vec<Option<u32>> = vec![None; positions.len()];
    let mut six_volumes = 0.0;
    let origin = triangles
        .first()
        .and_then(|t| positions.get(t[0] as usize))
        .copied();
    let [ox, oy, oz] = origin.unwrap_or_default();
    for (i, t) in triangles.iter().enumerate() {
        pace(i, cancel)?;
        let mut ids = [0u32; 3];
        for (id, corner) in ids.iter_mut().zip(t) {
            let known = known
                .get_mut(*corner as usize)
                .ok_or(CombineError::Invalid)?;
            if let Some(found) = known {
                *id = *found;
                continue;
            }
            let p = positions
                .get(*corner as usize)
                .ok_or(CombineError::Invalid)?;
            if !p.iter().all(|x| x.is_finite()) {
                return Err(CombineError::Invalid);
            }
            // Adding 0 makes the two zeros one.
            let p = p.map(|x| x + 0.0);
            let next = u32::try_from(points.near.len()).map_err(|_| CombineError::Internal)?;
            *id = *numbers.entry(p.map(f64::to_bits)).or_insert(next);
            if *id == next {
                points.near.push(p);
                points.exact.push(None);
            }
            *known = Some(*id);
        }
        let [a, b, c] = ids;
        if a == b || b == c || c == a {
            continue;
        }
        sides.extend(edges(ids).map(|e| (undirected(e), e == undirected(e))));
        let [[ax, ay, az], [bx, by, bz], [cx, cy, cz]] = points.corners(ids)?;
        let (ax, ay, az) = (ax - ox, ay - oy, az - oz);
        let (bx, by, bz) = (bx - ox, by - oy, bz - oz);
        let (cx, cy, cz) = (cx - ox, cy - oy, cz - oz);
        six_volumes +=
            ax * (by * cz - bz * cy) + ay * (bz * cx - bx * cz) + az * (bx * cy - by * cx);
        mesh.triangles.push(ids);
        mesh.sources
            .push(u32::try_from(i).map_err(|_| CombineError::Internal)?);
    }
    stop(cancel)?;
    if let Err([a, _]) = matched(sides) {
        let at = points.near(a)?;
        return Err(CombineError::Open { second, at });
    }
    if six_volumes < 0.0 {
        for t in &mut mesh.triangles {
            let [a, b, c] = *t;
            *t = [a, c, b];
        }
    }
    Ok(mesh)
}

/// The number of edges of more than two triangles, or the first edge that does not have as many
/// triangles one way as the other.
fn matched(mut sides: Vec<(Edge, bool)>) -> std::result::Result<usize, Edge> {
    sides.sort_unstable();
    let mut touching = 0;
    for run in sides.chunk_by(|(e, _), (f, _)| e == f) {
        if let Some((edge, _)) = run.first() {
            if 2 * run.iter().filter(|(_, up)| *up).count() != run.len() {
                return Err(*edge);
            }
        }
        touching += usize::from(run.len() > 2);
    }
    Ok(touching)
}

/// The largest side a triangle shows along an axis, and its turn seen so; `None` for no area.
fn view(t: Tri, points: &Points) -> Result<Option<(usize, i8)>> {
    let [a, b, c] = points.corners(t)?;
    let mut axes = [0usize, 1, 2].map(|axis| {
        let ([ax, ay], [bx, by], [cx, cy]) = (seen(a, axis), seen(b, axis), seen(c, axis));
        let turn = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
        (turn.abs(), axis)
    });
    axes.sort_by(|(x, i), (y, j)| y.total_cmp(x).then(i.cmp(j)));
    let [i, j, k] = t;
    for (_, axis) in axes {
        let sign = points.turn(i, j, k, axis)?;
        if sign != 0 {
            return Ok(Some((axis, sign)));
        }
    }
    Ok(None)
}

/// Take out the triangles with no area, changing nothing of the surface: such a triangle has one
/// corner on its long edge, so the triangle across that edge is split at this corner instead.
fn unfold(mesh: &mut Mesh, points: &Points, cancel: &mut dyn FnMut() -> bool) -> Result<()> {
    let mut flat = Vec::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        pace(i, cancel)?;
        if view(t, points)?.is_none() {
            flat.push(i);
        }
    }
    if flat.is_empty() {
        return Ok(());
    }
    let mut at: HashMap<Edge, Vec<usize>> = HashMap::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        pace(i, cancel)?;
        for edge in edges(t) {
            at.entry(edge).or_default().push(i);
        }
    }
    let mut gone = HashSet::new();
    let mut tries = flat.len().saturating_mul(16);
    while let Some(i) = flat.pop() {
        if tries == 0 {
            break;
        }
        tries -= 1;
        pace(tries, cancel)?;
        let Some(&t) = mesh.triangles.get(i) else {
            continue;
        };
        if gone.contains(&i) || view(t, points)?.is_some() {
            continue;
        }
        // Turn it so that `w` is the corner between the other two.
        let [a, b, c] = t;
        let [pa, pb, pc] = points.corners(t)?;
        let within = |p: P, q: P, r: P| {
            p.iter()
                .zip(&q)
                .zip(&r)
                .all(|((p, q), r)| p.min(*q) <= *r && *r <= p.max(*q))
        };
        let [u, v, w] = if within(pa, pb, pc) {
            [a, b, c]
        } else if within(pb, pc, pa) {
            [b, c, a]
        } else {
            [c, a, b]
        };
        let across = at
            .get(&[v, u])
            .and_then(|list| list.iter().copied().find(|&j| j != i));
        let Some(j) = across else {
            continue;
        };
        let Some(&other) = mesh.triangles.get(j) else {
            continue;
        };
        let Some(y) = other.into_iter().find(|&y| y != u && y != v) else {
            continue;
        };
        for (k, t) in [(i, t), (j, other)] {
            for edge in edges(t) {
                if let Some(list) = at.get_mut(&edge) {
                    points.spend(list.len())?;
                    list.retain(|&x| x != k);
                }
            }
        }
        if y == w {
            gone.extend([i, j]);
            continue;
        }
        let source = mesh.sources.get(j).copied().unwrap_or(0);
        for (k, t) in [(i, [u, y, w]), (j, [y, v, w])] {
            if let Some(slot) = mesh.triangles.get_mut(k) {
                *slot = t;
            }
            if let Some(slot) = mesh.sources.get_mut(k) {
                *slot = source;
            }
            for edge in edges(t) {
                at.entry(edge).or_default().push(k);
            }
            flat.push(k);
        }
    }
    let mut i = 0;
    mesh.triangles.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
    i = 0;
    mesh.sources.retain(|_| {
        i += 1;
        !gone.contains(&(i - 1))
    });
    Ok(())
}

/// Fill in [`Mesh::views`]. A triangle that still has no area folds the mesh onto itself.
fn look(mesh: &mut Mesh, points: &Points, cancel: &mut dyn FnMut() -> bool) -> Result<()> {
    mesh.views = spread(&mesh.triangles, cancel, &|_, &t, _| {
        view(t, points)?.ok_or(CombineError::Internal)
    })?;
    Ok(())
}

/// The triangles of `mesh` with those of `other`, which `tree` holds, that they may meet: their
/// boxes do, neither is wholly to one side of the other, and `also` holds of them.
#[allow(clippy::type_complexity)]
fn apart(
    mesh: &Mesh,
    tree: Option<&Bvh>,
    (other, points): (&Mesh, &Points),
    cancel: &mut dyn FnMut() -> bool,
    also: &(dyn Fn(u32, Tri, u32, Tri) -> Result<bool> + Sync),
) -> Result<Vec<(u32, u32)>> {
    let found = spread(&mesh.triangles, cancel, &|i, &s, cancel| {
        let mut near = Vec::new();
        visit(
            tree,
            Bounds::triangle(points.corners(s)?),
            cancel,
            &mut |j| near.push(j),
        )?;
        points.spend(near.len())?;
        let mut pairs = Vec::new();
        for (n, j) in near.into_iter().enumerate() {
            pace(n, cancel)?;
            let (t, ..) = other.triangle(j)?;
            if also(i, s, j, t)? && !points.beside(t, s)? && !points.beside(s, t)? {
                pairs.push((i, j));
            }
        }
        Ok(pairs)
    })?;
    Ok(found.into_iter().flatten().collect())
}

/// An index of the triangles by where they are; `None` for no triangles.
fn tree(mesh: &Mesh, points: &Points, cancel: &mut dyn FnMut() -> bool) -> Result<Option<Bvh>> {
    if mesh.triangles.is_empty() {
        return Ok(None);
    }
    let mut corners = Vec::new();
    for (n, &t) in mesh.triangles.iter().enumerate() {
        pace(n, cancel)?;
        corners.push(points.corners(t)?);
    }
    Bvh::new_with_cancel(corners.len(), |i| corners.get(i).copied(), &mut || cancel())
        .map(Some)
        .map_err(|e| failed(&e))
}

fn failed(error: &crate::SolidError) -> CombineError {
    if error.is_cancelled() {
        CombineError::Cancelled
    } else {
        CombineError::Internal
    }
}

/// The triangles whose box meets `bounds`.
fn visit(
    tree: Option<&Bvh>,
    bounds: Bounds,
    cancel: &mut dyn FnMut() -> bool,
    found: &mut dyn FnMut(u32),
) -> Result<()> {
    let Some(tree) = tree else {
        return Ok(());
    };
    let mut each = |id: usize| {
        if let Ok(id) = u32::try_from(id) {
            found(id);
        }
        Ok(false)
    };
    tree.any_overlapping_bounds(bounds, 0.0, &mut each, &mut || cancel())
        .map(|_| ())
        .map_err(|e| failed(&e))
}

/// What two triangles have in common.
struct Met {
    /// Each point both have, and where on the one and the other it is.
    at: Vec<(u32, Place, Place)>,
    /// The lines between those points that lie on both.
    lines: Vec<Edge>,
    /// They lie in one plane.
    flush: bool,
}

/// Where two triangles, each with the axis it is seen along, meet.
fn meet(
    points: &mut Points,
    (s, axis_s): (Tri, usize),
    (t, axis_t): (Tri, usize),
) -> Result<Option<Met>> {
    let sides = |plane: Tri, [x, y, z]: Tri, points: &Points| -> Result<[i8; 3]> {
        Ok([
            points.side(plane, x)?,
            points.side(plane, y)?,
            points.side(plane, z)?,
        ])
    };
    let of_s = sides(t, s, points)?;
    if of_s == [1; 3] || of_s == [-1; 3] {
        return Ok(None);
    }
    // A point both have, and where on each.
    let mut met: Vec<(u32, Place, Place)> = Vec::new();
    let mut note = |id: u32, on_s: Place, on_t: Place| {
        if !met.iter().any(|&(other, ..)| other == id) {
            met.push((id, on_s, on_t));
        }
    };
    let coplanar = of_s == [0; 3];
    let of_t = if coplanar {
        [0; 3]
    } else {
        sides(s, t, points)?
    };
    if of_t == [1; 3] || of_t == [-1; 3] {
        return Ok(None);
    }
    for (k, (id, side)) in s.into_iter().zip(of_s).enumerate() {
        if side == 0 {
            if let Some(on_t) = locate(points, t, axis_t, id)? {
                note(id, Place::Corner(k), on_t);
            }
        }
    }
    for (k, (id, side)) in t.into_iter().zip(of_t).enumerate() {
        if side == 0 {
            if let Some(on_s) = locate(points, s, axis_s, id)? {
                note(id, on_s, Place::Corner(k));
            }
        }
    }
    if coplanar {
        for (k, e) in edges(s).into_iter().enumerate() {
            for (l, f) in edges(t).into_iter().enumerate() {
                let ([p, q], [u, v]) = (e, f);
                let apart = points.turn(p, q, u, axis_s)? * points.turn(p, q, v, axis_s)? < 0
                    && points.turn(u, v, p, axis_s)? * points.turn(u, v, q, axis_s)? < 0;
                if apart {
                    let id = points.crossing(crossed(e, f), |points| {
                        let (p, q) = (points.exact(p)?, points.exact(q)?);
                        let (u, v) = (points.exact(u)?, points.exact(v)?);
                        let (dp, dq) = (area(&u, &v, &p, axis_s), area(&u, &v, &q, axis_s));
                        Ok(Point::between(&p, &dp, &q, &dq))
                    })?;
                    note(id, Place::Edge(k), Place::Edge(l));
                }
            }
        }
        let mut lines = Vec::new();
        for k in 0..3 {
            let on = |place: Place| {
                place == Place::Edge(k)
                    || place == Place::Corner(k)
                    || place == Place::Corner((k + 1) % 3)
            };
            pairs(met.iter().filter(|m| on(m.1)).map(|m| m.0), &mut lines);
            pairs(met.iter().filter(|m| on(m.2)).map(|m| m.0), &mut lines);
        }
        return Ok(Some(Met {
            at: met,
            lines,
            flush: true,
        }));
    }
    for (k, e) in edges(s).into_iter().enumerate() {
        let (x, y) = (of_s.get(k), of_s.get((k + 1) % 3));
        if let Some((id, on_t)) = pierce(points, e, (x, y), t)? {
            note(id, Place::Edge(k), on_t);
        }
    }
    for (k, e) in edges(t).into_iter().enumerate() {
        let (x, y) = (of_t.get(k), of_t.get((k + 1) % 3));
        if let Some((id, on_s)) = pierce(points, e, (x, y), s)? {
            note(id, on_s, Place::Edge(k));
        }
    }
    if met.is_empty() {
        return Ok(None);
    }
    let mut lines = Vec::new();
    pairs(met.iter().map(|m| m.0), &mut lines);
    Ok(Some(Met {
        at: met,
        lines,
        flush: false,
    }))
}

fn pairs(ids: impl Iterator<Item = u32>, lines: &mut Vec<Edge>) {
    let ids: Vec<u32> = ids.collect();
    for (n, &p) in ids.iter().enumerate() {
        lines.extend(ids.iter().skip(n + 1).map(|&q| undirected([p, q])));
    }
}

fn crossed(e: Edge, f: Edge) -> Key {
    let (e, f) = (undirected(e), undirected(f));
    Key::Edges(e.min(f), e.max(f))
}

/// Where `id`, a point of the plane of `t`, is on it.
fn locate(points: &Points, [a, b, c]: Tri, axis: usize, id: u32) -> Result<Option<Place>> {
    Ok(place([
        points.turn(a, b, id, axis)?,
        points.turn(b, c, id, axis)?,
        points.turn(c, a, id, axis)?,
    ]))
}

/// Where the edge `e`, whose ends are on these sides of `t`, passes through it.
fn pierce(
    points: &mut Points,
    e: Edge,
    sides: (Option<&i8>, Option<&i8>),
    t: Tri,
) -> Result<Option<(u32, Place)>> {
    let (Some(x), Some(y)) = sides else {
        return Err(CombineError::Internal);
    };
    if x * y >= 0 {
        return Ok(None);
    }
    let ([p, q], [a, b, c]) = (e, t);
    let past = [
        points.side([p, q, a], b)?,
        points.side([p, q, b], c)?,
        points.side([p, q, c], a)?,
    ];
    let Some(on) = place(past) else {
        return Ok(None);
    };
    let key = match on {
        Place::Corner(k) => {
            return Ok(t.get(k).map(|&id| (id, on)));
        }
        Place::Edge(k) => crossed(e, *edges(t).get(k).ok_or(CombineError::Internal)?),
        Place::Inside => {
            let mut corners = t;
            corners.sort_unstable();
            Key::Face(undirected(e), corners)
        }
    };
    let id = points.crossing(key, |points| {
        let (p, q) = (points.exact(p)?, points.exact(q)?);
        let (a, b, c) = (points.exact(a)?, points.exact(b)?, points.exact(c)?);
        let (dp, dq) = (volume(&a, &b, &c, &p), volume(&a, &b, &c, &q));
        Ok(Point::between(&p, &dp, &q, &dq))
    })?;
    Ok(Some((id, on)))
}

/// The triangles of a mesh split where the other one meets it, each with the triangle it is a
/// piece of, and the edges on the other mesh.
type Pieces = (Vec<(Tri, u32)>, Vec<Edge>);

fn split(mesh: &Mesh, points: &Points, cancel: &mut dyn FnMut() -> bool) -> Result<Pieces> {
    let none = BTreeSet::new();
    let made = spread_heavy(&mesh.triangles, cancel, &|i, &t, cancel| {
        let (_, axis, sign) = mesh.triangle(i)?;
        let cuts = mesh.cuts.get(&i);
        let mut ids: BTreeSet<u32> = cuts.iter().flat_map(|c| &c.points).copied().collect();
        for edge in edges(t) {
            ids.extend(mesh.on_edges.get(&undirected(edge)).into_iter().flatten());
        }
        let wanted = cuts.map_or(&none, |c| &c.lines);
        if ids.is_empty() && wanted.is_empty() {
            return Ok(None);
        }
        stop(cancel)?;
        match patch::split(points, t, (axis, sign), &ids, wanted.iter(), cancel) {
            Ok(found) => Ok(Some(found)),
            // Lines cross where no point is known, or two points are one.
            Err(patch::Trouble::Crossing) => Err(CombineError::Internal),
            Err(patch::Trouble::Error(e)) => Err(e),
        }
    })?;
    let (mut pieces, mut lines) = (Vec::new(), Vec::new());
    stop(cancel)?;
    for ((i, &t), found) in (0u32..).zip(&mesh.triangles).zip(made) {
        if let Some((triangles, fixed)) = found {
            pieces.extend(triangles.into_iter().map(|t| (t, i)));
            lines.extend(fixed);
        } else {
            pieces.push((t, i));
        }
    }
    Ok((pieces, lines))
}

/// Where a piece is as the other mesh sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Outside,
    Within,
    /// On its surface, facing the same way.
    With,
    /// On its surface, facing it.
    Against,
}

/// The side each piece is on. Pieces joined by an edge that is not on the other mesh are on one
/// side of it, so one of them is asked for all.
fn sort(
    mesh: &Mesh,
    pieces: &[(Tri, u32)],
    lines: &[Edge],
    other: (&Mesh, Option<&Bvh>),
    points: &Points,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Vec<Side>> {
    let mut group = groups(pieces, lines, |_| true, cancel)?;
    let mut sides: Vec<Side> = Vec::new();
    for (n, &(t, i)) in pieces.iter().enumerate() {
        pace(n, cancel)?;
        let first = root(&mut group, n);
        let side = if first < n {
            *sides.get(first).ok_or(CombineError::Internal)?
        } else {
            stop(cancel)?;
            side(mesh, t, i, other, points, cancel)?
        };
        sides.push(side);
    }
    Ok(sides)
}

/// The pieces, each with a lower one of its group or itself: those side by side at an edge that is
/// not of the `lines`, which are in order, and has a number of pieces that `joins`.
fn groups(
    pieces: &[(Tri, u32)],
    lines: &[Edge],
    joins: impl Fn(usize) -> bool,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Vec<usize>> {
    let mut shared: Vec<(Edge, usize)> = Vec::new();
    for (n, &(t, _)) in pieces.iter().enumerate() {
        pace(n, cancel)?;
        shared.extend(edges(t).map(|e| (undirected(e), n)));
    }
    shared.sort_unstable();
    stop(cancel)?;
    let mut group: Vec<usize> = (0..pieces.len()).collect();
    for (n, run) in shared.chunk_by(|(e, _), (f, _)| e == f).enumerate() {
        pace(n, cancel)?;
        let Some((edge, first)) = run.first() else {
            continue;
        };
        if !joins(run.len()) || lines.binary_search(edge).is_ok() {
            continue;
        }
        for (_, n) in run {
            let (m, n) = (root(&mut group, *first), root(&mut group, *n));
            if let Some(slot) = group.get_mut(m.max(n)) {
                *slot = m.min(n);
            }
        }
    }
    Ok(group)
}

/// The first of the group `n` is in, always its lowest.
fn root(group: &mut [usize], mut n: usize) -> usize {
    while let Some(&up) = group.get(n) {
        if up == n {
            break;
        }
        let next = group.get(up).copied().unwrap_or(up);
        if let Some(slot) = group.get_mut(n) {
            *slot = next;
        }
        n = next;
    }
    n
}

fn side(
    mesh: &Mesh,
    [p, q, r]: Tri,
    i: u32,
    (other, tree): (&Mesh, Option<&Bvh>),
    points: &Points,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Side> {
    let (p, q, r) = (points.exact(p)?, points.exact(q)?, points.exact(r)?);
    let middle = Point::middle([&p, &q, &r]);
    let (own, _, _) = mesh.triangle(i)?;
    let mut on = None;
    let flush = mesh.cuts.get(&i).map_or(&[][..], |c| &c.flush);
    points.spend(flush.len())?;
    for (n, &j) in flush.iter().enumerate() {
        pace(n, cancel)?;
        let (_, axis, sign) = other.triangle(j)?;
        if covers(other, j, points, &middle)? {
            if on.is_some() {
                // The other mesh lies on itself there.
                return Err(CombineError::Internal);
            }
            let [x, y, z] = own;
            let with = points.turn(x, y, z, axis)? == sign;
            on = Some(if with { Side::With } else { Side::Against });
        }
    }
    if let Some(side) = on {
        return Ok(side);
    }
    let mut leaves = 0;
    ray(other, tree, points, &middle, cancel, &mut |_, facing| {
        leaves += facing;
    })?;
    Ok(if leaves == 0 {
        Side::Outside
    } else {
        Side::Within
    })
}

/// Whether `p`, a point of the plane of the triangle `j`, is inside it.
fn covers(mesh: &Mesh, j: u32, points: &Points, p: &Point) -> Result<bool> {
    let ([a, b, c], axis, sign) = mesh.triangle(j)?;
    let (a, b, c) = (points.exact(a)?, points.exact(b)?, points.exact(c)?);
    let inside = |u: &Point, v: &Point| wide_sign(&area(u, v, p, axis)) == sign;
    Ok(inside(&a, &b) && inside(&b, &c) && inside(&c, &a))
}

/// The triangles a ray along +x from `middle` passes, each with 1 where the ray leaves the mesh by
/// it and -1 where it enters. One in whose plane `middle` lies is told as `passes` 0.
fn ray(
    mesh: &Mesh,
    tree: Option<&Bvh>,
    points: &Points,
    middle: &Point,
    cancel: &mut dyn FnMut() -> bool,
    passes: &mut dyn FnMut(u32, i32),
) -> Result<()> {
    let [x, y, z] = &middle.at;
    let round = |w: &Wide| {
        w.over(&middle.over, points.step)
            .ok_or(CombineError::Internal)
    };
    let from = [round(x)?, round(y)?, round(z)?];
    let slack = from.map(|x| x.abs() * 1.0e-14 + f64::MIN_POSITIVE);
    let ([x, y, z], [dx, dy, dz]) = (from, slack);
    let ray = Bounds::triangle([[x - dx, y - dy, z - dz], [f64::MAX, y + dy, z + dz], from]);
    let mut near = Vec::new();
    visit(tree, ray, cancel, &mut |j| near.push(j))?;
    points.spend(near.len())?;
    for (n, j) in near.into_iter().enumerate() {
        pace(n, cancel)?;
        let ([a, b, c], ..) = mesh.triangle(j)?;
        let turns = [
            shifted_turn(points, a, b, middle, from)?,
            shifted_turn(points, b, c, middle, from)?,
            shifted_turn(points, c, a, middle, from)?,
        ];
        let facing = if turns == [1; 3] {
            1
        } else if turns == [-1; 3] {
            -1
        } else {
            continue;
        };
        let (a, b, c) = (points.exact(a)?, points.exact(b)?, points.exact(c)?);
        match i32::from(wide_sign(&volume(&a, &b, &c, middle))) * facing {
            0 => passes(j, 0),
            s if s < 0 => passes(j, facing),
            _ => {}
        }
    }
    Ok(())
}

/// The turn from `a` to `b` to `p`, seen along x, with `p` moved by a step too small to measure
/// in y and one far smaller again in z: 0 only where `a` and `b` are seen as one point. So a ray
/// through an edge or a corner passes exactly one of the triangles around it.
fn shifted_turn(points: &Points, a: u32, b: u32, p: &Point, near: P) -> Result<i8> {
    let ([_, ay, az], [_, by, bz]) = (points.near(a)?, points.near(b)?);
    if let Some(sign) = near_turn(points.near(a)?, points.near(b)?, near, 0) {
        return Ok(sign);
    }
    let turn = wide_sign(&area(&points.exact(a)?, &points.exact(b)?, p, 0));
    let order = |x: f64, y: f64| i8::from(x < y) - i8::from(x > y);
    Ok(match (turn, order(bz, az), order(ay, by)) {
        (0, 0, z) => z,
        (0, y, _) => y,
        (turn, ..) => turn,
    })
}

/// The kept pieces as a mesh: coordinates rounded, points that round to one made one, what has
/// no width left taken out.
fn write(
    points: &Points,
    kept: &[(Tri, (bool, u32))],
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Combined> {
    let mut places: HashMap<[u64; 3], u32> = HashMap::new();
    let mut positions = Vec::new();
    let mut triangles: Vec<(Tri, (bool, u32))> = Vec::new();
    let mut known: Vec<Option<u32>> = vec![None; points.near.len()];
    for (n, &(t, source)) in kept.iter().enumerate() {
        pace(n, cancel)?;
        let mut ids = [0u32; 3];
        for (id, old) in ids.iter_mut().zip(t) {
            let known = known.get_mut(old as usize).ok_or(CombineError::Internal)?;
            if let Some(found) = known {
                *id = *found;
                continue;
            }
            let p = points.near(old)?.map(|x| x + 0.0);
            let next = u32::try_from(positions.len()).map_err(|_| CombineError::Internal)?;
            *id = *places.entry(p.map(f64::to_bits)).or_insert(next);
            if *id == next {
                positions.push(p);
            }
            *known = Some(*id);
        }
        let [a, b, c] = ids;
        if a != b && b != c && c != a {
            triangles.push((ids, source));
        }
    }
    // One name for corners that rounding alone tells apart. Each edge keeps as many triangles
    // one way as the other, whatever corners become one, so a closed mesh stays closed.
    let largest = positions
        .iter()
        .flatten()
        .fold(0.0, |m: f64, x: &f64| m.max(x.abs()));
    let noise = largest * NOISE;
    if noise > 0.0 {
        let ((welded, _), became) =
            weld_mapped(&positions, &[], noise, cancel).map_err(|why| match why {
                Refusal::Limit => CombineError::Cancelled,
                _ => CombineError::Internal,
            })?;
        positions = welded;
        for (t, _) in &mut triangles {
            for id in t {
                *id = *became.get(*id as usize).ok_or(CombineError::Internal)?;
            }
        }
        triangles.retain(|&([a, b, c], _)| a != b && b != c && c != a);
    }
    stop(cancel)?;
    // Two triangles rounded onto each other, back to back.
    let mut ordered = Vec::new();
    for (n, &([a, b, c], _)) in triangles.iter().enumerate() {
        let mut key = [a, b, c];
        key.sort_unstable();
        let [x, y, _] = key;
        ordered.push((key, n, [[a, b], [b, c], [c, a]].contains(&[x, y])));
    }
    stop(cancel)?;
    ordered.sort_unstable();
    stop(cancel)?;
    // Of those on the same corners, as many stay as face one way more often than the other.
    let mut stays = vec![true; triangles.len()];
    for run in ordered.chunk_by(|(s, ..), (t, ..)| s == t) {
        let up = run.iter().filter(|(_, _, up)| *up).count();
        let down = run.len() - up;
        let mut left = up.abs_diff(down);
        for &(_, n, faces) in run {
            let stay = faces == (up > down) && left > 0;
            left -= usize::from(stay);
            if let Some(slot) = stays.get_mut(n) {
                *slot = stay;
            }
        }
    }
    let mut out = Combined::default();
    let mut used: Vec<Option<u32>> = vec![None; positions.len()];
    let mut sides = Vec::new();
    let staying = triangles.iter().zip(stays).filter(|(_, stays)| *stays);
    for (n, (&(t, source), _)) in staying.enumerate() {
        pace(n, cancel)?;
        let mut ids = [0u32; 3];
        for (id, old) in ids.iter_mut().zip(t) {
            let used = used.get_mut(old as usize).ok_or(CombineError::Internal)?;
            *id = if let Some(found) = used {
                *found
            } else {
                let next =
                    u32::try_from(out.positions.len()).map_err(|_| CombineError::Internal)?;
                out.positions
                    .push(*positions.get(old as usize).ok_or(CombineError::Internal)?);
                *used = Some(next);
                next
            };
        }
        sides.extend(edges(ids).map(|e| (undirected(e), e == undirected(e))));
        out.triangles.push(ids);
        out.sources.push(source);
    }
    stop(cancel)?;
    out.touching = matched(sides).map_err(|_| CombineError::Internal)?;
    if out.touching > 0 {
        clean::walls(&mut out, 4.0 * noise, cancel)?;
    }
    widen(&mut out, noise, points, cancel)?;
    stop(cancel)?;
    Ok(out)
}

/// The longest side of a triangle first, with how far its third corner is from that side.
fn longest_first(positions: &[P], [a, b, c]: Tri) -> Result<(Tri, f64)> {
    let at = |i: u32| {
        let p = positions.get(i as usize).ok_or(CombineError::Internal)?;
        Ok(crate::math::Vec3::from(*p))
    };
    let (p, q, r) = (at(a)?, at(b)?, at(c)?);
    let sides = [p.distance(q), q.distance(r), r.distance(p)];
    let longest = sides.iter().fold(0.0, |m: f64, x| m.max(*x));
    let turned = match sides.iter().position(|x| *x == longest) {
        Some(1) => [b, c, a],
        Some(2) => [c, a, b],
        _ => [a, b, c],
    };
    let width = if longest > 0.0 {
        (q - p).cross(r - p).length() / longest
    } else {
        0.0
    };
    Ok((turned, width))
}

/// Take out the triangles no wider than `noise`: one whose corner `c` lies on its side `ab` gives
/// that side up, and the triangle `bad` across it becomes `adc` and `dbc`. No corner moves and no
/// side opens. One that cannot be turned so stays.
fn widen(
    mesh: &mut Combined,
    noise: f64,
    points: &Points,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<()> {
    let mut thin = Vec::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        pace(i, cancel)?;
        if longest_first(&mesh.positions, t)?.1 <= noise {
            thin.push(i);
        }
    }
    if thin.is_empty() {
        return Ok(());
    }
    // The triangle along each side, by the way it runs; none where several do.
    let mut along: HashMap<Edge, Option<usize>> = HashMap::new();
    for (i, &t) in mesh.triangles.iter().enumerate() {
        pace(i, cancel)?;
        for side in edges(t) {
            along
                .entry(side)
                .and_modify(|n| *n = None)
                .or_insert(Some(i));
        }
    }
    // One thin triangle may lie on another: each round frees those beside a wide one.
    loop {
        let before = thin.len();
        points.spend(before)?;
        stop(cancel)?;
        let mut left = Vec::new();
        for (n, i) in thin.into_iter().enumerate() {
            pace(n, cancel)?;
            let t = *mesh.triangles.get(i).ok_or(CombineError::Internal)?;
            let ([a, b, c], _) = longest_first(&mesh.positions, t)?;
            let alone = |side: Edge| along.get(&side).copied().flatten();
            let across = alone([b, a]).filter(|_| alone([a, b]) == Some(i));
            let turned = match across {
                Some(j) => {
                    let other = *mesh.triangles.get(j).ok_or(CombineError::Internal)?;
                    let d = other.into_iter().find(|v| *v != a && *v != b);
                    let d = d.ok_or(CombineError::Internal)?;
                    let (one, two) = ([a, d, c], [d, b, c]);
                    let free =
                        c != d && !along.contains_key(&[c, d]) && !along.contains_key(&[d, c]);
                    let wide = free
                        && longest_first(&mesh.positions, one)?.1 > noise
                        && longest_first(&mesh.positions, two)?.1 > noise;
                    wide.then_some((j, one, two))
                }
                None => None,
            };
            let Some((j, one, two)) = turned else {
                left.push(i);
                continue;
            };
            along.remove(&[a, b]);
            along.remove(&[b, a]);
            let source = *mesh.sources.get(j).ok_or(CombineError::Internal)?;
            for (n, t) in [(i, one), (j, two)] {
                *mesh.triangles.get_mut(n).ok_or(CombineError::Internal)? = t;
                *mesh.sources.get_mut(n).ok_or(CombineError::Internal)? = source;
                for side in edges(t) {
                    // A side several triangles run along stays without a triangle of its own.
                    if along.get(&side) != Some(&None) {
                        along.insert(side, Some(n));
                    }
                }
            }
        }
        if left.is_empty() || left.len() == before {
            return Ok(());
        }
        thin = left;
    }
}
