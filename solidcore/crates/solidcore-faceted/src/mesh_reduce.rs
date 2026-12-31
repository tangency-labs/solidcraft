//! Persistent indexed-mesh reduction, independent of display tessellation.
//!
//! Interior edge collapses preserve manifold connectivity, open boundaries,
//! sharp creases and per-corner normal seams. A vertex inside a sharp crease
//! moves only onto its neighbour along that crease; crease ends and corners stay. A spatial guard rejects new
//! intersections and refuses to change an already intersecting local patch.
//! Ill-conditioned candidates are rejected. The result may exceed the target.
//! No sampled or certified geometric error bound is claimed.

use std::{cmp::Reverse, collections::BinaryHeap};

use crate::{Result, SolidError};

mod collision;
pub mod nesting;
mod quadric;
mod topology;
pub mod volume;

pub(super) use collision::orient2;
use collision::Bounds;
use quadric::Quadric;

/// The compacted positions and reduced indexed triangles.
#[derive(Clone, Debug, PartialEq)]
pub struct ReducedMesh {
    /// Positions referenced by the output triangles, in input order.
    pub positions: Vec<[f64; 3]>,
    /// Triangle indices in triples.
    pub indices: Vec<u32>,
    /// Per-corner attributes in the same order as `indices`, if provided.
    pub corner_normals: Option<Vec<[f64; 3]>>,
    /// Input triangle count.
    pub original_triangles: usize,
    /// Redundant indexed facets removed before simplification, excluding edge collapses.
    pub removed_duplicate_triangles: usize,
    /// Facets certified to have exactly zero area before simplification. One
    /// that sealed a split edge is taken out by cutting the facet across its
    /// long edge at its middle vertex, so a closed mesh stays closed.
    pub removed_degenerate_triangles: usize,
    /// Output triangle count, possibly greater than the target.
    pub reduced_triangles: usize,
    /// Nonempty topology whose edges all have two opposite uses; winding is preserved.
    pub closed: bool,
}

const OPERATION: &str = "mesh.reduce";
const CANCEL_STRIDE: usize = 4096;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OPERATION, reason)
}

fn invariant(reason: &'static str) -> SolidError {
    SolidError::port_invariant(OPERATION, reason)
}

fn buffer<T>(capacity: usize) -> Result<Vec<T>> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(capacity)
        .map_err(|_| invalid("mesh reduction buffers are too large"))?;
    Ok(values)
}

fn filled<T: Clone>(len: usize, value: T) -> Result<Vec<T>> {
    let mut values = buffer(len)?;
    values.resize(len, value);
    Ok(values)
}

fn check_cancel(cancel: &mut impl FnMut() -> bool) -> Result<()> {
    if cancel() {
        Err(SolidError::cancelled(OPERATION))
    } else {
        Ok(())
    }
}

fn check_stride(index: usize, cancel: &mut impl FnMut() -> bool) -> Result<()> {
    if index % CANCEL_STRIDE == 0 {
        check_cancel(cancel)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Face {
    vertices: [usize; 3],
}

// A sign is returned only when the determinant is safely separated from zero.
// The guard covers the roundoff of two subtractions, two products and a
// subtraction, including a normal-number floor; overflow and underflow refuse.
fn orient(a: [f64; 3], b: [f64; 3], c: [f64; 3], axis: usize) -> Option<bool> {
    let (x, y) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    let ax = *a.get(x)?;
    let ay = *a.get(y)?;
    let bx = *b.get(x)? - ax;
    let by = *b.get(y)? - ay;
    let cx = *c.get(x)? - ax;
    let cy = *c.get(y)? - ay;
    let p = bx * cy;
    let q = by * cx;
    let det = p - q;
    let bound = (p.abs() + q.abs()) * 1.0e-14 + f64::MIN_POSITIVE;
    if det.is_finite() && bound.is_finite() && det.abs() > bound {
        Some(det > 0.0)
    } else {
        None
    }
}
// Exact floating expansions for collision predicates. An uncertain product
// residual or overflow makes the caller conservatively reject the candidate.
pub(super) fn grow(expansion: &[f64], mut q: f64) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    for &value in expansion {
        let sum = q + value;
        if !sum.is_finite() {
            return None;
        }
        let bv = sum - q;
        let error = (q - (sum - bv)) + (value - bv);
        if !bv.is_finite() || !error.is_finite() {
            return None;
        }
        if error != 0.0 {
            out.push(error);
        }
        q = sum;
    }
    if q != 0.0 {
        out.push(q);
    }
    Some(out)
}

pub(super) fn difference(a: f64, b: f64) -> Option<Vec<f64>> {
    grow(&[a], -b)
}

// The rounding error of a product smaller than this can be too small for an f64.
pub(super) const LEAST_EXACT_PRODUCT: f64 = f64::MIN_POSITIVE * 18_014_398_509_481_984.0;

pub(super) fn product(a: &[f64], b: &[f64]) -> Option<Vec<f64>> {
    let mut result = Vec::new();
    for &x in a {
        for &y in b {
            let high = x * y;
            if !high.is_finite() || (x != 0.0 && y != 0.0 && high.abs() < LEAST_EXACT_PRODUCT) {
                return None;
            }
            let low = x.mul_add(y, -high);
            result = grow(&result, low)?;
            result = grow(&result, high)?;
        }
    }
    Some(result)
}

fn subtract_expansion(a: &[f64], b: &[f64]) -> Option<Vec<f64>> {
    let mut result = a.to_vec();
    for &value in b {
        result = grow(&result, -value)?;
    }
    Some(result)
}

fn face_points(face: &Face, positions: &[[f64; 3]]) -> Option<[[f64; 3]; 3]> {
    Some([
        *positions.get(*face.vertices.first()?)?,
        *positions.get(*face.vertices.get(1)?)?,
        *positions.get(*face.vertices.get(2)?)?,
    ])
}

// The outgoing links of a consistently wound interior star form one cycle.
// Keep the small, bounded link on the stack. Sorting also gives stable
// neighbours and linear-time link intersection without per-edge allocations.
const MAX_STAR: usize = 128;

struct Star {
    links: [(usize, usize); MAX_STAR],
    len: usize,
    boundary_end: Option<usize>,
}

impl Star {
    fn links(&self) -> Option<&[(usize, usize)]> {
        self.links.get(..self.len)
    }

    fn common_neighbours(&self, other: &Self) -> Option<usize> {
        let left = self.links()?;
        let right = other.links()?;
        let (mut a, mut b, mut count) = (0, 0, 0);
        while let (Some(&(u, _)), Some(&(v, _))) = (left.get(a), right.get(b)) {
            if u == v {
                count += 1;
            }
            if u <= v {
                a += 1;
            }
            if v <= u {
                b += 1;
            }
        }
        Some(
            count
                + usize::from(
                    other.boundary_end.is_some_and(|end| {
                        left.binary_search_by_key(&end, |&(from, _)| from).is_ok()
                    }),
                ),
        )
    }
}

fn star(
    vertex: usize,
    faces: &[Option<Face>],
    ids: &[usize],
    require_interior: bool,
) -> Option<Star> {
    if !(1..=MAX_STAR).contains(&ids.len()) || (require_interior && ids.len() < 3) {
        return None;
    }
    let mut result = Star {
        links: [(0, 0); MAX_STAR],
        len: ids.len(),
        boundary_end: None,
    };
    let links = result.links.get_mut(..ids.len())?;
    for (link, &id) in links.iter_mut().zip(ids) {
        let face = faces.get(id)?.as_ref()?;
        let i = face.vertices.iter().position(|&v| v == vertex)?;
        *link = (
            *face.vertices.get((i + 1) % 3)?,
            *face.vertices.get((i + 2) % 3)?,
        );
    }
    links.sort_unstable_by_key(|&(from, _)| from);
    if links
        .iter()
        .zip(links.iter().skip(1))
        .any(|(a, b)| a.0 == b.0)
    {
        return None;
    }
    let first = links.first()?.0;
    // A boundary link is a single oriented path. Its last vertex is not
    // a link source, so keep it separately in the common-neighbour test.
    let mut start = first;
    let mut open = false;
    if !require_interior {
        for &(from, _) in links.iter() {
            if !links.iter().any(|&(_, to)| to == from) {
                if open {
                    return None;
                }
                start = from;
                open = true;
            }
        }
    }
    let mut next = start;
    for step in 0..links.len() {
        let i = links.binary_search_by_key(&next, |&(from, _)| from).ok()?;
        next = links.get(i)?.1;
        if next == start {
            return (!open && step + 1 == links.len()).then_some(result);
        }
        if open
            && step + 1 == links.len()
            && links
                .binary_search_by_key(&next, |&(from, _)| from)
                .is_err()
        {
            result.boundary_end = Some(next);
            return Some(result);
        }
    }
    None
}

// Scale edges before the cross product to avoid overflow; poorly conditioned
// normals are refused rather than used to accept a flip or crease.
fn face_normal([a, b, c]: [[f64; 3]; 3]) -> Option<[f64; 3]> {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let scale = u.iter().chain(&v).fold(0.0_f64, |m, x| m.max(x.abs()));
    if !scale.is_finite() || scale == 0.0 {
        return None;
    }
    let u = u.map(|x| x / scale);
    let v = v.map(|x| x / scale);
    let n = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if !length.is_finite() || length <= 1.0e-14 {
        return None;
    }
    Some(n.map(|x| x / length))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

struct WorkingMesh<'a> {
    positions: &'a [[f64; 3]],
    faces: Vec<Option<Face>>,
    normals: Option<Vec<[[f64; 3]; 3]>>,
    incident: Vec<Vec<usize>>,
    bvh: collision::Bvh,
    // Once checked, an unchanged face stays clear: a later edit must check
    // its replacements against every unchanged face, including this one.
    clear: Vec<bool>,
}

struct Replacement {
    id: usize,
    face: Face,
    points: [[f64; 3]; 3],
    bounds: Bounds,
}

struct Collapse {
    retained_normal: Option<[f64; 3]>,
}

// Refuse turns above about 18 degrees: the score ranks endpoint collapses
// but does not measure fold angles. This quality limit is independent of the
// source crease threshold and the predicates' roundoff guards.
const MIN_REPLACEMENT_NORMAL_DOT: f64 = 0.95;

impl WorkingMesh<'_> {
    fn conflicts(
        &self,
        face: &Face,
        points: [[f64; 3]; 3],
        skip_id: usize,
        cancel: &mut impl FnMut() -> bool,
    ) -> Result<bool> {
        let scale = points.iter().flatten().fold(1.0_f64, |m, x| m.max(x.abs()));
        self.bvh.any_overlapping_bounds(
            Bounds::triangle(points),
            scale * (64.0 * f64::EPSILON),
            |id| {
                if id == skip_id {
                    return Ok(false);
                }
                let other = self
                    .faces
                    .get(id)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| invariant("missing indexed face"))?;
                let other_points = face_points(other, self.positions)
                    .ok_or_else(|| invariant("invalid indexed face"))?;
                Ok(collision::conflicts(
                    face.vertices,
                    points,
                    other.vertices,
                    other_points,
                ))
            },
            cancel,
        )
    }

    fn propose(
        &self,
        from: usize,
        to: usize,
        from_star: &Star,
        proposed: &mut Vec<Replacement>,
    ) -> Option<Collapse> {
        let (from_faces, to_faces) = (self.incident.get(from)?, self.incident.get(to)?);
        let to_star = star(to, &self.faces, to_faces, false)?;
        if from_star.common_neighbours(&to_star)? != 2 {
            return None;
        }
        if from_faces.iter().filter(|id| to_faces.contains(id)).count() != 2 {
            return None;
        }

        let mut retained_normal = None;
        if let Some(normals) = &self.normals {
            for (vertex, ids) in [(from, from_faces), (to, to_faces)] {
                let mut shared = None;
                for &id in ids {
                    let face = self.faces.get(id)?.as_ref()?;
                    let corner = face.vertices.iter().position(|&v| v == vertex)?;
                    let normal = *normals.get(id)?.get(corner)?;
                    if shared.is_some_and(|n| !topology::same_normal_direction(n, normal)) {
                        return None;
                    }
                    shared = Some(normal);
                }
                if vertex == to {
                    retained_normal = shared;
                }
            }
        }

        proposed.clear();
        for id in from_faces {
            let face = self.faces.get(*id)?.as_ref()?;
            if face.vertices.contains(&to) {
                continue;
            }
            let mut changed = *face;
            let corner = changed.vertices.iter().position(|v| *v == from)?;
            *changed.vertices.get_mut(corner)? = to;
            let replacement = face_points(&changed, self.positions)?;
            if dot(
                face_normal(face_points(face, self.positions)?)?,
                face_normal(replacement)?,
            ) <= MIN_REPLACEMENT_NORMAL_DOT
            {
                return None;
            }
            proposed.push(Replacement {
                id: *id,
                face: changed,
                points: replacement,
                bounds: Bounds::triangle(replacement),
            });
        }
        Some(Collapse { retained_normal })
    }

    fn candidate(
        &mut self,
        from: usize,
        to: usize,
        from_star: &Star,
        proposed: &mut Vec<Replacement>,
        cancel: &mut impl FnMut() -> bool,
    ) -> Result<Option<Collapse>> {
        let Some(collapse) = self.propose(from, to, from_star, proposed) else {
            return Ok(None);
        };
        let from_faces = self
            .incident
            .get(from)
            .ok_or_else(|| invariant("missing vertex incidence"))?;

        // Query each external triangle once for the whole fan. Leaf bounds
        // still gate each exact pair test, including pairs inside the fan.
        let patch = proposed
            .iter()
            .map(|r| r.bounds)
            .reduce(Bounds::union)
            .ok_or_else(|| invariant("empty collapse fan"))?;
        let scale = proposed
            .iter()
            .flat_map(|r| r.points.iter().flatten())
            .fold(1.0_f64, |m, x| m.max(x.abs()));
        let padding = scale * (64.0 * f64::EPSILON);
        let conflict = self.bvh.any_overlapping_bounds(
            patch,
            padding,
            |id| {
                if from_faces.contains(&id) {
                    return Ok(false);
                }
                let bounds = self
                    .bvh
                    .face_bounds(id)?
                    .ok_or_else(|| invariant("missing overlapping face bounds"))?;
                let mut hits = proposed
                    .iter()
                    .filter(|r| r.bounds.overlaps(bounds, padding));
                let Some(first) = hits.next() else {
                    return Ok(false);
                };
                let other = self
                    .faces
                    .get(id)
                    .and_then(Option::as_ref)
                    .ok_or_else(|| invariant("missing overlapping face"))?;
                let points = face_points(other, self.positions)
                    .ok_or_else(|| invariant("invalid overlapping face"))?;
                Ok(std::iter::once(first).chain(hits).any(|r| {
                    collision::conflicts(r.face.vertices, r.points, other.vertices, points)
                }))
            },
            cancel,
        )?;
        if conflict {
            return Ok(None);
        }
        for (i, changed) in proposed.iter().enumerate() {
            for other in proposed.iter().take(i) {
                if changed.bounds.overlaps(other.bounds, padding)
                    && collision::conflicts(
                        changed.face.vertices,
                        changed.points,
                        other.face.vertices,
                        other.points,
                    )
                {
                    return Ok(None);
                }
            }
        }

        // Do not erase a pre-existing crossing. Check each original at most
        // once after it is proven clear, even when other candidates fail.
        for &id in from_faces {
            let clear = self
                .clear
                .get(id)
                .copied()
                .ok_or_else(|| invariant("invalid collapse fan face id"))?;
            if clear {
                continue;
            }
            let face = self
                .faces
                .get(id)
                .and_then(Option::as_ref)
                .ok_or_else(|| invariant("missing collapse fan face"))?;
            let points = face_points(face, self.positions)
                .ok_or_else(|| invariant("invalid collapse fan face"))?;
            if self.conflicts(face, points, id, cancel)? {
                return Ok(None);
            }
            *self
                .clear
                .get_mut(id)
                .ok_or_else(|| invariant("invalid collapse fan face id"))? = true;
        }
        Ok(Some(collapse))
    }
}

// Within a narrow quadric-error band, ties use arrival order rather than
// repeatedly editing the first patch in vertex order. Stale tickets are
// rescored against the accumulated quadrics before they can commit.
type Work = BinaryHeap<Reverse<(u16, usize, usize)>>;

#[derive(Clone, Copy)]
enum QueueState {
    Idle,
    Ready,
    Deferred,
}

fn band(cost: u64) -> u16 {
    (cost >> 50) as u16
}

fn local(position: [f64; 3], origin: [f64; 3]) -> [f64; 3] {
    [
        position[0] - origin[0],
        position[1] - origin[1],
        position[2] - origin[2],
    ]
}

fn score(
    from: usize,
    to: usize,
    positions: &[[f64; 3]],
    quadrics: &[Quadric],
    origin: [f64; 3],
) -> Option<(u64, u64, usize)> {
    let a = *positions.get(from)?;
    let b = *positions.get(to)?;
    let cost = quadrics
        .get(from)?
        .evaluate_pair_at(quadrics.get(to)?, local(b, origin))?;
    let delta = local(b, a);
    Some((cost.to_bits(), dot(delta, delta).to_bits(), to))
}

// A crease vertex slides onto `to` only where the crease runs on nearly
// straight through it, so a crease that turns (a rounded corner, the start of
// a fillet) keeps its shape. The limit matches the replacement-face turn limit.
fn straight_crease(from: usize, to: usize, ends: [usize; 2], positions: &[[f64; 3]]) -> bool {
    let other = if ends[0] == to { ends[1] } else { ends[0] };
    let direction = |a: usize, b: usize| {
        let (a, b) = (positions.get(a)?, positions.get(b)?);
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let length = dot(d, d).sqrt();
        (length.is_finite() && length > 0.0).then(|| d.map(|x| x / length))
    };
    direction(other, from)
        .zip(direction(from, to))
        .is_some_and(|(a, b)| dot(a, b) > MIN_REPLACEMENT_NORMAL_DOT)
}

// Replace `old` by `new` among a crease vertex's crease neighbours. A crease
// that has closed onto itself fixes the vertex.
fn relink_crease(
    crease: &mut [Option<[usize; 2]>],
    protected: &mut [bool],
    vertex: usize,
    old: usize,
    new: usize,
) -> Option<()> {
    let slot = crease.get_mut(vertex)?;
    let Some(ends) = slot else {
        return Some(());
    };
    for end in ends.iter_mut() {
        if *end == old {
            *end = new;
        }
    }
    if ends[0] == ends[1] || ends.contains(&vertex) {
        *slot = None;
        *protected.get_mut(vertex)? = true;
    }
    Some(())
}

fn queue_vertex(
    work: &mut Work,
    queued: &mut [QueueState],
    ticket: &mut usize,
    vertex: usize,
    priority: u16,
) -> Option<()> {
    let flag = queued.get_mut(vertex)?;
    if matches!(flag, QueueState::Idle) {
        *flag = QueueState::Ready;
        work.push(Reverse((priority, *ticket, vertex)));
        *ticket = ticket.checked_add(1)?;
    }
    Some(())
}

/// Reduce a persistent mesh with topology, crease, seam and crossing guards.
///
/// `corner_normals`, when supplied, has exactly one finite vector per index.
/// After exact repeated facets are removed, edge collapses stop at or below the
/// target. Each interior edge collapse removes two triangles, so the final
/// collapse can leave one fewer triangle than requested.
/// The result can contain more triangles than requested, including the unchanged
/// input, when the conservative restrictions prevent further collapses.
///
/// # Errors
/// Returns an error for malformed indices, non-finite data, numerically uncertain triangles, an all-degenerate mesh,
/// oppositely wound duplicate faces, edges shared by more
/// than two distinct faces or with inconsistent winding, or zero-area facets whose
/// removal would open a sealed edge and that no facet with area can absorb.
/// Redundant facets are removed; the first copy keeps its corner normals.
pub fn reduce_mesh(
    positions: &[[f64; 3]],
    indices: &[u32],
    corner_normals: Option<&[[f64; 3]]>,
    target_triangles: usize,
) -> Result<ReducedMesh> {
    reduce_mesh_with_cancel(positions, indices, corner_normals, target_triangles, || {
        false
    })
}

/// Reduce a persistent mesh, stopping cooperatively when `cancel` returns true.
pub fn reduce_mesh_with_cancel(
    positions: &[[f64; 3]],
    indices: &[u32],
    corner_normals: Option<&[[f64; 3]]>,
    target_triangles: usize,
    mut cancel: impl FnMut() -> bool,
) -> Result<ReducedMesh> {
    check_cancel(&mut cancel)?;
    if indices.len() % 3 != 0 {
        return Err(invalid("indices are not triangle triples"));
    }
    for (i, position) in positions.iter().enumerate() {
        check_stride(i, &mut cancel)?;
        if position.iter().any(|x| !x.is_finite()) {
            return Err(invalid("non-finite position"));
        }
    }
    if let Some(normals) = corner_normals {
        if normals.len() != indices.len() {
            return Err(invalid("invalid corner normals"));
        }
        for (i, normal) in normals.iter().enumerate() {
            check_stride(i, &mut cancel)?;
            if normal.iter().any(|x| !x.is_finite()) {
                return Err(invalid("invalid corner normals"));
            }
        }
    }
    let original_triangles = indices.len() / 3;
    check_cancel(&mut cancel)?;
    let topology::PreparedTopology {
        mut protected,
        mut crease,
        retained,
        retiled,
        triangles,
        removed_duplicate_triangles,
        removed_degenerate_triangles,
        closed,
    } = topology::validate_with_cancel(indices, positions, corner_normals, &mut cancel)?;
    let (indices, corner_normals) = match &retiled {
        Some((work, normals)) => (work.as_slice(), normals.as_deref()),
        None => (indices, corner_normals),
    };
    check_cancel(&mut cancel)?;
    let origin = positions.first().copied().unwrap_or([0.; 3]);
    let mut quadrics = filled(positions.len(), Quadric::default())?;
    let mut faces = buffer(triangles)?;
    let mut incident = filled(positions.len(), Vec::<usize>::new())?;
    for (original, tri) in indices.chunks_exact(3).enumerate() {
        check_stride(original, &mut cancel)?;
        if !retained
            .get(original)
            .copied()
            .ok_or_else(|| invariant("invalid retained face"))?
        {
            continue;
        }
        let id = faces.len();
        let [a, b, c] = tri else {
            return Err(invalid("invalid triangle"));
        };
        let vertices = [*a as usize, *b as usize, *c as usize];
        let face = Face { vertices };
        let [p, q, r] =
            face_points(&face, positions).ok_or_else(|| invalid("invalid triangle indices"))?;
        let quadric = Quadric::from_triangle(local(p, origin), local(q, origin), local(r, origin))
            .ok_or_else(|| invalid("triangle is outside the finite quadric range"))?;
        for vertex in vertices {
            let total = quadrics
                .get_mut(vertex)
                .ok_or_else(|| invalid("invalid triangle indices"))?;
            *total = total
                .merge(&quadric)
                .ok_or_else(|| invalid("vertex quadric overflow"))?;
        }
        for vertex in vertices {
            let ids = incident
                .get_mut(vertex)
                .ok_or_else(|| invalid("invalid triangle indices"))?;
            ids.try_reserve(1)
                .map_err(|_| invalid("mesh incidence is too large"))?;
            ids.push(id);
        }
        faces.push(Some(face));
    }
    check_cancel(&mut cancel)?;
    let bvh = collision::Bvh::new_with_cancel(
        faces.len(),
        |id| {
            faces
                .get(id)?
                .as_ref()
                .and_then(|face| face_points(face, positions))
        },
        &mut cancel,
    )?;
    check_cancel(&mut cancel)?;
    let normals = if let Some(normals) = corner_normals {
        let mut grouped = buffer(triangles)?;
        for (id, triangle) in normals.chunks_exact(3).enumerate() {
            check_stride(id, &mut cancel)?;
            if !retained
                .get(id)
                .copied()
                .ok_or_else(|| invariant("invalid retained normal"))?
            {
                continue;
            }
            let &[a, b, c] = triangle else {
                return Err(invalid("invalid corner normals"));
            };
            grouped.push([a, b, c]);
        }
        Some(grouped)
    } else {
        None
    };
    let mut mesh = WorkingMesh {
        positions,
        faces,
        normals,
        incident,
        bvh,
        clear: filled(triangles, false)?,
    };
    drop(retained);
    let mut remaining = triangles;
    let mut pending = Work::new();
    pending
        .try_reserve_exact(positions.len())
        .map_err(|_| invalid("mesh work queue is too large"))?;
    let mut queued = filled(positions.len(), QueueState::Idle)?;
    let mut ticket = 0;
    for (vertex, ids) in mesh.incident.iter().enumerate() {
        check_stride(vertex, &mut cancel)?;
        if protected.get(vertex).copied().unwrap_or(true) {
            continue;
        }
        let Some(link) = star(vertex, &mesh.faces, ids, true) else {
            continue;
        };
        let links = link
            .links()
            .ok_or_else(|| invariant("invalid vertex star size"))?;
        let along = crease.get(vertex).copied().flatten();
        let Some(cost) = links
            .iter()
            .filter(|&&(to, _)| along.is_none_or(|ends| ends.contains(&to)))
            .filter_map(|&(to, _)| score(vertex, to, positions, &quadrics, origin))
            .min()
        else {
            continue;
        };
        queue_vertex(&mut pending, &mut queued, &mut ticket, vertex, band(cost.0))
            .ok_or_else(|| invalid("mesh reduction work queue overflow"))?;
    }
    let mut proposed = buffer(MAX_STAR)?;
    let mut neighbours = buffer(MAX_STAR)?;
    check_cancel(&mut cancel)?;
    let mut attempts = 0usize;
    // The target is a triangle budget. An interior collapse removes two faces,
    // so permit the last legal collapse when only one triangle over budget.
    while remaining > target_triangles && remaining >= 2 {
        if attempts % 256 == 0 {
            check_cancel(&mut cancel)?;
        }
        attempts = attempts.wrapping_add(1);
        let Some(Reverse((priority, _, from))) = pending.pop() else {
            break;
        };
        let flag = queued
            .get_mut(from)
            .ok_or_else(|| invalid("invalid queued vertex"))?;
        let previous = std::mem::replace(flag, QueueState::Idle);
        if priority == 0 && matches!(previous, QueueState::Deferred) {
            queue_vertex(&mut pending, &mut queued, &mut ticket, from, priority)
                .ok_or_else(|| invalid("mesh reduction work queue overflow"))?;
            continue;
        }
        let Some(from_star) = mesh
            .incident
            .get(from)
            .and_then(|ids| star(from, &mesh.faces, ids, true))
        else {
            continue;
        };
        let links = from_star
            .links()
            .ok_or_else(|| invariant("invalid vertex star size"))?;
        let along = crease.get(from).copied().flatten();
        neighbours.clear();
        neighbours.extend(
            links
                .iter()
                .filter(|&&(to, _)| along.is_none_or(|ends| ends.contains(&to)))
                .filter_map(|&(to, _)| score(from, to, positions, &quadrics, origin)),
        );
        neighbours.sort_unstable();
        for &(cost, _, to) in &neighbours {
            let next = band(cost);
            if next > priority {
                queue_vertex(&mut pending, &mut queued, &mut ticket, from, next)
                    .ok_or_else(|| invalid("mesh reduction work queue overflow"))?;
                break;
            }
            if along.is_some_and(|ends| !straight_crease(from, to, ends, positions)) {
                continue;
            }
            let Some(merged) = quadrics.get(from).and_then(|a| a.merge(quadrics.get(to)?)) else {
                continue;
            };
            // The cost orders candidates. It never overrides a guard.
            let Some(Collapse { retained_normal }) =
                mesh.candidate(from, to, &from_star, &mut proposed, &mut cancel)?
            else {
                continue;
            };
            *quadrics
                .get_mut(to)
                .ok_or_else(|| invalid("invalid retained vertex"))? = merged;
            if let Some(ends) = along {
                // The crease edge `from`-`other` becomes `to`-`other`.
                let other = if ends[0] == to { ends[1] } else { ends[0] };
                for (vertex, old, new) in [(to, from, other), (other, from, to)] {
                    relink_crease(&mut crease, &mut protected, vertex, old, new)
                        .ok_or_else(|| invalid("invalid crease vertex"))?;
                }
            }
            let affected = std::mem::take(
                mesh.incident
                    .get_mut(from)
                    .ok_or_else(|| invalid("invalid collapse vertex"))?,
            );
            let mut changed = proposed.iter().peekable();
            for id in affected {
                let slot = mesh
                    .faces
                    .get_mut(id)
                    .ok_or_else(|| invalid("invalid affected face"))?;
                let face = slot
                    .take()
                    .ok_or_else(|| invalid("missing affected face"))?;
                for vertex in face.vertices {
                    if vertex == from {
                        continue;
                    }
                    let ids = mesh
                        .incident
                        .get_mut(vertex)
                        .ok_or_else(|| invalid("invalid incident vertex"))?;
                    let i = ids
                        .iter()
                        .position(|&other| other == id)
                        .ok_or_else(|| invalid("missing incident face"))?;
                    // Remove by moving the last face ID into its slot. `i` was found
                    // in this vec; the slot is absent only when it was the last one.
                    let last = ids
                        .pop()
                        .ok_or_else(|| invariant("empty incident face list"))?;
                    if let Some(slot) = ids.get_mut(i) {
                        *slot = last;
                    }
                    if !protected.get(vertex).copied().unwrap_or(true) {
                        // Flat regions have many zero-cost ties. Let untouched
                        // stars go first instead of growing a long fan in
                        // the input's vertex order.
                        if priority == 0 {
                            let flag = queued
                                .get_mut(vertex)
                                .ok_or_else(|| invalid("invalid incident vertex"))?;
                            if matches!(flag, QueueState::Ready) {
                                *flag = QueueState::Deferred;
                            }
                        }
                        queue_vertex(&mut pending, &mut queued, &mut ticket, vertex, priority)
                            .ok_or_else(|| invalid("mesh reduction work queue overflow"))?;
                    }
                }
                if face.vertices.contains(&to) {
                    remaining -= 1;
                    mesh.bvh.update(id, None)?;
                } else {
                    let replacement = changed
                        .next_if(|replacement| replacement.id == id)
                        .ok_or_else(|| invalid("missing replacement face"))?;
                    let face = replacement.face;
                    if let Some(normals) = &mut mesh.normals {
                        let corner = face
                            .vertices
                            .iter()
                            .position(|&v| v == to)
                            .ok_or_else(|| invalid("missing retained corner"))?;
                        let value =
                            retained_normal.ok_or_else(|| invalid("missing retained normal"))?;
                        *normals
                            .get_mut(id)
                            .and_then(|n| n.get_mut(corner))
                            .ok_or_else(|| invalid("missing replacement normal"))? = value;
                    }
                    for vertex in face.vertices {
                        let ids = mesh
                            .incident
                            .get_mut(vertex)
                            .ok_or_else(|| invariant("invalid replacement vertex"))?;
                        ids.try_reserve(1)
                            .map_err(|_| invalid("mesh incidence is too large"))?;
                        ids.push(id);
                    }
                    mesh.bvh.update(id, Some(replacement.points))?;
                    *slot = Some(face);
                    *mesh
                        .clear
                        .get_mut(id)
                        .ok_or_else(|| invalid("invalid replacement face id"))? = true;
                }
            }
            break;
        }
    }
    check_cancel(&mut cancel)?;
    let mut out_positions = Vec::new();
    let mut remap = buffer(positions.len())?;
    for (i, (position, used)) in positions.iter().zip(&mesh.incident).enumerate() {
        check_stride(i, &mut cancel)?;
        if used.is_empty() {
            remap.push(None);
        } else {
            let index = u32::try_from(out_positions.len())
                .map_err(|_| invalid("vertex index exceeds u32"))?;
            out_positions
                .try_reserve(1)
                .map_err(|_| invalid("mesh output is too large"))?;
            remap.push(Some(index));
            out_positions.push(*position);
        }
    }
    let mut out_indices = buffer(remaining * 3)?;
    let mut out_normals = corner_normals.map(|_| buffer(remaining * 3)).transpose()?;
    for (id, face) in mesh.faces.into_iter().enumerate() {
        check_stride(id, &mut cancel)?;
        let Some(face) = face else { continue };
        for vertex in face.vertices {
            out_indices.push(
                remap
                    .get(vertex)
                    .copied()
                    .flatten()
                    .ok_or_else(|| invalid("invalid output vertex"))?,
            );
        }
        if let (Some(out), Some(normals)) = (&mut out_normals, &mesh.normals) {
            out.extend(
                normals
                    .get(id)
                    .ok_or_else(|| invalid("missing output normal"))?,
            );
        }
    }
    check_cancel(&mut cancel)?;
    Ok(ReducedMesh {
        positions: out_positions,
        indices: out_indices,
        corner_normals: out_normals,
        original_triangles,
        removed_duplicate_triangles,
        removed_degenerate_triangles,
        reduced_triangles: remaining,
        closed,
    })
}

/// Reduce while restoring the global outward-winding convention after exact
/// facet cleanup repairs a closed topology.
/// Ordinary reduction itself preserves the first retained winding. Inputs with no
/// removed facets retain their previous path and are not subjected to a new
/// volume test. Open normalized meshes retain their winding too.
///
/// # Errors
/// The errors from reduction, cancellation, or an uncertified nonzero volume sign
/// for a newly normalized closed mesh.
pub fn reduce_mesh_normalized_outward_with_cancel(
    positions: &[[f64; 3]],
    indices: &[u32],
    corner_normals: Option<&[[f64; 3]]>,
    target_triangles: usize,
    mut cancel: impl FnMut() -> bool,
) -> Result<ReducedMesh> {
    let mesh = reduce_mesh_with_cancel(
        positions,
        indices,
        corner_normals,
        target_triangles,
        &mut cancel,
    )?;
    finalize_repaired_closed_mesh(mesh, &mut cancel)
}

fn finalize_repaired_closed_mesh(
    mut mesh: ReducedMesh,
    cancel: &mut impl FnMut() -> bool,
) -> Result<ReducedMesh> {
    if (mesh.removed_duplicate_triangles == 0 && mesh.removed_degenerate_triangles == 0)
        || !mesh.closed
    {
        return Ok(mesh);
    }
    check_cancel(cancel)?;
    let origin = mesh
        .positions
        .first()
        .copied()
        .map_or(crate::math::Vec3::ZERO, crate::math::Vec3::from);
    let mut volume = volume::Volume::certified(origin);
    for (id, triangle) in mesh.indices.chunks_exact(3).enumerate() {
        check_stride(id, cancel)?;
        let [a, b, c] = triangle else {
            return Err(invariant("invalid compact triangle"));
        };
        let point = |i: u32| {
            mesh.positions
                .get(i as usize)
                .copied()
                .map(crate::math::Vec3::from)
                .ok_or_else(|| invariant("invalid compact vertex"))
        };
        volume.add([point(*a)?, point(*b)?, point(*c)?]);
    }
    let sign = volume.sign().ok_or_else(|| {
        SolidError::mass(
            OPERATION,
            crate::error::mass::MassFailure::MeshVolumeSignUncertain,
        )
    })?;
    if sign == core::cmp::Ordering::Less {
        for (id, triangle) in mesh.indices.chunks_exact_mut(3).enumerate() {
            check_stride(id, cancel)?;
            let [_, b, c] = triangle else {
                return Err(invariant("invalid compact triangle"));
            };
            std::mem::swap(b, c);
        }
        if let Some(normals) = &mut mesh.corner_normals {
            for (id, triangle) in normals.chunks_exact_mut(3).enumerate() {
                check_stride(id, cancel)?;
                let [_, b, c] = triangle else {
                    return Err(invariant("invalid compact normals"));
                };
                std::mem::swap(b, c);
            }
        }
    }
    check_cancel(cancel)?;
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    fn grid(n: u32) -> (Vec<[f64; 3]>, Vec<u32>) {
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        for y in 0..=n {
            for x in 0..=n {
                positions.push([f64::from(x), f64::from(y), 0.0]);
            }
        }
        for y in 0..n {
            for x in 0..n {
                let a = y * (n + 1) + x;
                let b = a + 1;
                let c = a + n + 1;
                let d = c + 1;
                indices.extend([a, b, d, a, d, c]);
            }
        }
        (positions, indices)
    }

    fn area(positions: &[[f64; 3]], indices: &[u32]) -> f64 {
        indices
            .chunks_exact(3)
            .map(|t| {
                let [a, b, c] = [
                    positions[t[0] as usize],
                    positions[t[1] as usize],
                    positions[t[2] as usize],
                ];
                let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                assert!(cross > 0.0);
                cross * 0.5
            })
            .sum()
    }

    #[test]
    fn plane_cut_on_grid_edges_does_not_duplicate_corners_or_cap_the_cut() {
        use crate::mesh_cut::{cut, Keep, Source};
        let (positions, indices) = grid_cube(2);
        let triangles: Vec<_> = indices
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        let source = Source {
            positions: &positions,
            triangles: &triangles,
            normals: &[],
        };
        let sliced = cut(source, [0., 0., 1.], [0., 0., 1.], Keep::Both, 48, || false).unwrap();
        assert_eq!((sliced.contours.loops, sliced.contours.chains), (1, 0));
        let top = sliced.positive.unwrap();
        let bottom = sliced.negative.unwrap();
        for piece in [&top, &bottom] {
            assert_eq!(piece.triangles.len(), 24);
            assert_eq!(piece.positions.iter().filter(|p| p[2] == 1.).count(), 8);
            assert!(piece.positions.iter().all(|p| positions.contains(p)));
        }
        let flipped = cut(
            source,
            [0., 0., 1.],
            [0., 0., -1.],
            Keep::Positive,
            48,
            || false,
        )
        .unwrap();
        assert_eq!(flipped.positive.unwrap(), bottom);
        assert!(flipped.negative.is_none());
    }

    #[test]
    fn open_scan_keeps_the_shared_crossing_and_its_two_shading_normals() {
        use crate::mesh_cut::{cut, Keep, Source};
        let (positions, indices) = grid(1);
        let triangles: Vec<_> = indices
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        let a = [0., 0., 1.];
        let b = [0., 1., 0.];
        let source = Source {
            positions: &positions,
            triangles: &triangles,
            normals: &[[a; 3], [b; 3]],
        };
        let origin = [0.25, 0., 0.];
        let normal = [1., 0., 0.];
        let result = cut(source, origin, normal, Keep::Both, 3, || false).unwrap();
        assert_eq!((result.contours.loops, result.contours.chains), (0, 1));
        for (piece, expected) in [
            (result.positive.unwrap(), 0.75),
            (result.negative.unwrap(), 0.25),
        ] {
            assert_eq!(
                area(&piece.positions, piece.triangles.as_flattened()),
                expected
            );
            assert_eq!(piece.positions.len(), 5);
            assert_eq!(piece.triangles.len(), 3);
            let shared = piece
                .positions
                .iter()
                .position(|p| *p == [0.25, 0.25, 0.])
                .unwrap() as u32;
            let normals: Vec<_> = piece
                .triangles
                .iter()
                .zip(&piece.normals)
                .filter(|(face, _)| face.contains(&shared))
                .map(|(_, n)| *n)
                .collect();
            assert!(normals.contains(&[a; 3]));
            assert!(normals.contains(&[b; 3]));
        }
        assert!(cut(source, origin, normal, Keep::Negative, 2, || false).is_err());
    }

    #[test]
    fn zero_area_facets_do_not_block_reduction_of_a_valid_grid() {
        let (mut positions, indices) = grid(4);
        let clean = reduce_mesh(&positions, &indices, None, 9).unwrap();
        let extra = positions.len() as u32;
        positions.extend([[8., 0., 0.], [9., 0., 0.], [10., 0., 0.]]);
        for facet in [[extra, extra + 1, extra + 2], [1, 0, 2]] {
            let mut dirty = indices.clone();
            dirty.extend(facet);
            let result = reduce_mesh(&positions, &dirty, None, 9).unwrap();
            assert_eq!(result.indices, clean.indices);
            assert_eq!(result.positions, clean.positions);
            assert_eq!(result.original_triangles, clean.original_triangles + 1);
            assert_eq!(result.removed_duplicate_triangles, 0);
            assert_eq!(result.removed_degenerate_triangles, 1);
        }
    }

    #[test]
    fn nonzero_thin_facets_are_not_discarded() {
        let (mut positions, mut indices) = grid(4);
        let extra = positions.len() as u32;
        positions.extend([[8., 0., 0.], [9., 0., 0.], [10., 0.00001, 0.]]);
        indices.extend([extra, extra + 1, extra + 2]);
        let result = reduce_mesh(&positions, &indices, None, 9).unwrap();
        assert!(result.positions.contains(&[10., 0.00001, 0.]));
        assert_eq!(result.removed_degenerate_triangles, 0);
    }

    #[test]
    fn mesh_without_any_surface_is_refused() {
        let error = reduce_mesh(
            &[[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]],
            &[0, 1, 2],
            None,
            1,
        )
        .unwrap_err();
        assert!(error.to_string().contains("no triangles with nonzero area"));
    }

    #[test]
    fn uncertain_orientation_is_not_a_zero_area_certificate() {
        let (mut positions, mut indices) = grid(4);
        // An earlier zero-area facet is skipped. The next facet is not collinear,
        // but its determinant underflows. The error must identify the input facet,
        // not its position in the retained list.
        let extra = positions.len() as u32;
        positions.extend([[0., 0., 2.], [1., 0., 2.], [2., 0., 2.]]);
        indices.extend([extra, extra + 1, extra + 2]);
        let triangle = indices.len() / 3;
        let extra = positions.len() as u32;
        positions.extend([[0., 0., 1.], [1e-170, 0., 1.], [0., 1e-170, 1.]]);
        let vertices = [extra, extra + 1, extra + 2];
        indices.extend(vertices);
        let error = reduce_mesh(&positions, &indices, None, 9).unwrap_err();
        let expected = format!(
            "numerically uncertain triangle at input index {triangle} (zero-based), vertices {vertices:?}"
        );
        assert!(
            error.to_string().contains(&expected),
            "expected original input location: {expected}; got {error}"
        );
    }

    #[test]
    fn closed_mesh_restores_outward_winding_after_zero_area_cleanup() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [0., 0., 2.],
            [4., 0., 0.],
        ];
        let inward_with_extra = [0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2, 0, 1, 4];
        let result = reduce_mesh_normalized_outward_with_cancel(
            &positions,
            &inward_with_extra,
            None,
            1,
            || false,
        )
        .unwrap();
        assert!(result.closed);
        assert_eq!(result.removed_degenerate_triangles, 1);
        assert_eq!(result.indices, [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3]);
    }

    #[test]
    fn zero_area_sliver_that_seals_a_closed_mesh_is_retiled_with_its_neighbour() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [0., 0., 2.],
            [1., 0., 0.],
        ];
        // The underside uses edge (0, 1), while the adjacent face splits it
        // at 4. The final collinear triangle pairs all three unmatched edges.
        let indices = [0, 2, 1, 0, 4, 3, 4, 1, 3, 0, 3, 2, 1, 2, 3, 0, 1, 4];
        let open = topology::validate_with_cancel(&indices[..15], &positions, None, &mut || false)
            .unwrap();
        assert!(!open.closed);
        // The underside (1, 0, 2) is cut at 4 into (0, 2, 4) and (2, 1, 4);
        // the second piece takes the sliver's slot.
        let sealed =
            topology::validate_with_cancel(&indices, &positions, None, &mut || false).unwrap();
        assert!(sealed.closed);
        assert_eq!(sealed.triangles, 6);
        assert_eq!(
            sealed.retiled.unwrap().0,
            [0, 2, 4, 0, 4, 3, 4, 1, 3, 0, 3, 2, 1, 2, 3, 2, 1, 4]
        );
        let result = reduce_mesh(&positions, &indices, None, 4).unwrap();
        assert!(result.closed);
        assert_eq!(result.removed_degenerate_triangles, 1);
        assert_eq!(result.removed_duplicate_triangles, 0);
        // The tetrahedron's volume, 2^3 / 6, is unchanged.
        assert!((volume(&result.positions, &result.indices) - 8.0 / 6.0).abs() < 1e-12);
    }

    #[test]
    fn stray_zero_area_facet_does_not_hide_a_crack_sealing_sliver() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [0., 0., 2.],
            [1., 0., 0.],
            [8., 0., 0.],
            [9., 0., 0.],
            [10., 0., 0.],
        ];
        let indices = [
            0, 2, 1, 0, 4, 3, 4, 1, 3, 0, 3, 2, 1, 2, 3, 0, 1, 4, // Seals the split edge.
            5, 6, 7, // Unrelated and intentionally open.
        ];
        // The seal is retiled into its neighbour; the stray facet is dropped.
        let result = reduce_mesh(&positions, &indices, None, 4).unwrap();
        assert!(result.closed);
        assert_eq!(result.removed_degenerate_triangles, 2);
        assert!(!result.positions.contains(&[9., 0., 0.]));
        assert!((volume(&result.positions, &result.indices) - 8.0 / 6.0).abs() < 1e-12);
    }

    #[test]
    fn stray_zero_area_facet_does_not_hide_a_chained_seal() {
        let positions = [
            [0., 0., 0.],
            [8., 0., 0.],
            [0., 8., 0.],
            [0., 0., 8.],
            [2., 0., 0.],
            [4., 0., 0.],
            [16., 0., 0.],
            [17., 0., 0.],
            [18., 0., 0.],
        ];
        let indices = [
            0, 2, 1, 0, 4, 3, 4, 5, 3, 5, 1, 3, 0, 3, 2, 1, 2, 3, 0, 1, 4, 4, 1,
            5, // Together seal the split edge; neither seals it alone.
            6, 7, 8, // A different edge-connected component.
        ];
        // (0, 1, 4) cuts the underside (1, 0, 2) at 4 into (0, 2, 4) and
        // (2, 1, 4); that piece gives (4, 1, 5) a neighbour to cut at 5, into
        // (4, 2, 5) and (2, 1, 5).
        let sealed =
            topology::validate_with_cancel(&indices, &positions, None, &mut || false).unwrap();
        assert!(sealed.closed);
        assert_eq!(
            sealed.retiled.unwrap().0[..24],
            [0, 2, 4, 0, 4, 3, 4, 5, 3, 5, 1, 3, 0, 3, 2, 1, 2, 3, 4, 2, 5, 2, 1, 5]
        );
        let result = reduce_mesh(&positions, &indices, None, 5).unwrap();
        assert!(result.closed);
        assert_eq!(result.removed_degenerate_triangles, 3);
        assert!((volume(&result.positions, &result.indices) - 512.0 / 6.0).abs() < 1e-9);
    }

    #[test]
    fn chained_seal_listed_before_the_seal_it_waits_for_is_still_retiled() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [0., 0., 2.],
            [1., 0., 0.],
            [0.5, 0., 0.],
        ];
        // The side face splits edge 0-1 at 4 and 5. The seal (0, 4, 5) comes
        // first, but its long edge 0-4 is paired only with the other seal
        // (0, 1, 4), so it waits. Once (0, 1, 4) cuts the underside (1, 0, 2)
        // at 4, the cut (0, 2, 4) holds 4-0 and must hand (0, 4, 5) its
        // neighbour, which it then cuts at 5 into (0, 2, 5) and (2, 4, 5).
        let indices = [
            0, 2, 1, 0, 5, 3, 5, 4, 3, 4, 1, 3, 0, 3, 2, 1, 2, 3, 0, 4, 5, 0, 1, 4,
        ];
        let sealed =
            topology::validate_with_cancel(&indices, &positions, None, &mut || false).unwrap();
        assert!(sealed.closed);
        assert_eq!(sealed.triangles, 8);
        assert_eq!(
            sealed.retiled.unwrap().0,
            [0, 2, 5, 0, 5, 3, 5, 4, 3, 4, 1, 3, 0, 3, 2, 1, 2, 3, 2, 4, 5, 2, 1, 4]
        );
        let result = reduce_mesh(&positions, &indices, None, 8).unwrap();
        assert!(result.closed);
        assert_eq!(result.removed_degenerate_triangles, 2);
        assert!((volume(&result.positions, &result.indices) - 8.0 / 6.0).abs() < 1e-12);
    }

    #[test]
    fn zero_area_triangles_dropped_from_an_open_mesh_are_not_retiled() {
        let positions = [
            [0., 0., 64.],
            [24., 24., 64.],
            [64., 64., 64.],
            [48., 48., 64.],
            [0., 64., 64.],
        ];
        // One triangle (0, 2, 4) with three zero-area ones along its edge 0-2.
        // The first, (0, 1, 2), could cut it at 1, but its other edges are
        // paired only with the other two slivers. Dropping all three leaves
        // the open mesh whole, so they are dropped and nothing is cut.
        let indices = [0, 1, 2, 0, 3, 1, 0, 2, 4, 1, 3, 2];
        let result = reduce_mesh(&positions, &indices, None, 3).unwrap();
        assert!(!result.closed);
        assert_eq!(result.removed_degenerate_triangles, 3);
        assert_eq!(result.reduced_triangles, 1);
        assert_eq!(result.indices.len(), 3);
        let [a, b, c] = [0, 1, 2].map(|k| result.positions[result.indices[k] as usize]);
        let cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        assert_eq!(cross.abs() / 2.0, 2048.0);
    }

    #[test]
    fn retiled_corner_normal_stays_finite_between_extreme_opposite_normals() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [0., 0., 2.],
            [1., 0., 0.],
        ];
        let indices = [0, 2, 1, 0, 4, 3, 4, 1, 3, 0, 3, 2, 1, 2, 3, 0, 1, 4];
        // The underside's corners at 0 and 1 carry finite normals whose
        // difference overflows. The sliver's middle vertex 4 is halfway along
        // 0-1, so its interpolated normal is their mean, [0, 0, 1].
        let mut normals = vec![[0., 0., -1.]; indices.len()];
        normals[0] = [f64::MAX, 0., 1.];
        normals[2] = [-f64::MAX, 0., 1.];
        let sealed = topology::validate_with_cancel(
            &indices,
            &positions,
            Some(normals.as_slice()),
            &mut || false,
        )
        .unwrap();
        assert!(sealed.closed);
        let retiled = sealed.retiled.unwrap().1.unwrap();
        assert_eq!(
            retiled[..3],
            [[f64::MAX, 0., 1.], [0., 0., -1.], [0., 0., 1.]]
        );
        assert_eq!(
            retiled[15..],
            [[0., 0., -1.], [-f64::MAX, 0., 1.], [0., 0., 1.]]
        );
        let result = reduce_mesh(&positions, &indices, Some(normals.as_slice()), 6).unwrap();
        assert!(result.closed);
        let normals = result.corner_normals.unwrap();
        assert!(normals.iter().flatten().all(|x| x.is_finite()));
    }

    #[test]
    fn chained_zero_area_flaps_on_an_open_grid_are_removed() {
        let (mut positions, mut indices) = grid(4);
        let clean = reduce_mesh(&positions, &indices, None, 9).unwrap();
        let outside = positions.len() as u32;
        positions.push([-1., 0., 0.]);
        indices.extend([1, 0, 2, 2, 0, outside]);
        let result = reduce_mesh(&positions, &indices, None, 9).unwrap();
        assert_eq!(result.indices, clean.indices);
        assert_eq!(result.positions, clean.positions);
        assert_eq!(result.removed_degenerate_triangles, 2);
    }

    #[test]
    fn chained_zero_area_seal_in_an_open_grid_is_retiled_without_a_crack() {
        let positions = [
            [0., 0., 0.],
            [8., 0., 0.],
            [0., 8., 0.],
            [0., -8., 0.],
            [2., 0., 0.],
            [4., 0., 0.],
            [8., 8., 0.],
            [8., -8., 0.],
        ];
        // An open planar grid: one side uses a long edge (0, 1), while the
        // other uses the three short edges through 4 and 5. The last two
        // zero-area facets jointly seal that interior T-junction.
        let indices = [
            0, 2, 1, 2, 6, 1, 0, 4, 3, 4, 5, 3, 5, 1, 3, 3, 1, 7, 0, 1, 4, 4, 1, 5,
        ];
        let result = reduce_mesh(&positions, &indices, None, 4).unwrap();
        assert!(!result.closed);
        assert_eq!(result.removed_degenerate_triangles, 2);
        // Every triangle keeps the input's clockwise winding, and together they
        // still cover the two 8 x 8 squares on either side of 0-1: area 128.
        let crosses = result.indices.chunks_exact(3).map(|t| {
            let [a, b, c] = [0, 1, 2].map(|k| result.positions[t[k] as usize]);
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        });
        let mut total = 0.0;
        for cross in crosses {
            assert!(cross < 0.0);
            total -= cross / 2.0;
        }
        assert!((total - 128.0).abs() < 1e-12);
    }

    #[test]
    fn zero_area_triangles_sealing_each_others_long_edge_are_still_refused() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [0., 0., 2.],
            [1., 0., 0.],
            [0.5, 0., 0.],
        ];
        // Edge 0-1 is split at 4 on the side face and at 5 on the underside.
        // The two slivers (0, 1, 4) and (1, 0, 5) pair each other along 0-1,
        // so neither has a facet with area to be cut at its middle vertex.
        let indices = [
            0, 4, 3, 4, 1, 3, 1, 5, 2, 5, 0, 2, 0, 3, 2, 1, 2, 3, 0, 1, 4, 1, 0, 5,
        ];
        let error = reduce_mesh(&positions, &indices, None, 4).unwrap_err();
        let diagnostic = error.to_string();
        assert!(
            diagnostic.contains("removing zero-area triangles would expose a boundary edge"),
            "{error}"
        );
        assert!(
            diagnostic.contains("input index 6 (zero-based), vertices [0, 1, 4]"),
            "{error}"
        );
    }

    #[test]
    fn cancellation_stops_after_reduction_has_started() {
        let (positions, indices) = grid(100);
        let mut full_run_checks = 0;
        let complete = reduce_mesh_with_cancel(&positions, &indices, None, 1000, || {
            full_run_checks += 1;
            false
        })
        .unwrap();
        assert!(complete.reduced_triangles < complete.original_triangles);
        let stop_at = full_run_checks / 2;
        assert!(stop_at > 1);
        let mut checks = 0;
        let cancelled = reduce_mesh_with_cancel(&positions, &indices, None, 1000, || {
            checks += 1;
            checks >= stop_at
        });
        assert!(cancelled.unwrap_err().is_cancelled());
        assert_eq!(checks, stop_at, "cancelled work must not continue");
    }

    #[test]
    fn planar_grid_reduces_without_changing_area_or_boundary() {
        let (positions, indices) = grid(8);
        let result = reduce_mesh(&positions, &indices, None, 80).unwrap();
        assert!(result.reduced_triangles < result.original_triangles);
        assert!(result.reduced_triangles >= 80);
        assert_eq!(result.indices.len(), 3 * result.reduced_triangles);
        assert!(result.positions.len() < positions.len());
        assert_eq!(area(&result.positions, &result.indices), 64.0);
        for y in 0..=8 {
            for x in 0..=8 {
                if x == 0 || x == 8 || y == 0 || y == 8 {
                    assert!(result
                        .positions
                        .contains(&[f64::from(x), f64::from(y), 0.0]));
                }
            }
        }
    }

    #[test]
    fn an_interior_fan_reduces_to_fixed_boundary_and_keeps_corner_attributes() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [2., 2., 0.],
            [0., 2., 0.],
            [1., 1., 0.],
        ];
        let faces = [0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4];
        let vertex_normals = [
            [0., 0., 1.],
            [0.6, 0., 0.8],
            [0., 0.6, 0.8],
            [-0.6, 0., 0.8],
            [0., -0.6, 0.8],
        ];
        let normals = faces.map(|i| vertex_normals[i as usize]);
        let result = reduce_mesh(&positions, &faces, Some(&normals), 2).unwrap();
        assert_eq!(result.reduced_triangles, 2);
        assert_eq!(result.positions, positions[..4]);
        assert_eq!(area(&result.positions, &result.indices), 4.);
        let mut edges = std::collections::BTreeMap::new();
        for t in result.indices.chunks_exact(3) {
            for [a, b] in [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]] {
                *edges.entry([a.min(b), a.max(b)]).or_insert(0) += 1;
            }
        }
        let boundary: Vec<_> = edges
            .into_iter()
            .filter_map(|(edge, n)| (n == 1).then_some(edge))
            .collect();
        assert_eq!(boundary, [[0, 1], [0, 3], [1, 2], [2, 3]]);
        let expected: Vec<_> = result
            .indices
            .iter()
            .map(|&i| vertex_normals[i as usize])
            .collect();
        assert_eq!(result.corner_normals, Some(expected));
    }

    #[test]
    fn reduction_reaches_the_budget_when_triangle_parity_differs() {
        let mut positions = vec![
            [0., 0., 0.],
            [2., 0., 0.],
            [2., 2., 0.],
            [0., 2., 0.],
            [1., 1., 0.],
        ];
        let mut faces = vec![0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4];
        let even = reduce_mesh(&positions, &faces, None, 3).unwrap();
        assert_eq!(even.reduced_triangles, 2);
        assert_eq!(area(&even.positions, &even.indices), 4.0);
        assert!(!even.closed);

        // A disconnected, protected triangle changes the parity but adds no
        // eligible collapse. The square fan must still lose two faces.
        positions.extend([[4., 0., 0.], [6., 0., 0.], [4., 1., 0.]]);
        faces.extend([5, 6, 7]);
        let odd = reduce_mesh(&positions, &faces, None, 4).unwrap();
        assert_eq!(odd.reduced_triangles, 3);
        assert_eq!(area(&odd.positions, &odd.indices), 5.0);
        assert!(!odd.closed);
    }

    #[test]
    fn tilted_planar_grid_reduces_and_keeps_its_plane() {
        let (mut positions, indices) = grid(8);
        for p in &mut positions {
            let [x, y, _] = *p;
            *p = [x + y, x - y, x + 2.0 * y];
        }
        let result = reduce_mesh(&positions, &indices, None, 80).unwrap();
        assert!(result.reduced_triangles < result.original_triangles);
        assert!(result.positions.len() < positions.len());
        for p in &result.positions {
            assert!(positions.contains(p));
            assert_eq!(2.0 * p[2], 3.0 * p[0] - p[1]);
        }
    }

    #[test]
    fn normal_seams_are_preserved() {
        let (positions, indices) = grid(5);
        let normals: Vec<_> = indices
            .iter()
            .enumerate()
            .map(|(i, _)| [i as f64, 0.0, 1.0])
            .collect();
        let result = reduce_mesh(&positions, &indices, Some(&normals), 0).unwrap();
        assert_eq!(result.indices, indices);
        assert_eq!(result.corner_normals, Some(normals));
    }

    #[test]
    fn a_corner_normal_seam_at_only_one_endpoint_protects_the_edge() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [2., 2., 0.],
            [0., 2., 0.],
            [1., 1., 0.],
        ];
        let indices = [0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4];
        let mut normals = [[0., 0., 1.]; 12];
        normals[1] = [0.6, 0., 0.8];
        let result = reduce_mesh(&positions, &indices, Some(&normals), 2).unwrap();
        assert_eq!(result.indices, indices);
        assert_eq!(result.corner_normals.as_deref(), Some(normals.as_slice()));

        // A change in length alone does not create a shading seam.
        normals[1] = [0., 0., 1.];
        normals[2] = [0., 0., 2.];
        let result = reduce_mesh(&positions, &indices, Some(&normals), 2).unwrap();
        assert_eq!(result.reduced_triangles, 2);
        assert_eq!(area(&result.positions, &result.indices), 4.);
    }

    #[test]
    fn gently_curved_scan_reduces() {
        let (mut positions, indices) = grid(8);
        for p in &mut positions {
            p[2] = 0.01 * (p[0] * p[0] + p[1] * p[1]) + 0.001 * ((p[0] + p[1]) % 2.0);
        }
        let result = reduce_mesh(&positions, &indices, None, 80).unwrap();
        assert!(result.reduced_triangles < result.original_triangles);
        assert!(result.reduced_triangles >= 80);
        assert_eq!(result.indices.len(), 3 * result.reduced_triangles);
    }

    #[test]
    fn malformed_meshes_are_refused() {
        let (positions, indices) = grid(2);
        assert!(reduce_mesh(&positions, &[0, 1], None, 0).is_err());
        assert!(reduce_mesh(&positions, &[0, 1, u32::MAX], None, 0).is_err());
        assert!(reduce_mesh(&positions, &indices, Some(&[]), 0).is_err());
        assert!(reduce_mesh(&positions, &[0, 1, 4, 0, 1, 3], None, 0).is_err());
        let mut bad = positions;
        bad[0][0] = f64::NAN;
        assert!(reduce_mesh(&bad, &indices, None, 0).is_err());
    }

    fn volume(positions: &[[f64; 3]], indices: &[u32]) -> f64 {
        indices
            .chunks_exact(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| positions[t[k] as usize]);
                (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]))
                    / 6.0
            })
            .sum()
    }

    // A closed n-by-n-by-n cube whose six faces are welded square grids.
    pub(super) fn grid_cube(n: u32) -> (Vec<[f64; 3]>, Vec<u32>) {
        let mut positions = Vec::new();
        let mut index = std::collections::HashMap::new();
        let mut indices = Vec::new();
        let mut vertex = |p: [u32; 3]| {
            *index.entry(p).or_insert_with(|| {
                positions.push(p.map(f64::from));
                positions.len() as u32 - 1
            })
        };
        for axis in 0..3 {
            for side in [0, n] {
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                for i in 0..n {
                    for j in 0..n {
                        let at = |di: u32, dj: u32| {
                            let mut p = [0; 3];
                            p[axis] = side;
                            p[u] = i + di;
                            p[v] = j + dj;
                            p
                        };
                        let quad = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)].map(&mut vertex);
                        let [a, b, c, d] = if side == n {
                            quad
                        } else {
                            [quad[0], quad[3], quad[2], quad[1]]
                        };
                        indices.extend([a, b, c, a, c, d]);
                    }
                }
            }
        }
        (positions, indices)
    }

    #[test]
    fn vertices_inside_a_straight_crease_slide_along_it() {
        // Every edge vertex of the cube lies inside a crease. Kept fixed, they left
        // 12 * (n - 1) + 8 vertices and at least twice that many triangles.
        let n = 8;
        let (positions, indices) = grid_cube(n);
        let fixed_floor = 2 * (12 * (n as usize - 1) + 8) - 4;
        let reduced = reduce_mesh(&positions, &indices, None, 12).unwrap();
        assert!(reduced.closed);
        assert!(
            reduced.reduced_triangles < fixed_floor / 2,
            "{} triangles",
            reduced.reduced_triangles
        );
        let expected = f64::from(n * n * n);
        assert!((volume(&reduced.positions, &reduced.indices) - expected).abs() < 1e-9);
        // The eight corners stay and nothing leaves the cube's surface.
        for corner in 0..8u32 {
            let p = [corner & 1, (corner >> 1) & 1, corner >> 2].map(|b| f64::from(b * n));
            assert!(reduced.positions.contains(&p));
        }
        let on_surface = |p: &[f64; 3]| p.iter().any(|&x| x == 0.0 || x == f64::from(n));
        assert!(reduced.positions.iter().all(on_surface));
    }

    #[test]
    fn a_crease_that_turns_at_a_vertex_keeps_that_vertex() {
        // A 16-sided prism with subdivided sides: the side faces meet below the
        // sharp-edge angle, so each rim vertex lies inside the rim crease, which
        // turns 22.5 degrees there.
        let (sides, rings) = (16u32, 6u32);
        let mut positions = Vec::new();
        for k in 0..=rings {
            for i in 0..sides {
                let a = std::f64::consts::TAU * f64::from(i) / f64::from(sides);
                positions.push([10.0 * det::cos(a), 10.0 * det::sin(a), f64::from(k)]);
            }
        }
        let ring = |k: u32, i: u32| k * sides + i % sides;
        let mut indices = Vec::new();
        for k in 0..rings {
            for i in 0..sides {
                let [a, b, c, d] = [
                    ring(k, i),
                    ring(k, i + 1),
                    ring(k + 1, i + 1),
                    ring(k + 1, i),
                ];
                indices.extend([a, b, c, a, c, d]);
            }
        }
        let bottom = positions.len() as u32;
        positions.push([0.0, 0.0, 0.0]);
        let top = bottom + 1;
        positions.push([0.0, 0.0, f64::from(rings)]);
        for i in 0..sides {
            indices.extend([bottom, ring(0, i + 1), ring(0, i)]);
            indices.extend([top, ring(rings, i), ring(rings, i + 1)]);
        }
        let before = volume(&positions, &indices);
        let reduced = reduce_mesh(&positions, &indices, None, 4).unwrap();
        assert!(reduced.reduced_triangles < indices.len() / 3);
        for i in 0..sides {
            for k in [0, rings] {
                assert!(reduced.positions.contains(&positions[ring(k, i) as usize]));
            }
        }
        assert!((volume(&reduced.positions, &reduced.indices) - before).abs() < 1e-9);
    }

    #[test]
    fn a_zero_area_triangle_sealing_a_split_cube_edge_is_retiled_and_the_cube_stays_closed() {
        // A closed 4 x 4 x 4 grid cube. One triangle (a, b, c) is split at the
        // midpoint m of a-b into (a, m, c) and (m, b, c), and the crack this
        // opens against the neighbour across a-b is sealed by the collinear
        // triangle (a, b, m): still closed, 194 triangles.
        let (mut positions, mut indices) = grid_cube(4);
        let [a, b, c] = [indices[0], indices[1], indices[2]];
        let [pa, pb] = [positions[a as usize], positions[b as usize]];
        let m = positions.len() as u32;
        positions.push([0, 1, 2].map(|k| (pa[k] + pb[k]) / 2.0));
        indices.drain(0..3);
        indices.extend([a, m, c, m, b, c, a, b, m]);
        assert!(topology::validate_with_cancel(&indices, &positions, None, &mut || false).is_ok());
        let reduced = reduce_mesh(&positions, &indices, None, 97).unwrap();
        assert!(reduced.closed);
        assert_eq!(reduced.original_triangles, 194);
        assert_eq!(reduced.removed_degenerate_triangles, 1);
        assert!(reduced.reduced_triangles < 194);
        // The neighbour across a-b is cut at m, which lies on a-b: the surface,
        // and so the enclosed volume 4^3, are unchanged.
        assert!((volume(&reduced.positions, &reduced.indices) - 64.0).abs() < 1e-9);
        let on_surface = |p: &[f64; 3]| p.iter().any(|&x| x == 0.0 || x == 4.0);
        assert!(reduced.positions.iter().all(on_surface));
    }

    #[test]
    fn a_repeated_cube_facet_is_removed_before_topology_and_crease_checks() {
        let positions = [
            [0., 0., 0.],
            [0., 50., 0.],
            [50., 50., 0.],
            [50., 0., 0.],
            [0., 0., 50.],
            [50., 0., 50.],
            [50., 50., 50.],
            [0., 50., 50.],
        ];
        // Six outward square faces, each triangulated once. All corners lie on a sharp crease.
        let unique = [
            0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 0, 3, 5, 0, 5, 4, 1, 7, 6, 1, 6, 2, 0, 4, 7, 0, 7,
            1, 3, 2, 6, 3, 6, 5,
        ];
        let mut duplicated = unique.to_vec();
        duplicated.extend([3, 6, 5]);
        let reduced = reduce_mesh(&positions, &duplicated, None, 6).unwrap();
        assert_eq!(reduced.original_triangles, 13);
        assert_eq!(reduced.reduced_triangles, 12);
        assert_eq!(reduced.positions, positions);
        assert_eq!(reduced.indices, unique);
        assert_eq!(reduced.corner_normals, None);
    }

    #[test]
    fn cyclic_duplicate_facets_keep_the_first_winding_and_vertex_associated_normals() {
        let positions = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.]];
        let indices = [2, 0, 1, 0, 1, 2, 1, 2, 0];
        let vertex_normals = [[0., 0., 1.], [1., 0., 1.], [0., 1., 1.]];
        let normals = indices.map(|vertex| vertex_normals[vertex as usize]);
        let reduced = reduce_mesh(&positions, &indices, Some(&normals), 3).unwrap();
        assert_eq!(reduced.original_triangles, 3);
        assert_eq!(reduced.reduced_triangles, 1);
        assert_eq!(reduced.positions, positions);
        assert_eq!(reduced.indices, [2, 0, 1]);
        assert_eq!(reduced.corner_normals, Some(normals[..3].to_vec()));
    }

    #[test]
    fn duplicate_normalization_feeds_the_same_reduction_as_the_unique_mesh() {
        let (positions, unique) = grid(2);
        let mut duplicated = unique.clone();
        duplicated.extend_from_slice(&unique[..3]);
        let expected = reduce_mesh(&positions, &unique, None, 4).unwrap();
        assert!(
            expected.reduced_triangles < expected.original_triangles,
            "the clean fixture must actually reduce"
        );
        let actual = reduce_mesh(&positions, &duplicated, None, 4).unwrap();
        assert_eq!(actual.original_triangles, 9);
        assert_eq!(expected.original_triangles, 8);
        assert_eq!(actual.reduced_triangles, expected.reduced_triangles);
        assert_eq!(actual.positions, expected.positions);
        assert_eq!(actual.indices, expected.indices);
        assert_eq!(actual.corner_normals, expected.corner_normals);
        assert_eq!(area(&actual.positions, &actual.indices), 4.);
    }

    /// One triangle given twice, the second copy with another normal at one corner. The two
    /// copies are one piece of surface, so the mesh is the first copy with its own normals,
    /// as it is where the copies agree
    /// (`cyclic_duplicate_facets_keep_the_first_winding_and_vertex_associated_normals`).
    #[test]
    fn a_duplicate_facet_with_other_corner_normals_is_dropped_and_the_first_keeps_its_own() {
        let positions = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.]];
        let indices = [0, 1, 2, 1, 2, 0];
        let mut normals = [[0., 0., 1.]; 6];
        normals[3] = [1., 0., 1.];
        let reduced = reduce_mesh(&positions, &indices, Some(&normals), 1).unwrap();
        assert_eq!(reduced.original_triangles, 2);
        assert_eq!(reduced.reduced_triangles, 1);
        assert_eq!(reduced.removed_duplicate_triangles, 1);
        assert_eq!(reduced.positions, positions);
        assert_eq!(reduced.indices, [0, 1, 2]);
        assert_eq!(reduced.corner_normals, Some(normals[..3].to_vec()));
    }

    /// A 2 x 2 grid of squares whose first triangle is given twice, the copy with other corner
    /// normals: it reduces to the triangles and normals the grid gives without the copy.
    #[test]
    fn a_duplicate_facet_with_other_corner_normals_reduces_as_the_mesh_without_it() {
        let (positions, unique) = grid(2);
        let normals = vec![[0., 0., 1.]; unique.len()];
        let mut duplicated = unique.clone();
        duplicated.extend_from_slice(&unique[..3]);
        let mut doubled_normals = normals.clone();
        doubled_normals.extend([[1., 0., 1.], [0., 1., 1.], [0., 0., 2.]]);
        let expected = reduce_mesh(&positions, &unique, Some(&normals), 4).unwrap();
        assert!(expected.reduced_triangles < expected.original_triangles);
        let actual = reduce_mesh(&positions, &duplicated, Some(&doubled_normals), 4).unwrap();
        assert_eq!(actual.original_triangles, 9);
        assert_eq!(actual.removed_duplicate_triangles, 1);
        assert_eq!(actual.reduced_triangles, expected.reduced_triangles);
        assert_eq!(actual.positions, expected.positions);
        assert_eq!(actual.indices, expected.indices);
        assert_eq!(actual.corner_normals, expected.corner_normals);
    }

    #[test]
    fn equal_positions_with_distinct_indices_are_not_welded_by_reduction() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
        ];
        let indices = [0, 1, 2, 3, 4, 5];
        let result = reduce_mesh(&positions, &indices, None, 1).unwrap();
        assert_eq!(result.positions, positions);
        assert_eq!(result.indices, indices);
        assert_eq!(result.reduced_triangles, 2);
        assert!(!result.closed);
    }

    #[test]
    fn normalized_closedness_does_not_reverse_the_retained_input_winding() {
        let positions = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]];
        // An inward tetrahedron: the slanted face is [1,3,2], not outward [1,2,3].
        let unique = [0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2];
        let mut indices = unique.to_vec();
        indices.extend([1, 3, 2]);
        let result = reduce_mesh(&positions, &indices, None, 1).unwrap();
        assert_eq!(result.original_triangles, 5);
        assert_eq!(result.reduced_triangles, 4);
        assert!(result.closed, "each tetrahedron edge has two opposite uses");
        assert_eq!(
            result.indices, unique,
            "closedness does not claim outward orientation"
        );
        assert_eq!(result.positions, positions);
    }

    #[test]
    fn interleaved_duplicate_facets_keep_later_unique_corner_normal_blocks() {
        let positions = [
            [0., 0., 0.],
            [2., 0., 0.],
            [0., 2., 0.],
            [5., 0., 0.],
            [7., 0., 0.],
            [5., 2., 0.],
        ];
        let indices = [0, 1, 2, 1, 2, 0, 3, 4, 5];
        let per_vertex = [
            [0., 0., 1.],
            [1., 0., 1.],
            [0., 1., 1.],
            [0., 0., 2.],
            [1., 0., 2.],
            [0., 1., 2.],
        ];
        let normals = indices.map(|i| per_vertex[i as usize]);
        let result = reduce_mesh(&positions, &indices, Some(&normals), 3).unwrap();
        assert_eq!(result.original_triangles, 3);
        assert_eq!(result.removed_duplicate_triangles, 1);
        assert_eq!(result.reduced_triangles, 2);
        assert_eq!(result.positions, positions);
        assert_eq!(result.indices, [0, 1, 2, 3, 4, 5]);
        assert_eq!(
            result.corner_normals,
            Some([&normals[..3], &normals[6..]].concat())
        );
        assert!(!result.closed);
    }

    #[test]
    fn mesh_body_workflow_restores_outward_duplicate_winding_and_corner_associations() {
        let positions = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]];
        let outward = [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3];
        let per_vertex = [[0., 0., 1.], [1., 0., 1.], [0., 1., 1.], [1., 1., 1.]];
        for reverse in [false, true] {
            let mut indices = outward.to_vec();
            if reverse {
                for triangle in indices.chunks_exact_mut(3) {
                    triangle.swap(1, 2);
                }
            }
            indices.extend_from_within(..3);
            let normals: Vec<_> = indices.iter().map(|&i| per_vertex[i as usize]).collect();
            let result = reduce_mesh_normalized_outward_with_cancel(
                &positions,
                &indices,
                Some(&normals),
                1,
                || false,
            )
            .unwrap();
            assert_eq!(result.indices, outward);
            assert_eq!(result.removed_duplicate_triangles, 1);
            assert_eq!(
                result.corner_normals,
                Some(outward.map(|i| per_vertex[i as usize]).to_vec())
            );
            assert!(result.closed);
        }
    }

    #[test]
    fn mesh_body_workflow_leaves_no_duplicate_inward_mesh_unchanged() {
        let positions = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]];
        let inward = [0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2];
        let expected = reduce_mesh(&positions, &inward, None, 1).unwrap();
        let actual =
            reduce_mesh_normalized_outward_with_cancel(&positions, &inward, None, 1, || false)
                .unwrap();
        assert_eq!(expected, actual);
        assert_eq!(actual.indices, inward);
        assert_eq!(actual.removed_duplicate_triangles, 0);
    }

    #[test]
    fn repaired_closed_orientation_checks_cancellation_during_volume_and_flip() {
        let positions = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]];
        let indices = [0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2, 0, 1, 2];
        let normals = [[0., 0., 1.]; 15];
        let prepared = reduce_mesh(&positions, &indices, Some(&normals), 1).unwrap();
        let mut calls = 0;
        finalize_repaired_closed_mesh(prepared.clone(), &mut || {
            calls += 1;
            false
        })
        .unwrap();
        assert!(
            calls >= 5,
            "entry, volume, indices, normals and exit are cancellable"
        );
        for stop in 1..=calls {
            let mut checks = 0;
            let error = finalize_repaired_closed_mesh(prepared.clone(), &mut || {
                checks += 1;
                checks == stop
            })
            .unwrap_err();
            assert!(error.is_cancelled());
            assert_eq!(checks, stop);
        }
    }

    #[test]
    fn repaired_closed_mesh_with_uncertified_zero_volume_has_a_typed_reason() {
        let positions = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0.5, 0.5, 0.]];
        let indices = [0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3, 0, 2, 1];
        let mesh = reduce_mesh(&positions, &indices, None, 4).unwrap();
        assert!(mesh.closed);
        let error = finalize_repaired_closed_mesh(mesh, &mut || false).unwrap_err();
        assert_eq!(
            error.mass_failure(),
            Some(&crate::error::mass::MassFailure::MeshVolumeSignUncertain)
        );
    }

    #[test]
    fn shared_volume_keeps_rounded_arithmetic_and_refuses_overflow_sign() {
        let a = crate::math::Vec3::new(0., 0., 0.);
        let b = crate::math::Vec3::new(2., 0., 0.);
        let c = crate::math::Vec3::new(0., 2., 0.);
        let d = crate::math::Vec3::new(0., 0., 2.);
        let mut volume = volume::Volume::new(a);
        volume.add([b, c, d]);
        assert_eq!(volume.value(), 4. / 3.);
        let mut overflow = volume::Volume::certified(a);
        let huge = f64::MAX;
        overflow.add([
            crate::math::Vec3::new(huge, 0., 0.),
            crate::math::Vec3::new(0., huge, 0.),
            crate::math::Vec3::new(0., 0., huge),
        ]);
        assert_eq!(overflow.sign(), None);
    }

    #[test]
    fn repaired_closed_orientation_cancels_inside_each_large_output_pass() {
        let unit = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]];
        let inward = [0, 1, 2, 0, 3, 1, 0, 2, 3, 1, 3, 2];
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        for copy in 0..1500_u32 {
            positions.extend(unit.map(|[x, y, z]| [x + 4. * f64::from(copy), y, z]));
            indices.extend(inward.map(|i| i + copy * 4));
        }
        let mesh = ReducedMesh {
            positions,
            corner_normals: Some(vec![[0., 0., 1.]; indices.len()]),
            indices,
            original_triangles: 6001,
            removed_duplicate_triangles: 1,
            removed_degenerate_triangles: 0,
            reduced_triangles: 6000,
            closed: true,
        };
        // Entry then the volume pass checks 0 and 4096, then each permutation pass.
        // These three stops are inside the long volume, index and corner-normal passes.
        for stop in [3, 5, 7] {
            let mut calls = 0;
            let error = finalize_repaired_closed_mesh(mesh.clone(), &mut || {
                calls += 1;
                calls == stop
            })
            .unwrap_err();
            assert!(error.is_cancelled());
            assert_eq!(calls, stop);
        }
    }

    #[test]
    fn shared_volume_is_translation_stable_and_certifies_each_winding() {
        use crate::math::Vec3;
        for shift in [0., det::powi(2_f64, 40)] {
            let origin = Vec3::new(shift, shift, shift);
            let points = [
                Vec3::new(shift + 2., shift, shift),
                Vec3::new(shift, shift + 2., shift),
                Vec3::new(shift, shift, shift + 2.),
            ];
            for reverse in [false, true] {
                let mut facet = points;
                if reverse {
                    facet.swap(1, 2);
                }
                let mut volume = volume::Volume::certified(origin);
                volume.add(facet);
                let expected: f64 = if reverse { -4. / 3. } else { 4. / 3. };
                assert_eq!(volume.value().to_bits(), expected.to_bits());
                assert_eq!(
                    volume.sign(),
                    Some(if reverse {
                        core::cmp::Ordering::Less
                    } else {
                        core::cmp::Ordering::Greater
                    })
                );
            }
        }
    }

    #[test]
    fn shared_volume_does_not_certify_a_nonzero_rounding_scale_cancellation() {
        use crate::math::Vec3;
        let a = Vec3::new(1.25, 0., 0.);
        let b = Vec3::new(0., 1.25, 0.);
        let c = Vec3::new(0., 0., 1.25);
        let larger_c = Vec3::new(0., 0., crate::geom::certified::next_up(1.25));
        let mut volume = volume::Volume::certified(Vec3::ZERO);
        volume.add([a, b, c]);
        volume.add([a, larger_c, b]);
        assert_ne!(
            volume.value(),
            0.,
            "the rounded sum alone has a nonzero sign"
        );
        assert_eq!(
            volume.sign(),
            None,
            "one-ULP imbalance is below this enclosure's proof"
        );
    }

    #[test]
    fn shared_volume_retains_legacy_bits_on_asymmetric_decimal_facets() {
        use crate::math::Vec3;
        let origin = Vec3::new(0.1, -0.7, 3.3);
        let facets = [
            [
                Vec3::new(1.1, 2.7, -3.2),
                Vec3::new(4.5, -0.2, 0.1),
                Vec3::new(-2.8, 1.3, 8.9),
            ],
            [
                Vec3::new(0.9, -7.1, 2.3),
                Vec3::new(-4.2, 3.5, 1.7),
                Vec3::new(2.1, 0.4, -0.8),
            ],
            [
                Vec3::new(11.7, 4.2, 0.9),
                Vec3::new(-0.3, 0.7, 1.9),
                Vec3::new(3.8, -2.1, 0.6),
            ],
        ];
        let mut old_six = 0.;
        let mut plain = volume::Volume::new(origin);
        let mut certified = volume::Volume::certified(origin);
        for [a, b, c] in facets {
            old_six += (a - origin).dot((b - origin).cross(c - origin));
            plain.add([a, b, c]);
            certified.add([a, b, c]);
        }
        let old_volume: f64 = old_six / 6.;
        assert_eq!(plain.value().to_bits(), old_volume.to_bits());
        assert_eq!(certified.value().to_bits(), old_volume.to_bits());
    }

    #[test]
    fn triangle_solid_angle_is_an_octant_from_the_corner_and_none_on_the_triangle() {
        use crate::math::Vec3;
        use volume::triangle_solid_angle as angle;
        let pi = std::f64::consts::PI;
        // The octant's face seen from the origin, behind its normal: an eighth of the sphere.
        let octant = [
            Vec3::new(1., 0., 0.),
            Vec3::new(0., 1., 0.),
            Vec3::new(0., 0., 1.),
        ];
        let behind = angle(octant, Vec3::new(0., 0., 0.)).unwrap_or(f64::NAN);
        assert!((behind - pi / 2.).abs() < 1e-12, "{behind}");
        let front = angle(octant, Vec3::new(1., 1., 1.)).unwrap_or(f64::NAN);
        assert!(front < 0. && front > -2. * pi, "{front}");
        // A triangle in z = 0: contact inside, on the rim and at a corner has no angle; a point
        // beside it in its plane sees it edge-on.
        let flat = [
            Vec3::new(0., 0., 0.),
            Vec3::new(2., 0., 0.),
            Vec3::new(0., 2., 0.),
        ];
        assert_eq!(angle(flat, Vec3::new(0.5, 0.5, 0.)), None);
        assert_eq!(angle(flat, Vec3::new(1., 0., 0.)), None);
        assert_eq!(angle(flat, Vec3::new(0., 0., 0.)), None);
        assert_eq!(angle(flat, Vec3::new(3., 3., 0.)), Some(0.));
        // A slanted triangle's edge midpoint is on it, though the rounded angle formula's
        // denominator comes out 1.1e-13 there, not 0 (#27143 review).
        let slanted = [
            Vec3::new(5., 7., -2.),
            Vec3::new(4., -8., 4.),
            Vec3::new(1., -6., 5.),
        ];
        assert_eq!(angle(slanted, Vec3::new(4.5, -0.5, 1.)), None);
        assert_eq!(angle(slanted, Vec3::new(6., 22., -8.)), Some(0.));
        // A triangle with no area is a segment: on it, beside it on its line, beside it in a plane.
        let needle = [
            Vec3::new(0., 0., 0.),
            Vec3::new(2., 2., 2.),
            Vec3::new(1., 1., 1.),
        ];
        assert_eq!(angle(needle, Vec3::new(0.5, 0.5, 0.5)), None);
        assert_eq!(angle(needle, Vec3::new(3., 3., 3.)), Some(0.));
        assert_eq!(angle(needle, Vec3::new(0., 1., 0.)), Some(0.));
        // Just off the triangle's middle, nearly a half sphere, by side.
        let above = angle(flat, Vec3::new(0.5, 0.5, 1e-9)).unwrap_or(f64::NAN);
        let below = angle(flat, Vec3::new(0.5, 0.5, -1e-9)).unwrap_or(f64::NAN);
        assert!(
            above < -2. * pi + 1e-6 && below > 2. * pi - 1e-6,
            "{above} {below}"
        );
        // Each face of a tetrahedron turned out sums to a full turn from a point inside it.
        let [o, x, y, z] = [Vec3::new(0., 0., 0.), octant[0], octant[1], octant[2]];
        let faces = [[o, y, x], [o, x, z], [o, z, y], [x, y, z]];
        let inside = Vec3::new(0.2, 0.2, 0.2);
        let turns = volume::winding_number(faces, inside);
        assert!((turns - 1.).abs() < 1e-12, "{turns}");
        assert!(volume::winding_number(faces, Vec3::new(2., 2., 2.)).abs() < 1e-12);
    }
}
