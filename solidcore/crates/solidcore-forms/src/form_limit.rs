//! The limit surface of an editable Catmull–Clark cage as cells that enclose it: what a proof
//! about the whole surface (its clearance from a body, [`crate::form_clearance`]) is made on.
//!
//! **A face's ring encloses its surface.** Every rule of [`step_points`] is a weighted mean with
//! weights that are not negative and add up to 1: a face's centroid; an edge point, smooth, on a
//! boundary or a semi-sharp blend of the two; a vertex point on a crease, at a corner, a blend of
//! two rules, or smooth (for valence 2 the term `p (n - 3)` is cancelled by the midpoints, which
//! hold `p`). Every vertex of a child face's ring (the faces that touch it) is made from vertices
//! of its parent's ring. So the hulls of the rings are nested, and the limit surface over a face
//! lies in the hull of its ring's control points, at every level, at every valence and next to
//! creases and boundaries.
//!
//! **A regular ring is one patch.** Where the ring is a smooth 4 x 4 grid the surface over its
//! middle face is a bicubic Bézier patch ([`regular_bezier`]), whose own 16 points enclose it more
//! closely. It is halved by de Casteljau's algorithm.
//!
//! A [`Cell`] is one or the other, with a bound on the rounding its control points carry. A ring
//! splits into the cells of its face's children, a patch into two halves: no point of the surface
//! is lost. Around an extraordinary vertex each split leaves patches and one smaller ring, so
//! such a place needs no rule of its own.
//!
//! Upstream: none. No recursion: the caller splits cells one at a time.

use solidcore_kernel::sort::{btree_map_from, CollectBTree as _};
use std::collections::{BTreeMap, BTreeSet};

use crate::form_subdivision::{
    decay_sharpness, is_sharpness, regular_bezier, regular_net, smooth_limit, step_faces,
    step_points, StepEdge, MAX_STEP_FACES, MAX_STEP_POINTS,
};
use solidcore_kernel::eval::query::{halves as bezier_halves, HALVING_UNDERFLOW};
use solidcore_kernel::eval::vec::VecExt;
use solidcore_kernel::geom::certified::gamma;
use solidcore_kernel::{Result, SolidError, Vec3};

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input("Form limit surface", reason)
}

/// Refuses a sharpness that [`step_points`] does not take.
fn sharpnesses_checked<'a>(mut all: impl Iterator<Item = &'a f64>) -> Result<()> {
    if all.any(|&s| !is_sharpness(s)) {
        return Err(bad("a crease's sharpness is not between 0 and 10"));
    }
    Ok(())
}

/// A control cage: its points, its faces and its creases, as the subdivision rules read them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControlCage {
    /// Control points in millimetres.
    pub points: Vec<Vec3>,
    /// Faces as cycles of point indices, wound alike.
    pub faces: Vec<Vec<usize>>,
    /// Sharpness of the creased edges, by their ends, the smaller index first.
    pub edges: BTreeMap<[usize; 2], f64>,
    /// Sharpness of the creased vertices.
    pub vertices: BTreeMap<usize, f64>,
    /// How far each coordinate of a control point may be from its exact value.
    pub error: f64,
}

/// Which faces and edges of a cage touch which: edges in the order the faces name them, each with
/// its sharpness. A cage whose faces or edge creases change needs new links; its points can move.
#[derive(Clone, Debug)]
pub struct Links {
    edges: Vec<StepEdge>,
    lookup: BTreeMap<[usize; 2], usize>,
    incident: Vec<Vec<usize>>,
    around: Vec<Vec<usize>>,
}

impl Links {
    /// The faces that have any of `points` as a corner.
    fn touching<'a>(&self, points: impl IntoIterator<Item = &'a usize>) -> BTreeSet<usize> {
        let around = points.into_iter().filter_map(|&v| self.around.get(v));
        around.flatten().copied().collect_btree_set()
    }

    /// The points of every ring of `faces`: those the surface over them is made of.
    #[must_use]
    pub fn ring_points(&self, cage: &ControlCage, faces: &[usize]) -> BTreeSet<usize> {
        cage.corners(&self.touching(&cage.corners(faces)))
    }

    /// The faces whose surface moves with any of `points`: those whose ring has one of them.
    #[must_use]
    pub fn moved_faces(&self, cage: &ControlCage, points: &BTreeSet<usize>) -> Vec<usize> {
        let touched = cage.corners(&self.touching(points));
        self.touching(&touched).into_iter().collect()
    }

    /// The first face of each connected part of `faces`, joined by edges.
    #[must_use]
    pub fn parts(&self, faces: &[usize]) -> Vec<usize> {
        let mut left: BTreeSet<usize> = faces.iter().copied().collect_btree_set();
        let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for edge in &self.edges {
            if let [Some(a), Some(b)] = edge.faces {
                beside.entry(a).or_default().push(b);
                beside.entry(b).or_default().push(a);
            }
        }
        let mut out = Vec::new();
        while let Some(first) = left.pop_first() {
            out.push(first);
            let mut reached = vec![first];
            while let Some(face) = reached.pop() {
                for &next in beside.get(&face).into_iter().flatten() {
                    if left.remove(&next) {
                        reached.push(next);
                    }
                }
            }
        }
        out
    }
}

fn key(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}

/// The largest coordinate of `points`.
pub(crate) fn largest(points: &[Vec3]) -> f64 {
    let all = points.iter().flat_map(|p| p.to_array());
    all.fold(0.0_f64, |m, x| m.max(x.abs()))
}

/// A face's sides, `(from, to)` in its cycle's order.
fn sides(face: &[usize]) -> impl Iterator<Item = (usize, usize)> + '_ {
    face.iter()
        .copied()
        .zip(face.iter().copied().cycle().skip(1))
        .take(face.len())
}

impl ControlCage {
    /// The cage placed by a frame: its point `(x, y, z)` goes to
    /// `origin + x axes[0] + y axes[1] + z axes[2]`, and what that rounds into its error.
    #[must_use]
    pub fn placed(mut self, origin: Vec3, axes: [Vec3; 3]) -> Self {
        let [along_x, along_y, along_z] = axes;
        let [a, b, c] = axes.map(|axis| largest(&[axis]));
        let mut size = 0.0_f64;
        for p in &mut self.points {
            let [x, y, z] = p.to_array();
            *p = origin + along_x * x + along_y * y + along_z * z;
            size = size.max(x.abs() * a + y.abs() * b + z.abs() * c);
        }
        // A term of a coordinate rounds at most four times: in its product and in three sums. So
        // the coordinate is within gamma_4 of its terms' sizes together, which `size` and the
        // origin bound but for their own roundings, no more than five; gamma_10 covers both.
        // What a point was off before goes along the three axes.
        self.error =
            self.error * (a + b + c) * (1.0 + gamma(4)) + gamma(10) * (largest(&[origin]) + size);
        self
    }

    /// The corners of `faces`.
    fn corners<'a>(&self, faces: impl IntoIterator<Item = &'a usize>) -> BTreeSet<usize> {
        let faces = faces.into_iter().filter_map(|&f| self.faces.get(f));
        faces.flatten().copied().collect_btree_set()
    }

    /// The first face of the refined cage that came from `face`; the others follow it, one a
    /// corner.
    fn first_child(&self, face: usize) -> usize {
        self.faces.iter().take(face).map(Vec::len).sum()
    }

    /// Refuses a crease whose sharpness [`step_points`] does not take: one that is not a number
    /// is neither sharp nor smooth, and a cell must not take the cage for a smooth patch where a
    /// step of it is refused.
    ///
    /// # Errors
    /// `InvalidInput` for a sharpness that is not finite or outside `0..=10`.
    pub(crate) fn creases_checked(&self) -> Result<()> {
        sharpnesses_checked(self.edges.values().chain(self.vertices.values()))
    }

    /// The cage's links.
    ///
    /// # Errors
    /// `InvalidInput` for a cage past the limits of [`crate::form_subdivision`], an index past
    /// the points, a point that is not finite, a sharpness [`step_points`] does not take (not
    /// finite, or outside `0..=10`), or an edge more than two faces share.
    pub fn links(&self) -> Result<Links> {
        if self.points.len() > MAX_STEP_POINTS || self.faces.len() > MAX_STEP_FACES {
            return Err(bad("the cage has too many points or faces"));
        }
        if self.points.iter().any(|p| !p.is_finite()) {
            return Err(bad("a control point is not finite"));
        }
        self.creases_checked()?;
        let mut links = Links {
            edges: Vec::new(),
            lookup: BTreeMap::new(),
            incident: vec![Vec::new(); self.points.len()],
            around: vec![Vec::new(); self.points.len()],
        };
        for (id, face) in self.faces.iter().enumerate() {
            for (a, b) in sides(face) {
                links
                    .around
                    .get_mut(a)
                    .ok_or_else(|| bad("a face names a point the cage does not have"))?
                    .push(id);
                let ends = key(a, b);
                if let Some(edge) = links
                    .lookup
                    .get(&ends)
                    .and_then(|&edge| links.edges.get_mut(edge))
                {
                    if edge.faces[1].is_some() {
                        return Err(bad("more than two faces share an edge"));
                    }
                    edge.faces[1] = Some(id);
                    continue;
                }
                let edge = links.edges.len();
                links.lookup.insert(ends, edge);
                links.edges.push(StepEdge {
                    vertices: ends,
                    faces: [Some(id), None],
                    sharpness: self.edges.get(&ends).copied().unwrap_or(0.0),
                });
            }
        }
        for (id, edge) in links.edges.iter().enumerate() {
            for v in edge.vertices {
                links
                    .incident
                    .get_mut(v)
                    .ok_or_else(|| bad("a face names a point the cage does not have"))?
                    .push(id);
            }
        }
        Ok(links)
    }

    /// Where [`Self::step`] puts its points if the cage's own are at `points`.
    fn stepped(&self, links: &Links, points: &[Vec3]) -> Result<Vec<Vec3>> {
        let corners: Vec<f64> = (0..points.len())
            .map(|v| self.vertices.get(&v).copied().unwrap_or(0.0))
            .collect();
        step_points(points, &self.faces, &links.edges, &links.incident, &corners)
    }

    /// The cage refined once by the rules of [`step_points`]: the old vertices first, then one
    /// vertex an edge, then one a face.
    ///
    /// # Errors
    /// Those of [`step_points`].
    pub fn step(&self, links: &Links) -> Result<Self> {
        let points = self.stepped(links, &self.points)?;
        let count = self.points.len();
        let edge = |a, b| links.lookup.get(&key(a, b)).copied();
        let faces = step_faces(&self.faces, count, links.edges.len(), edge)?;
        let mut edges = BTreeMap::new();
        for (&[a, b], &sharpness) in &self.edges {
            let left = decay_sharpness(sharpness);
            if left > 0.0 {
                let middle = count + edge(a, b).ok_or_else(|| bad("a crease is not on an edge"))?;
                edges.insert(key(a, middle), left);
                edges.insert(key(b, middle), left);
            }
        }
        let vertices = self
            .vertices
            .iter()
            .map(|(&v, &sharpness)| (v, decay_sharpness(sharpness)))
            .filter(|&(_, left)| left > 0.0)
            .collect();
        // the weights' magnitudes add up to at most 3 (a vertex of valence 2)
        let rounding = gamma(STEP_ROUNDINGS) * 3.0 * (largest(&self.points) + self.error);
        Ok(Self {
            points,
            faces,
            edges,
            vertices,
            error: self.error + rounding,
        })
    }

    /// The grid of controls around `face` when the surface over it is one patch ([`regular_net`]).
    /// The links can be older than the cage, so the sharpness of the face's corners, all a
    /// patch reads of the cage's creases, is asked again here. (An edge's is the links' own.)
    ///
    /// # Errors
    /// `InvalidInput` for a corner whose sharpness [`step_points`] does not take.
    fn net(&self, links: &Links, face: usize) -> Result<Option<[usize; 16]>> {
        let corners = self.faces.get(face).into_iter().flatten();
        sharpnesses_checked(corners.filter_map(|v| self.vertices.get(v)))?;
        let sharp = |v: usize| self.vertices.get(&v).is_some_and(|&s| s > 0.0);
        let (edges, incident) = (&links.edges, &links.incident);
        Ok(regular_net(&self.faces, edges, incident, sharp, face))
    }

    /// The ring of `face` as a cage of its own, and for each of its points the one of `self` it
    /// is. A vertex the face does not have can be met by faces of the ring that do not touch each
    /// other there; each group of them gets its own copy, so every fan is whole. Such a vertex's
    /// refined position is wrong (its other faces are missing), and no child of `face` has it in
    /// its ring.
    fn ring(&self, links: &Links, face: usize) -> Result<(Ring, Vec<usize>)> {
        let corners = self
            .faces
            .get(face)
            .ok_or_else(|| bad("no such face in the cage"))?;
        let ring = links.touching(corners);
        // the group of ring faces each face belongs to at each of its vertices: the lowest face
        // of those joined to it there by edges
        let group = |v: usize, from: usize| -> usize {
            let mut reached = vec![from];
            let mut next = 0;
            while let Some(&f) = reached.get(next) {
                next += 1;
                for edge in links.incident.get(v).into_iter().flatten() {
                    let Some(edge) = links.edges.get(*edge) else {
                        continue;
                    };
                    if let [Some(x), Some(y)] = edge.faces {
                        for (near, far) in [(x, y), (y, x)] {
                            if near == f && ring.contains(&far) && !reached.contains(&far) {
                                reached.push(far);
                            }
                        }
                    }
                }
            }
            reached.into_iter().min().unwrap_or(from)
        };
        let mut local: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut cage = Self {
            error: self.error,
            ..Self::default()
        };
        let mut ids = Vec::new();
        let mut own = None;
        for &f in &ring {
            if f == face {
                own = Some(cage.faces.len());
            }
            let mut cycle = Vec::new();
            for &v in self.faces.get(f).into_iter().flatten() {
                let at = if corners.contains(&v) {
                    usize::MAX
                } else {
                    group(v, f)
                };
                let fresh = ids.len();
                let id = *local.entry((v, at)).or_insert(fresh);
                if id == fresh {
                    ids.push(v);
                    cage.points.push(
                        self.points
                            .get(v)
                            .copied()
                            .ok_or_else(|| bad("a face names a point the cage does not have"))?,
                    );
                    if let Some(&sharpness) = self.vertices.get(&v) {
                        cage.vertices.insert(id, sharpness);
                    }
                }
                cycle.push(id);
            }
            for (a, b) in sides(&cycle) {
                let (Some(&p), Some(&q)) = (ids.get(a), ids.get(b)) else {
                    continue;
                };
                if let Some(&sharpness) = self.edges.get(&key(p, q)) {
                    cage.edges.insert(key(a, b), sharpness);
                }
            }
            cage.faces.push(cycle);
        }
        let face = own.ok_or_else(|| bad("a face is missing from its own ring"))?;
        Ok((Ring { cage, face }, ids))
    }
}

/// A face and the faces that touch it, as a cage of their own.
#[derive(Clone, Debug)]
pub struct Ring {
    cage: ControlCage,
    face: usize,
}

/// What a cell's control points are.
#[derive(Clone, Debug)]
pub enum Shape {
    /// A bicubic Bézier patch's, U fastest: the surface is the patch.
    Patch(Box<[Vec3; 16]>),
    /// A face's ring's: the surface is the part over that face.
    Ring(Box<Ring>),
}

/// How a cell is cut out of the one it was split from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cut {
    /// The child at this corner of a ring's face.
    Corner(u8),
    /// A half of a patch across U, the upper one when true.
    U(bool),
    /// A half of a patch across V, the upper one when true.
    V(bool),
}

/// A piece of the limit surface, enclosed by the hull of its control points.
#[derive(Clone, Debug)]
pub struct Cell {
    /// Its control points.
    pub shape: Shape,
    /// How far each coordinate of a control point may be from its exact value.
    pub error: f64,
}

/// The most subdivision terms one refined coordinate sums: a vertex of 64 faces and 65 edges,
/// each a centroid of up to 32 points or a midpoint, with the weights' own products.
const STEP_ROUNDINGS: usize = 512;

impl Cell {
    /// The cell of `face` of `cage`.
    ///
    /// # Errors
    /// `InvalidInput` for a face the cage does not have, an error that is not a distance, or a
    /// corner of the face whose sharpness is not between 0 and 10; those of the ring.
    pub fn of_face(cage: &ControlCage, links: &Links, face: usize) -> Result<Self> {
        let error = cage.error;
        if !(error >= 0.0 && error.is_finite()) {
            return Err(bad("the cage's rounding bound is not a distance"));
        }
        let Some(net) = cage.net(links, face)? else {
            return Ok(Self {
                shape: Shape::Ring(Box::new(cage.ring(links, face)?.0)),
                error,
            });
        };
        let mut controls = [Vec3::ZERO; 16];
        for (control, id) in controls.iter_mut().zip(net) {
            *control = cage
                .points
                .get(id)
                .copied()
                .ok_or_else(|| bad("a face names a point the cage does not have"))?;
        }
        Ok(Self {
            // sixteen products of three factors, summed one by one
            error: error + gamma(24) * (largest(&controls) + error),
            shape: Shape::Patch(Box::new(regular_bezier(controls))),
        })
    }

    /// The control points whose hull encloses the cell's surface.
    #[must_use]
    pub fn points(&self) -> &[Vec3] {
        match &self.shape {
            Shape::Patch(points) => points.as_slice(),
            Shape::Ring(ring) => &ring.cage.points,
        }
    }

    /// How far the surface may be from flat, roughly, in mm: for a patch how far its points are
    /// from the bilinear surface of its corners, for a ring how far its points are from the
    /// plane through the middle of its face. Steers which of two pieces is split; proves nothing.
    #[must_use]
    pub fn bend(&self) -> f64 {
        match &self.shape {
            Shape::Patch(points) => {
                let [along_v, along_u] = patch_bends(points.as_slice(), [3, 3]);
                along_u + along_v
            }
            Shape::Ring(ring) => {
                let Some(face) = ring.cage.faces.get(ring.face) else {
                    return 0.0;
                };
                let corners: Vec<Vec3> = face
                    .iter()
                    .filter_map(|&v| ring.cage.points.get(v).copied())
                    .collect();
                let Some(&origin) = corners.first() else {
                    return 0.0;
                };
                let area = corners
                    .windows(2)
                    .fold(Vec3::ZERO, |sum, pair| match *pair {
                        [p, q] => sum + (p - origin).cross(q - origin),
                        _ => sum,
                    });
                let Some(normal) = area.normalized() else {
                    return 0.0;
                };
                ring.cage
                    .points
                    .iter()
                    .map(|&p| (p - origin).dot(normal).abs())
                    .fold(0.0, f64::max)
            }
        }
    }

    /// The point of the surface in the middle of the cell: the patch's centre, or the limit of
    /// the centroid of the ring's face.
    ///
    /// # Errors
    /// Those of refining the ring.
    pub fn centre(&self) -> Result<Vec3> {
        match &self.shape {
            Shape::Patch(points) => Ok(patch_centre(points)),
            Shape::Ring(ring) => {
                let links = ring.cage.links()?;
                let refined = ring.cage.step(&links)?;
                // the face's own vertex comes after the old vertices and the edges' vertices;
                // its fan is smooth whatever creases the face has at its sides
                let middle = ring.cage.points.len() + links.edges.len() + ring.face;
                limit_of_smooth(&refined, &refined.links()?, &refined.points, middle)
                    .ok_or_else(|| bad("a face's middle vertex lost its fan"))
            }
        }
    }

    /// The cells this one splits into, together its whole surface: a patch's halves across the
    /// way it bends more (or the longer way once it is flat to within `flat`), a ring's face's
    /// children.
    ///
    /// # Errors
    /// Those of refining the ring.
    pub fn split(&self, flat: f64) -> Result<Vec<(Cut, Self)>> {
        match &self.shape {
            Shape::Patch(points) => {
                let across_u = split_across_u(points, flat);
                let (low, high) = halves(points, across_u);
                // three levels of means, each of which rounds once, in its sum, and loses what
                // underflows in its halves
                let error = self.error
                    + gamma(3) * (largest(points.as_slice()) + self.error)
                    + 3.0 * HALVING_UNDERFLOW;
                let half = |points: [Vec3; 16]| Self {
                    shape: Shape::Patch(Box::new(points)),
                    error,
                };
                let cut = |upper| {
                    if across_u {
                        Cut::U(upper)
                    } else {
                        Cut::V(upper)
                    }
                };
                Ok(vec![(cut(false), half(low)), (cut(true), half(high))])
            }
            Shape::Ring(ring) => {
                let refined = ring.cage.step(&ring.cage.links()?)?;
                let links = refined.links()?;
                let first = ring.cage.first_child(ring.face);
                let corners = ring.cage.faces.get(ring.face).map_or(0, Vec::len);
                let child = |corner: usize| -> Result<(Cut, Self)> {
                    let cut =
                        u8::try_from(corner).map_err(|_| bad("a face has too many corners"))?;
                    let cell = Self::of_face(&refined, &links, first + corner)?;
                    Ok((Cut::Corner(cut), cell))
                };
                (0..corners).map(child).collect()
            }
        }
    }
}

/// How far the points of a tensor patch of `degrees` (the second index runs fastest) are from
/// straight along the first and along the second, across the patch, and half of how far its
/// corners are from a plane each way, in mm. What the points are off within the patch's own plane
/// keeps no two hulls from being parted.
pub(crate) fn patch_bends(points: &[Vec3], [slow, fast]: [usize; 2]) -> [f64; 2] {
    let at = |i: usize, j: usize| points.get(i * (fast + 1) + j).copied();
    let corners = (at(0, 0), at(0, fast), at(slow, 0), at(slow, fast));
    let (Some(a), Some(b), Some(c), Some(d)) = corners else {
        return [0.0; 2];
    };
    let normal = (d - a).cross(c - b).normalized();
    let twist = normal.map_or(0.0, |n| (a + d - b - c).dot(n).abs() * 0.125);
    let bent = |count: usize, line: &dyn Fn(usize) -> Option<Vec3>| -> f64 {
        let (Some(first), Some(last)) = (line(0), line(count)) else {
            return 0.0;
        };
        let off = |i: usize| {
            let t = i as f64 / count as f64;
            let by = line(i)? - (first * (1.0 - t) + last * t);
            Some(normal.map_or_else(|| by.length(), |n| by.dot(n).abs()))
        };
        (1..count).filter_map(off).fold(0.0, f64::max)
    };
    let slow_lines = (0..=fast).map(|j| bent(slow, &|i| at(i, j)));
    let fast_lines = (0..=slow).map(|i| bent(fast, &|j| at(i, j)));
    [
        slow_lines.fold(0.0, f64::max) + twist,
        fast_lines.fold(0.0, f64::max) + twist,
    ]
}

/// Whether a patch is halved across U: the way it bends more, unless it is flat to within
/// `flat` or one way is much longer than the other, then the longer way.
fn split_across_u(points: &[Vec3; 16], flat: f64) -> bool {
    let p = points;
    let [bend_v, bend_u] = patch_bends(points, [3, 3]);
    let long_u = (p[3] - p[0]).length().max((p[15] - p[12]).length());
    let long_v = (p[12] - p[0]).length().max((p[15] - p[3]).length());
    if bend_u.max(bend_v) <= flat || long_u > 8.0 * long_v || long_v > 8.0 * long_u {
        long_u >= long_v
    } else {
        bend_u > bend_v
    }
}

/// The two halves of a cubic's control points, by the kernel's own halving ([`bezier_halves`]):
/// each point is halved before it is added, so the means of finite points are finite.
fn halve(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> ([Vec3; 4], [Vec3; 4]) {
    let (low, high) = bezier_halves(&[a, b, c, d].map(Vec3::to_array));
    let half = |points: Vec<[f64; 3]>| {
        let mut half = [Vec3::ZERO; 4];
        for (to, from) in half.iter_mut().zip(points) {
            *to = Vec3::from_array(from);
        }
        half
    };
    (half(low), half(high))
}

/// A patch's halves across U or V, the lower one first.
fn halves(points: &[Vec3; 16], across_u: bool) -> ([Vec3; 16], [Vec3; 16]) {
    let p = points;
    let turned = |q: [[Vec3; 4]; 4]| {
        let [a, b, c, d] = q;
        if across_u {
            [
                a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], c[0], c[1], c[2], c[3], d[0], d[1],
                d[2], d[3],
            ]
        } else {
            [
                a[0], b[0], c[0], d[0], a[1], b[1], c[1], d[1], a[2], b[2], c[2], d[2], a[3], b[3],
                c[3], d[3],
            ]
        }
    };
    let rows = if across_u {
        [
            halve(p[0], p[1], p[2], p[3]),
            halve(p[4], p[5], p[6], p[7]),
            halve(p[8], p[9], p[10], p[11]),
            halve(p[12], p[13], p[14], p[15]),
        ]
    } else {
        [
            halve(p[0], p[4], p[8], p[12]),
            halve(p[1], p[5], p[9], p[13]),
            halve(p[2], p[6], p[10], p[14]),
            halve(p[3], p[7], p[11], p[15]),
        ]
    };
    let [a, b, c, d] = rows;
    (turned([a.0, b.0, c.0, d.0]), turned([a.1, b.1, c.1, d.1]))
}

/// The point of a patch at the middle of both parameters.
fn patch_centre(points: &[Vec3; 16]) -> Vec3 {
    let weights = [0.125, 0.375, 0.375, 0.125];
    let products = weights
        .into_iter()
        .flat_map(|v| weights.into_iter().map(move |u| u * v));
    points
        .iter()
        .zip(products)
        .fold(Vec3::ZERO, |sum, (&p, w)| sum + p * w)
}

/// The limit of vertex `v` of `cage`, its points at `points`, where its fan is whole, smooth and
/// of quads.
fn limit_of_smooth(cage: &ControlCage, links: &Links, points: &[Vec3], v: usize) -> Option<Vec3> {
    let incident = links.incident.get(v)?;
    let neighbours: Vec<Vec3> = incident
        .iter()
        .map(|&edge| {
            let [a, b] = links.edges.get(edge)?.vertices;
            points.get(if a == v { b } else { a }).copied()
        })
        .collect::<Option<_>>()?;
    let diagonals: Vec<Vec3> = links
        .around
        .get(v)?
        .iter()
        .map(|&face| {
            let face = cage.faces.get(face)?;
            let at = face.iter().position(|&w| w == v)?;
            let across = face.iter().copied().cycle().nth(at + 2)?;
            points.get(across).copied()
        })
        .collect::<Option<_>>()?;
    Some(smooth_limit(
        points.get(v).copied()?,
        neighbours,
        diagonals,
        incident.len(),
    ))
}

/// A place on the limit surface: the middle of the cell the cuts lead to from a face.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// The face of the cage.
    pub face: usize,
    /// The cuts from its cell on.
    pub cuts: Vec<Cut>,
}

/// How much each control point of a cage has of places on its limit surface. The surface is
/// linear in the control points, so the weights of a place hold however the points move.
#[derive(Debug)]
pub struct Weights<'a> {
    cage: &'a ControlCage,
    links: &'a Links,
    /// The rings met so far, by face and corner cuts, with each of their points' weights.
    rings: BTreeMap<(usize, Vec<u8>), Weighted>,
}

/// The weights of points on a cage's own, by the cage's indices.
type Rows = Vec<BTreeMap<usize, f64>>;

/// A ring and the weights of its points on the cage's own, by the cage's indices.
#[derive(Clone, Debug)]
struct Weighted {
    cage: ControlCage,
    links: Links,
    face: usize,
    rows: Rows,
}

/// The sum of `rows` at `picks`, each times its factor.
fn mixed(
    rows: &[BTreeMap<usize, f64>],
    picks: impl IntoIterator<Item = (usize, f64)>,
) -> BTreeMap<usize, f64> {
    let mut out = BTreeMap::new();
    for (pick, factor) in picks {
        if factor == 0.0 {
            continue;
        }
        for (&id, &weight) in rows.get(pick).into_iter().flatten() {
            *out.entry(id).or_insert(0.0) += weight * factor;
        }
    }
    out
}

/// The uniform cubic B-spline's four weights at `t` of its middle span.
fn spline_weights(t: f64) -> [f64; 4] {
    let s = 1.0 - t;
    [
        s * s * s / 6.0,
        (3.0 * t * t * t - 6.0 * t * t + 4.0) / 6.0,
        (3.0 * s * s * s - 6.0 * s * s + 4.0) / 6.0,
        t * t * t / 6.0,
    ]
}

impl<'a> Weights<'a> {
    /// The weights of places on `cage`.
    #[must_use]
    pub const fn new(cage: &'a ControlCage, links: &'a Links) -> Self {
        Self {
            cage,
            links,
            rings: BTreeMap::new(),
        }
    }

    /// The weights of `place`: control point and share, adding up to 1.
    ///
    /// # Errors
    /// `InvalidInput` for a place the cage does not have: a face past its faces, or cuts that
    /// [`Cell::split`] does not make there (a corner the cell's face does not have, a corner of
    /// a patch, a half of a ring, a corner after a half), or for a corner of its face whose
    /// sharpness is not between 0 and 10. Those of refining its rings.
    pub fn of(&mut self, place: &Place) -> Result<Vec<(usize, f64)>> {
        self.of_watched(place, &|| Ok(()))
    }

    /// [`Self::of`], calling `ask` before each pass over a ring and ending with its error: a
    /// ring of many points takes a pass for every three of them, so a caller with a cancel
    /// token asks it here.
    ///
    /// # Errors
    /// Those of [`Self::of`], and `ask`'s.
    pub fn of_watched(
        &mut self,
        place: &Place,
        ask: &dyn Fn() -> Result<()>,
    ) -> Result<Vec<(usize, f64)>> {
        let mut corners = Vec::new();
        let mut halved = false;
        let (mut u, mut v) = ([0.0, 1.0], [0.0, 1.0]);
        let half = |range: &mut [f64; 2], upper: bool| {
            let middle = 0.5 * (range[0] + range[1]);
            *range = if upper {
                [middle, range[1]]
            } else {
                [range[0], middle]
            };
        };
        for cut in &place.cuts {
            match *cut {
                // (only a ring has corners, and a patch's halves are patches)
                Cut::Corner(_) if halved => return Err(no_such_cut()),
                Cut::Corner(corner) => corners.push(corner),
                Cut::U(upper) => half(&mut u, upper),
                Cut::V(upper) => half(&mut v, upper),
            }
            halved |= !matches!(cut, Cut::Corner(_));
        }
        if let Some(net) = self.cage.net(self.links, place.face)? {
            if !corners.is_empty() {
                return Err(no_such_cut());
            }
            return Ok(on_net(net, u, v).collect());
        }
        let ring = self.ring(place.face, &corners, ask)?;
        if let Some(net) = ring.cage.net(&ring.links, ring.face)? {
            return Ok(mixed(&ring.rows, on_net(net, u, v)).into_iter().collect());
        }
        if halved {
            return Err(no_such_cut());
        }
        // the middle of a ring's face: the limit of its vertex in the ring refined once more
        let (refined, links, rows) = refined_rows(ring, ask)?;
        let middle = ring.cage.points.len() + ring.links.edges.len() + ring.face;
        let mut limit = BTreeMap::new();
        for axis in unit_triples(refined.points.len()) {
            ask()?;
            let x = limit_of_smooth(&refined, &links, &axis.points, middle)
                .ok_or_else(|| bad("a face's middle vertex lost its fan"))?;
            limit.extend(axis.ids.zip(x.to_array()));
        }
        Ok(mixed(&rows, limit).into_iter().collect())
    }

    /// The ring the corner cuts lead to from `face`, made once.
    fn ring(
        &mut self,
        face: usize,
        corners: &[u8],
        ask: &dyn Fn() -> Result<()>,
    ) -> Result<&Weighted> {
        let name = |depth: usize| {
            (
                face,
                corners.iter().copied().take(depth).collect::<Vec<_>>(),
            )
        };
        for depth in 0..=corners.len() {
            if self.rings.contains_key(&name(depth)) {
                continue;
            }
            let made = if depth == 0 {
                let (ring, ids) = self.cage.ring(self.links, face)?;
                Weighted {
                    links: ring.cage.links()?,
                    cage: ring.cage,
                    face: ring.face,
                    rows: ids
                        .into_iter()
                        .map(|id| btree_map_from([(id, 1.0)]))
                        .collect(),
                }
            } else {
                let parent = self
                    .rings
                    .get(&name(depth - 1))
                    .ok_or_else(|| bad("a place's ring has no parent"))?;
                let corner = corners
                    .get(depth - 1)
                    .copied()
                    .ok_or_else(|| bad("a place's cut is missing"))?;
                // (the cell of a face that is one patch is halved, and a ring's face has as
                // many children as corners: one more would be the next face's first)
                let children = parent.cage.faces.get(parent.face).map_or(0, Vec::len);
                if usize::from(corner) >= children
                    || parent.cage.net(&parent.links, parent.face)?.is_some()
                {
                    return Err(no_such_cut());
                }
                let (refined, links, rows) = refined_rows(parent, ask)?;
                let child = parent.cage.first_child(parent.face) + usize::from(corner);
                let (ring, ids) = refined.ring(&links, child)?;
                Weighted {
                    links: ring.cage.links()?,
                    cage: ring.cage,
                    face: ring.face,
                    rows: ids
                        .into_iter()
                        .map(|id| rows.get(id).cloned().unwrap_or_default())
                        .collect(),
                }
            };
            self.rings.insert(name(depth), made);
        }
        self.rings
            .get(&name(corners.len()))
            .ok_or_else(|| bad("a place's ring is missing"))
    }
}

/// The weights on a 4 x 4 net at the middle of a part of its middle span.
fn on_net(net: [usize; 16], u: [f64; 2], v: [f64; 2]) -> impl Iterator<Item = (usize, f64)> {
    let across = spline_weights(0.5 * (u[0] + u[1]));
    let along = spline_weights(0.5 * (v[0] + v[1]));
    net.into_iter().zip(
        along
            .into_iter()
            .flat_map(move |b| across.into_iter().map(move |a| a * b)),
    )
}

/// Three control points at a time set to a unit vector each, the others zero: a linear rule
/// applied to them gives the three points' weights in its result's three coordinates.
struct Triple {
    ids: std::ops::Range<usize>,
    points: Vec<Vec3>,
}

fn unit_triples(count: usize) -> impl Iterator<Item = Triple> {
    (0..count).step_by(3).map(move |start| Triple {
        ids: start..count.min(start + 3),
        points: (0..count)
            .map(|i| match i.checked_sub(start) {
                Some(0) => Vec3::X,
                Some(1) => Vec3::Y,
                Some(2) => Vec3::Z,
                _ => Vec3::ZERO,
            })
            .collect(),
    })
}

/// The refusal of a cut a place's cell does not have.
fn no_such_cut() -> SolidError {
    bad("a place has a cut its cell does not have")
}

/// A ring refined once, its links, and its points' weights on the cage's own. Each three points
/// of the ring take a pass of [`ControlCage::stepped`]; `ask` is called before each.
fn refined_rows(
    ring: &Weighted,
    ask: &dyn Fn() -> Result<()>,
) -> Result<(ControlCage, Links, Rows)> {
    let refined = ring.cage.step(&ring.links)?;
    let links = refined.links()?;
    let mut on_ring: Vec<Vec<(usize, f64)>> = vec![Vec::new(); refined.points.len()];
    for axis in unit_triples(ring.cage.points.len()) {
        ask()?;
        let points = ring.cage.stepped(&ring.links, &axis.points)?;
        for (row, p) in on_ring.iter_mut().zip(points) {
            row.extend(
                axis.ids
                    .clone()
                    .zip(p.to_array())
                    .filter(|&(_, weight)| weight != 0.0),
            );
        }
    }
    let rows = on_ring
        .into_iter()
        .map(|row| mixed(&ring.rows, row))
        .collect();
    Ok((refined, links, rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::form_cage::{build, Primitive};
    use solidcore_kernel::math::det;

    /// A cage of a primitive, its points moved a little so nothing is symmetric.
    fn cage(primitive: Primitive, spans: usize) -> ControlCage {
        let made = build(primitive, [20.0; 3], [spans; 3], [0.0; 2], &[]).unwrap();
        let points = made
            .points
            .iter()
            .enumerate()
            .map(|(i, &p)| p + Vec3::new(0.31, -0.17, 0.23) * ((i * 7 % 5) as f64 - 2.0))
            .collect();
        ControlCage {
            points,
            faces: made.faces,
            ..ControlCage::default()
        }
    }

    /// Cages with valences 3, 4 and 5, a sharp crease, semi-sharp creases, a sharp and a
    /// semi-sharp vertex, and a boundary.
    fn cages() -> Vec<ControlCage> {
        let mut creased = cage(Primitive::Box, 2);
        let edges: Vec<[usize; 2]> = creased.links().unwrap().lookup.keys().copied().collect();
        creased.edges.insert(edges[0], 10.0);
        creased.edges.insert(edges[5], 1.5);
        creased.edges.insert(edges[9], 0.4);
        creased.vertices.insert(3, 10.0);
        creased.vertices.insert(7, 0.7);
        // a fan of five quads: one vertex of valence 5, the rest on the boundary
        let mut fan = ControlCage::default();
        fan.points.push(Vec3::new(0.0, 0.0, 3.0));
        for k in 0..10 {
            let a = std::f64::consts::TAU * f64::from(k) / 10.0;
            let r = if k % 2 == 0 { 10.0 } else { 14.0 };
            fan.points.push(Vec3::new(
                r * det::cos(a),
                r * det::sin(a),
                0.5 * f64::from(k % 3),
            ));
        }
        for k in 0..5 {
            fan.faces
                .push(vec![0, 1 + 2 * k, 2 + 2 * k, 1 + (2 * k + 2) % 10]);
        }
        vec![
            cage(Primitive::Box, 1),
            cage(Primitive::Quadball, 3),
            cage(Primitive::Plane, 4),
            creased,
            fan,
        ]
    }

    /// The cells of `cage` after `rounds` of splitting every cell, with their places.
    fn cells(cage: &ControlCage, rounds: usize) -> Vec<(Place, Cell)> {
        let links = cage.links().unwrap();
        let mut out: Vec<(Place, Cell)> = (0..cage.faces.len())
            .map(|face| {
                let place = Place {
                    face,
                    cuts: Vec::new(),
                };
                (place, Cell::of_face(cage, &links, face).unwrap())
            })
            .collect();
        for _ in 0..rounds {
            out = out
                .into_iter()
                .flat_map(|(place, cell)| {
                    cell.split(1e-9).unwrap().into_iter().map(move |(cut, c)| {
                        let mut cuts = place.cuts.clone();
                        cuts.push(cut);
                        (
                            Place {
                                face: place.face,
                                cuts,
                            },
                            c,
                        )
                    })
                })
                .collect();
        }
        out
    }

    /// Whether `x` is in the hull of `points` as far as 13 pairs of directions can tell.
    fn in_hull(x: Vec3, points: &[Vec3], slack: f64) -> bool {
        (-1..=1)
            .flat_map(|a| (-1..=1).flat_map(move |b| (-1..=1).map(move |c| (a, b, c))))
            .all(|(a, b, c)| {
                let u = Vec3::new(f64::from(a), f64::from(b), f64::from(c));
                let most = points
                    .iter()
                    .map(|p| p.dot(u))
                    .fold(f64::NEG_INFINITY, f64::max);
                x.dot(u) <= most + slack
            })
    }

    #[test]
    fn a_cell_encloses_every_cell_it_splits_into() {
        for cage in cages() {
            for (_, cell) in cells(&cage, 2) {
                for (_, child) in cell.split(1e-9).unwrap() {
                    for (_, grandchild) in child.split(1e-9).unwrap() {
                        let x = grandchild.centre().unwrap();
                        assert!(in_hull(x, child.points(), 1e-9), "{x:?}");
                        assert!(in_hull(x, cell.points(), 1e-9), "{x:?}");
                    }
                    assert!(child.error > cell.error && child.error < 1e-10);
                }
            }
        }
    }

    #[test]
    fn the_middle_of_a_cell_is_the_limit_of_the_whole_cage_refined() {
        // A face's own vertex after one step is in the middle of the face, and its position
        // after many steps of the whole cage is the limit: no ring, no patch, no limit mask.
        for mut cage in cages() {
            let links = cage.links().unwrap();
            let faces = cage.faces.len();
            let expected: Vec<Vec3> = (0..faces)
                .map(|f| Cell::of_face(&cage, &links, f).unwrap().centre().unwrap())
                .collect();
            let first = cage.points.len() + links.edges.len();
            for _ in 0..6 {
                let links = cage.links().unwrap();
                cage = cage.step(&links).unwrap();
            }
            for (f, x) in expected.into_iter().enumerate() {
                // six steps leave the vertex within the size of a face of 20 / 64 mm, squared
                let near = cage.points[first + f];
                assert!(x.distance(near) < 5e-3, "face {f}: {x:?} {near:?}");
            }
        }
    }

    #[test]
    fn a_place_is_the_same_mean_of_the_controls_as_its_cells_middle() {
        for cage in cages() {
            let links = cage.links().unwrap();
            let mut weights = Weights::new(&cage, &links);
            for (place, cell) in cells(&cage, 4).into_iter().step_by(3) {
                let row = weights.of(&place).unwrap();
                let sum: f64 = row.iter().map(|r| r.1).sum();
                assert!((sum - 1.0).abs() < 1e-12 && row.iter().all(|r| r.1 > -1e-15));
                let x = row
                    .iter()
                    .fold(Vec3::ZERO, |x, &(id, w)| x + cage.points[id] * w);
                let middle = cell.centre().unwrap();
                assert!(x.distance(middle) < 1e-11, "{place:?}: {x:?} {middle:?}");
            }
        }
    }

    #[test]
    fn a_turned_cage_far_from_the_origin_is_within_its_bound() {
        // Exact in units of 2^-92: points of up to 2^10 mm in steps of 2^-40, axes in steps of
        // 2^-52 and origins of up to 2^20 mm in steps of 2^-32 all make whole numbers below 2^127.
        let two = |n: i32| det::powi(2.0, n);
        let exact = |x: f64, steps: i32| (x * two(steps)) as i128;
        let stepped = |p: Vec3, steps: i32| {
            Vec3::from_array(p.to_array().map(|x| (x * two(steps)).round() / two(steps)))
        };
        let mut worst = 0.0_f64;
        for turn in 1..=40 {
            let (s, c) = det::sin_cos(0.37 * f64::from(turn));
            let (t, d) = det::sin_cos(1.13 * f64::from(turn));
            let axes = [
                Vec3::new(c, s, 0.0),
                Vec3::new(-s * d, c * d, t),
                Vec3::new(s * t, -c * t, d),
            ]
            .map(|axis| stepped(axis, 52));
            let points: Vec<Vec3> = (1..=50)
                .map(|i| {
                    let f = f64::from(i * turn);
                    stepped(
                        Vec3::new(det::sin(f), det::cos(2.3 * f), det::sin(0.7 * f)) * 900.0,
                        40,
                    )
                })
                .collect();
            for far in [0.0, 1.0, 1e3, 1e6] {
                let origin = stepped(Vec3::new(s, -d, c * t) * far, 32);
                let cage = ControlCage {
                    points: points.clone(),
                    ..ControlCage::default()
                };
                let placed = cage.placed(origin, axes);
                for (p, q) in points.iter().zip(&placed.points) {
                    for at in 0..3 {
                        let mut off =
                            exact(q.to_array()[at], 92) - exact(origin.to_array()[at], 92);
                        for (x, axis) in p.to_array().into_iter().zip(axes) {
                            off -= exact(x, 40) * exact(axis.to_array()[at], 52);
                        }
                        let off = off.abs() as f64 / two(92);
                        assert!(off <= placed.error, "{turn} {far}: {off} {}", placed.error);
                        worst = worst.max(off / placed.error);
                    }
                }
            }
        }
        // and the bound is not far above what is rounded
        assert!(worst > 0.05, "{worst}");
    }

    #[test]
    fn a_placed_cage_goes_along_its_axes_and_keeps_its_error() {
        let cage = ControlCage {
            points: vec![Vec3::new(1.0, 2.0, 3.0)],
            error: 0.5,
            ..ControlCage::default()
        };
        // its X, Y and Z run along Y, Z and X
        let axes = [Vec3::Y, Vec3::Z, Vec3::X];
        let placed = cage.placed(Vec3::new(10.0, 20.0, 30.0), axes);
        assert_eq!(placed.points, [Vec3::new(13.0, 21.0, 32.0)]);
        assert!(placed.error >= 0.5, "{}", placed.error);
    }

    #[test]
    fn a_flat_grid_is_flat_and_hostile_cages_are_refused() {
        let flat = build(Primitive::Plane, [8.0; 3], [4; 3], [0.0; 2], &[]).unwrap();
        let mut cage = ControlCage {
            points: flat.points,
            faces: flat.faces,
            ..ControlCage::default()
        };
        let patches = cells(&cage, 0)
            .iter()
            .filter(|(_, c)| matches!(c.shape, Shape::Patch(_)))
            .count();
        assert_eq!(patches, 4, "the inner 2 x 2 faces have no boundary corner");
        assert!(cells(&cage, 3).iter().all(|(_, c)| c.bend() < 1e-12));
        let links = cage.links().unwrap();
        assert!(Cell::of_face(&cage, &links, 99).is_err());
        cage.error = f64::NAN;
        assert!(Cell::of_face(&cage, &links, 0).is_err());
        cage.faces[0][0] = 10_000;
        assert!(cage.links().is_err());
        cage.faces[0][0] = 0;
        cage.points[0].x = f64::NAN;
        assert!(cage.links().is_err());
    }

    /// A sharpness that is no number is neither sharp nor smooth: the cage is refused before a
    /// cell takes its face for a smooth patch. None and the ends of the range are taken.
    #[test]
    fn a_crease_whose_sharpness_is_out_of_range_is_refused() {
        let flat = build(Primitive::Plane, [8.0; 3], [4; 3], [0.0; 2], &[]).unwrap();
        let cage = ControlCage {
            points: flat.points,
            faces: flat.faces,
            ..ControlCage::default()
        };
        let inner = cells(&cage, 0)
            .into_iter()
            .find(|(_, c)| matches!(c.shape, Shape::Patch(_)))
            .map(|(place, _)| place.face)
            .unwrap();
        let (a, b) = (cage.faces[inner][0], cage.faces[inner][1]);
        for sharpness in [f64::NAN, f64::INFINITY, -0.5, 10.5] {
            let mut pointed = cage.clone();
            pointed.vertices.insert(a, sharpness);
            assert!(pointed.links().is_err(), "vertex {sharpness}");
            let mut creased = cage.clone();
            creased.edges.insert(key(a, b), sharpness);
            assert!(creased.links().is_err(), "edge {sharpness}");
        }
        for sharpness in [0.0, 10.0] {
            let mut taken = cage.clone();
            taken.vertices.insert(a, sharpness);
            taken.edges.insert(key(a, b), sharpness);
            assert!(taken.links().is_ok(), "{sharpness}");
        }
    }

    /// Links can be older than their cage. A corner whose sharpness is no number since they
    /// were made is refused where a face's patch is chosen, as a step of the cage refuses it,
    /// for a cell and for a place's weights; another face's patch does not read it.
    #[test]
    fn a_sharpness_changed_after_the_links_is_asked_again() {
        let flat = build(Primitive::Plane, [8.0; 3], [4; 3], [0.0; 2], &[]).unwrap();
        let mut cage = ControlCage {
            points: flat.points,
            faces: flat.faces,
            ..ControlCage::default()
        };
        let links = cage.links().unwrap();
        let patches: Vec<usize> = cells(&cage, 0)
            .into_iter()
            .filter(|(_, c)| matches!(c.shape, Shape::Patch(_)))
            .map(|(place, _)| place.face)
            .collect();
        let (inner, other) = (patches[0], patches[3]);
        // (the four inner faces share one point; this corner is the first one's alone)
        let corner = cage.faces[inner]
            .iter()
            .copied()
            .find(|v| !cage.faces[other].contains(v))
            .unwrap();
        let place = |face: usize| Place {
            face,
            cuts: Vec::new(),
        };
        cage.vertices.insert(corner, f64::NAN);
        assert!(cage.step(&links).is_err());
        assert!(Cell::of_face(&cage, &links, inner).is_err());
        assert!(Weights::new(&cage, &links).of(&place(inner)).is_err());
        assert!(Cell::of_face(&cage, &links, other).is_ok());
        cage.vertices.insert(corner, 0.0);
        assert!(Cell::of_face(&cage, &links, inner).is_ok());
        assert!(Weights::new(&cage, &links).of(&place(inner)).is_ok());
    }

    /// A cubic's halves by hand, and points near the largest number: their means are the points,
    /// where adding two of them first would be infinite.
    #[test]
    fn a_cubics_halves_are_its_means_and_stay_finite() {
        let v = Vec3::new;
        let (low, high) = halve(
            v(0.0, 0.0, 0.0),
            v(4.0, 0.0, 0.0),
            v(8.0, 8.0, 0.0),
            v(0.0, 8.0, 8.0),
        );
        // ab (2,0,0), bc (6,4,0), cd (4,8,4); abc (4,2,0), bcd (5,6,2); the middle (4.5,4,1)
        let middle = v(4.5, 4.0, 1.0);
        assert_eq!(
            low,
            [v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0), v(4.0, 2.0, 0.0), middle]
        );
        assert_eq!(
            high,
            [middle, v(5.0, 6.0, 2.0), v(4.0, 8.0, 4.0), v(0.0, 8.0, 8.0)]
        );
        let far = Vec3::new(0.75 * f64::MAX, 0.75 * f64::MAX, -0.75 * f64::MAX);
        let (low, high) = halve(far, far, far, far);
        assert_eq!((low, high), ([far; 4], [far; 4]));
    }

    /// The fan's first quad has four children: a fifth corner is no place of it (it was the next
    /// face's first child). A patch has no corners, a ring no halves, and no corner follows a
    /// half.
    #[test]
    fn a_cut_its_cell_does_not_have_is_refused() {
        let all = cages();
        let fan = all.last().unwrap();
        let links = fan.links().unwrap();
        let mut weights = Weights::new(fan, &links);
        let place = |face: usize, cuts: &[Cut]| Place {
            face,
            cuts: cuts.to_vec(),
        };
        assert!(matches!(
            Cell::of_face(fan, &links, 0).unwrap().shape,
            Shape::Ring(_)
        ));
        for corner in 0..4 {
            assert!(weights.of(&place(0, &[Cut::Corner(corner)])).is_ok());
        }
        assert!(weights.of(&place(0, &[Cut::Corner(4)])).is_err());
        assert!(weights
            .of(&place(0, &[Cut::Corner(0), Cut::Corner(4)]))
            .is_err());
        assert!(weights.of(&place(0, &[Cut::U(false)])).is_err());
        assert!(weights.of(&place(0, &[Cut::V(true)])).is_err());
        assert!(weights.of(&place(99, &[])).is_err());

        let flat = build(Primitive::Plane, [8.0; 3], [4; 3], [0.0; 2], &[]).unwrap();
        let cage = ControlCage {
            points: flat.points,
            faces: flat.faces,
            ..ControlCage::default()
        };
        let links = cage.links().unwrap();
        let inner = cells(&cage, 0)
            .into_iter()
            .find(|(_, c)| matches!(c.shape, Shape::Patch(_)))
            .map(|(place, _)| place.face)
            .unwrap();
        let mut weights = Weights::new(&cage, &links);
        assert!(weights
            .of(&place(inner, &[Cut::U(true), Cut::V(false)]))
            .is_ok());
        assert!(weights.of(&place(inner, &[Cut::Corner(0)])).is_err());
        assert!(weights
            .of(&place(inner, &[Cut::U(true), Cut::Corner(0)]))
            .is_err());
    }

    /// The weights of a place in a ring ask before each pass over the ring, and end with what
    /// the asking answers. The fan's ring has 11 points: four passes for its first step alone.
    #[test]
    fn the_weights_of_a_ring_ask_between_their_passes() {
        use std::cell::Cell as Counter;
        let all = cages();
        let fan = all.last().unwrap();
        let links = fan.links().unwrap();
        let place = Place {
            face: 0,
            cuts: vec![Cut::Corner(0)],
        };
        let asked = Counter::new(0_usize);
        let whole = Weights::new(fan, &links)
            .of_watched(&place, &|| {
                asked.set(asked.get() + 1);
                Ok(())
            })
            .unwrap();
        assert_eq!(whole, Weights::new(fan, &links).of(&place).unwrap());
        let passes = asked.get();
        assert!(passes >= 4, "{passes}");
        for stop in 1..=passes {
            asked.set(0);
            let stopped = Weights::new(fan, &links).of_watched(&place, &|| {
                asked.set(asked.get() + 1);
                if asked.get() == stop {
                    return Err(bad("stopped here"));
                }
                Ok(())
            });
            let message = format!("{:?}", stopped.unwrap_err());
            assert!(message.contains("stopped here"), "{stop}: {message}");
            assert_eq!(asked.get(), stop);
        }
    }
}
