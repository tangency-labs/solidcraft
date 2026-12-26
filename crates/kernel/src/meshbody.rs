//! Mesh bodies: triangles without a B-rep (imported 3MF/STL). They render, measure, move and
//! export; B-rep features refuse them.

use solidcraft_geom::prelude::*;
use std::collections::{HashMap, hash_map::Entry};
use std::hash::{Hash, Hasher};

use solidcraft_geom::Mesh;
use solidcraft_values::Vec3;

use crate::body::{Body, FaceInfo};
use crate::{KernelError, Result};

/// Most triangles in one mesh body.
pub const MAX_TRIANGLES: usize = 20_000_000;

/// Indexed triangles with shared vertices, wound counter-clockwise seen from outside.
#[derive(Clone, Debug, Default)]
pub struct TriMesh {
    pub positions: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    pub corner_normals: Vec<[Vec3; 3]>,
    /// Vertex index pairs into `positions` the reader marked as fan diagonals: sides its
    /// polygon fan split added inside a face, which no surface boundary runs along. Empty
    /// when the source had no polygons (every face a triangle, or a format without them).
    pub(crate) fan_diagonals: Vec<[u32; 2]>,
    /// Each side has exactly two incident triangles, running in opposite directions.
    pub(crate) closed: bool,
}

impl TriMesh {
    /// Display/measure mesh: corners split so authored seams stay independent.
    pub(crate) fn to_mesh(&self) -> Mesh {
        let mut out = Mesh::default();
        out.positions.reserve(self.triangles.len() * 3);
        for (index, t) in self.triangles.iter().enumerate() {
            let (Some(a), Some(b), Some(c)) =
                (self.positions.get(t[0] as usize), self.positions.get(t[1] as usize), self.positions.get(t[2] as usize))
            else {
                continue;
            };
            let n = (*b - *a).cross(*c - *a).normalized().unwrap_or(Vec3::Z);
            let base = u32::try_from(out.positions.len()).unwrap_or(u32::MAX);
            out.positions.extend([*a, *b, *c]);
            out.normals.extend(self.corner_normals.get(index).copied().unwrap_or([n; 3]).map(|v| {
                let v = v.normalized().unwrap_or(n);
                match v.dot(n).partial_cmp(&0.0) {
                    Some(std::cmp::Ordering::Greater) => v,
                    Some(std::cmp::Ordering::Less) => -v,
                    _ => n,
                }
            }));
            out.triangles.push([base, base.saturating_add(1), base.saturating_add(2)]);
            out.tri_face.push(0);
        }
        out
    }

    /// Measured properties of a mesh body.
    pub(crate) fn measure(&self) -> (solidcraft_geom::MeshMeasure, solidcraft_geom::Aabb3) {
        let m = self.to_mesh();
        (m.measure(), m.bounds())
    }

    /// Triangle count.
    pub(crate) fn face_count(&self) -> usize {
        self.triangles.len()
    }

    /// Vertex count.
    pub(crate) fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Distinct undirected triangle sides.
    pub(crate) fn edge_count(&self) -> usize {
        let mut set = std::collections::HashSet::new();
        for t in &self.triangles {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                set.insert(MeshEdge::new(a, b));
            }
        }
        set.len()
    }

    /// Signed volume ×6.
    fn volume6(&self) -> f64 {
        self.triangles
            .iter()
            .filter_map(|t| Some((self.positions.get(t[0] as usize)?, self.positions.get(t[1] as usize)?, self.positions.get(t[2] as usize)?)))
            .map(|(a, b, c)| a.dot(b.cross(*c)))
            .sum()
    }
}

/// The one face that a mesh body reports, measured on its oriented facets.
pub(crate) fn face_info(points: &[Vec3], triangles: &[[u32; 3]]) -> Result<FaceInfo> {
    let measures = solidcraft_math::mass::faceted_area_properties(points, triangles, crate::watch::stopped);
    let (area, centroid, plane_normal) = measures.ok_or_else(|| {
        if crate::watch::stopped() {
            KernelError::Stopped("mesh face measurement cancelled".into())
        } else {
            KernelError::Invalid("mesh face area or centroid unavailable".into())
        }
    })?;
    Ok(FaceInfo { index: 0, area, centroid, plane_normal })
}

#[derive(PartialEq, Eq)]
struct MeshEdge(u32, u32);

impl MeshEdge {
    fn new(a: u32, b: u32) -> Self {
        Self(a.min(b), a.max(b))
    }
}

impl Hash for MeshEdge {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // Hash both indices in one write while keeping the table entries aligned to u32.
        state.write_u64((u64::from(self.0) << 32) | u64::from(self.1));
    }
}

/// A mesh body from triangles (`positions` in mm). Coincident vertices are merged, degenerate
/// triangles dropped, and a closed mesh with inward winding is turned outward.
pub fn mesh_body(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<Body> {
    mesh_body_with_normals(positions, triangles, &[])
}

/// Work for one mesh reduction: a unit per vertex taken and per triangle pair tested.
const REDUCE_WORK: u64 = 1 << 36;

/// Create a reduced copy (`scx_mesh::reduce`), without import-time welding. Exact repeated
/// facets and proven zero-area facets are removed before simplification; closed results
/// repaired by that cleanup use the outward-winding convention. Returns the mesh and its
/// achieved triangle count; it may exceed the target.
pub fn reduce_mesh(body: &Body, target: usize) -> Result<(Body, usize)> {
    reduce_mesh_with_cleanup(body, target).map(|(mesh, achieved, _)| (mesh, achieved))
}

/// Whether the triangle `t` has exactly zero area: its three corners on one line (or two of them
/// the same point), decided exactly on each coordinate plane (`scx_num::predicates::orient2d`).
fn zero_area(t: &[scx_num::vector3d::Point3; 3]) -> bool {
    use scx_num::vector2d::Point2;
    let on = |pick: fn(&scx_num::vector3d::Point3) -> Point2| {
        scx_num::predicates::orient2d(pick(&t[0]), pick(&t[1]), pick(&t[2])) == std::cmp::Ordering::Equal
    };
    on(|p| Point2 { x: p.x, y: p.y }) && on(|p| Point2 { x: p.y, y: p.z }) && on(|p| Point2 { x: p.z, y: p.x })
}

/// Like [`reduce_mesh`], also returning how many exact zero-area facets were dropped.
pub fn reduce_mesh_with_cleanup(body: &Body, target: usize) -> Result<(Body, usize, usize)> {
    use scx_num::vector3d::{Point3, Vec3 as XVec3};
    let (positions, triangles) = body.triangle_mesh().ok_or_else(|| KernelError::Invalid("select a mesh body".into()))?;
    let point = |i: u32| positions.get(i as usize).map(|p| Point3::new(p.x, p.y, p.z));
    let soup = triangles
        .iter()
        .map(|t| Some([point(t[0])?, point(t[1])?, point(t[2])?]))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| KernelError::Invalid("mesh reduction failed: a triangle names no vertex".into()))?;
    let normals: Vec<[XVec3; 3]> = body.triangle_corner_normals().unwrap_or_default().iter().map(|c| c.map(|n| XVec3::new(n.x, n.y, n.z))).collect();
    // Proven zero-area facets go first (with their corner normals), as main's reduction drops them.
    let flat: Vec<bool> = soup.iter().map(zero_area).collect();
    let degenerate = flat.iter().filter(|f| **f).count();
    let soup: Vec<[Point3; 3]> = soup.into_iter().zip(&flat).filter(|(_, f)| !**f).map(|(t, _)| t).collect();
    let normals: Vec<[XVec3; 3]> =
        if normals.len() == flat.len() { normals.into_iter().zip(&flat).filter(|(_, f)| !**f).map(|(n, _)| n).collect() } else { normals };
    let normals = (!normals.is_empty()).then_some(normals.as_slice());
    let words = |e: scx_mesh::MeshError| match e {
        e @ scx_mesh::MeshError::Refused(_) => KernelError::Invalid(format!("mesh reduction failed: {e}")),
        e @ scx_mesh::MeshError::Defect(_) => KernelError::Internal(format!("mesh reduction: {e}")),
        scx_mesh::MeshError::Stopped => KernelError::Failed("mesh reduction failed: cancelled".into()),
        e => KernelError::Failed(format!("mesh reduction failed: {e}")),
    };
    let doc = scx_brep::Document::default();
    let unrepeated = scx_mesh::weld_without_repeats(&soup, normals, scx_mesh::Weld::Exact, &doc).map_err(words)?;
    let stop = crate::scx::call_stop();
    let mut budget = scx_num::budget::Budget::new(REDUCE_WORK);
    let reduced = unrepeated.reduce(scx_mesh::Target::Triangles(target), scx_mesh::Report::Nothing, &mut budget, &stop).map_err(words)?;
    let v3 = |p: &Point3| Vec3::new(p.x, p.y, p.z);
    let count = reduced.mesh.triangles().len();
    let mesh = TriMesh {
        positions: reduced.mesh.positions().iter().map(v3).collect(),
        triangles: reduced.mesh.triangles().iter().map(|t| t.map(|v| u32::try_from(v.index()).unwrap_or(u32::MAX))).collect(),
        corner_normals: reduced.normals.unwrap_or_default().iter().map(|c| c.map(|n| Vec3::new(n.x, n.y, n.z))).collect(),
        // Reduction re-topologizes the mesh: a marked diagonal no longer names one of its sides.
        fan_diagonals: Vec::new(),
        // Facet cleanup can repair closure; the reduction restores its winding.
        closed: if unrepeated.removed > 0 || degenerate > 0 { unrepeated.closed } else { body.is_closed_mesh() },
    };
    Ok((Body::of_mesh(mesh).with_color(body.color()), count, degenerate))
}

/// A mesh with optional independent, finite nonzero shading normals per triangle corner.
/// Welding and winding repair affect geometric indices; seams never affect connectivity.
pub fn mesh_body_with_normals(positions: &[Vec3], triangles: &[[u32; 3]], normals: &[[Vec3; 3]]) -> Result<Body> {
    build_mesh(positions.iter().copied(), triangles, normals.iter().copied(), &[])
}

/// A mesh whose reader marked fan diagonals: vertex index pairs of the sides a polygon fan
/// split added inside a face (an OBJ's `f` with more than three corners). The marks travel
/// with the vertices through welding, so the viewport can keep them out of the drawn edges.
pub fn mesh_body_with_fan_diagonals(positions: &[Vec3], triangles: &[[u32; 3]], normals: &[[Vec3; 3]], fan_diagonals: &[[u32; 2]]) -> Result<Body> {
    build_mesh(positions.iter().copied(), triangles, normals.iter().copied(), fan_diagonals)
}

fn build_mesh(
    positions: impl ExactSizeIterator<Item = Vec3> + Clone,
    triangles: &[[u32; 3]],
    normals: impl ExactSizeIterator<Item = [Vec3; 3]> + Clone,
    fan_diagonals: &[[u32; 2]],
) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "mesh_body");
    weld_mesh(positions, triangles, normals, fan_diagonals).map(finish_mesh)
}

fn weld_mesh(
    positions: impl ExactSizeIterator<Item = Vec3> + Clone,
    triangles: &[[u32; 3]],
    mut normals: impl ExactSizeIterator<Item = [Vec3; 3]> + Clone,
    fan_diagonals: &[[u32; 2]],
) -> Result<TriMesh> {
    if triangles.len() > MAX_TRIANGLES {
        return Err(KernelError::Invalid(format!("mesh with {} triangles (limit {MAX_TRIANGLES})", triangles.len())));
    }
    let normal_count = normals.len();
    if normal_count != 0 && (normal_count != triangles.len() || normals.clone().flatten().any(|n| !n.is_finite() || n.normalized().is_none())) {
        return Err(KernelError::Invalid("mesh shading normals must contain three finite nonzero vectors per triangle".into()));
    }
    if positions.clone().any(|p| !(p.is_finite() && p.x.abs() < 1e9 && p.y.abs() < 1e9 && p.z.abs() < 1e9)) {
        return Err(KernelError::Invalid("mesh with non-finite or huge coordinates".into()));
    }
    // Merge vertices that are exactly equal (bit pattern of the coordinates).
    let mut map: HashMap<[u64; 3], u32> = HashMap::new();
    let mut remap = Vec::new();
    remap.try_reserve_exact(positions.len()).map_err(|_| KernelError::Invalid("could not allocate mesh vertex remapping".into()))?;
    let mut out = TriMesh::default();
    for p in positions {
        let key = [(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits()];
        let next = u32::try_from(out.positions.len()).map_err(|_| KernelError::Invalid("too many vertices".into()))?;
        let i = *map.entry(key).or_insert_with(|| {
            out.positions.push(p);
            next
        });
        remap.push(i);
    }
    drop(map);
    for &[a, b, c] in triangles {
        let (Some(&a), Some(&b), Some(&c)) = (remap.get(a as usize), remap.get(b as usize), remap.get(c as usize)) else {
            return Err(KernelError::Invalid("mesh triangle refers to a missing vertex".into()));
        };
        let normal = normals.next();
        if a == b || b == c || c == a {
            continue;
        }
        out.triangles.push([a, b, c]);
        if let Some(n) = normal {
            out.corner_normals.push(n);
        }
    }
    // Fan diagonals name the vertices they join, so welding carries them onto the shared
    // vertices; a pair that welded onto one vertex marks no side and is left out. A fan split
    // adds fewer diagonals than triangles, so the triangle limit bounds their count too.
    if fan_diagonals.len() > MAX_TRIANGLES {
        return Err(KernelError::Invalid(format!("mesh with {} fan diagonals (limit {MAX_TRIANGLES})", fan_diagonals.len())));
    }
    for &[a, b] in fan_diagonals {
        let (Some(&a), Some(&b)) = (remap.get(a as usize), remap.get(b as usize)) else {
            return Err(KernelError::Invalid("mesh fan diagonal refers to a missing vertex".into()));
        };
        if a != b {
            out.fan_diagonals.push([a, b]);
        }
    }
    drop(remap);
    if out.triangles.is_empty() {
        return Err(KernelError::Invalid("mesh has no triangles".into()));
    }
    Ok(out)
}

fn finish_mesh(mut out: TriMesh) -> Body {
    out.closed = unify_winding(&mut out);
    if out.closed && out.volume6() < 0.0 {
        for (i, t) in out.triangles.iter_mut().enumerate() {
            t.swap(1, 2);
            if let Some(n) = out.corner_normals.get_mut(i) {
                n.swap(1, 2);
            }
        }
    }
    Body::of_mesh(out)
}

/// Wind every connected piece one way: a triangle that runs a side in the same direction as
/// its neighbour is turned over (files with stray inverted facets). Sides shared by more than
/// two triangles are left alone. Returns whether every side has two opposite runs after repair.
fn unify_winding(m: &mut TriMesh) -> bool {
    const UNPAIRED: u32 = u32::MAX;
    // A side fits in a u32 because construction caps the mesh at MAX_TRIANGLES.
    const _: () = assert!(MAX_TRIANGLES < (u32::MAX / 3) as usize);
    let mut links = vec![[UNPAIRED; 3]; m.triangles.len()];
    let side_links = links.as_flattened_mut();
    let mut first_sides = HashMap::new();
    for (triangle, &[a, b, c]) in (0u32..).zip(&m.triangles) {
        for (side, (a, b)) in (0u32..).zip([(a, b), (b, c), (c, a)]) {
            let current = triangle * 3 + side;
            let first = match first_sides.entry(MeshEdge::new(a, b)) {
                Entry::Vacant(entry) => {
                    entry.insert(current);
                    continue;
                }
                Entry::Occupied(entry) => entry.into_mut(),
            };
            if *first == UNPAIRED {
                continue;
            }
            let Some(previous) = side_links.get_mut(*first as usize) else { continue };
            if *previous == UNPAIRED {
                *previous = current;
                if let Some(link) = side_links.get_mut(current as usize) {
                    *link = *first;
                }
            } else {
                // The third use disconnects the first two; further uses stay disconnected.
                let second = std::mem::replace(previous, UNPAIRED);
                if let Some(link) = side_links.get_mut(second as usize) {
                    *link = UNPAIRED;
                }
                *first = UNPAIRED;
            }
        }
    }
    // The walk follows contiguous per-triangle links without visiting the edge table again.
    drop(first_sides);
    let runs = |&[u, v, w]: &[u32; 3], a, b| [(u, v), (v, w), (w, u)].contains(&(a, b));
    let mut done = vec![false; m.triangles.len()];
    let mut stack = Vec::new();
    let mut closed = true;
    for start in 0..m.triangles.len() {
        if done[start] {
            continue;
        }
        done[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let Some(&[a, b, c]) = m.triangles.get(i) else { continue };
            let Some(&sides) = links.get(i) else { continue };
            for ((a, b), side) in [(a, b), (b, c), (c, a)].into_iter().zip(sides) {
                if side == UNPAIRED {
                    closed = false;
                    continue;
                }
                let neighbor = (side / 3) as usize;
                let Some(visited) = done.get_mut(neighbor) else { continue };
                if *visited {
                    // A visited triangle has its final winding. Two equal runs here mean
                    // the component cannot be oriented consistently.
                    closed = closed && m.triangles.get(neighbor).is_some_and(|triangle| !runs(triangle, a, b));
                    continue;
                }
                *visited = true;
                if let Some(triangle) = m.triangles.get_mut(neighbor)
                    && runs(triangle, a, b)
                {
                    triangle.swap(1, 2);
                    if let Some(links) = links.get_mut(neighbor) {
                        // [a,b], [b,c], [c,a] become the reversed sides in reverse order.
                        links.swap(0, 2);
                    }
                    if let Some(normals) = m.corner_normals.get_mut(neighbor) {
                        normals.swap(1, 2);
                    }
                }
                stack.push(neighbor);
            }
        }
    }
    closed
}

/// Where the ray from `o` along unit `d` first meets mesh body `m` (its triangles are its exact
/// shape): the distance along the ray and the hit triangle's own unit normal. A closed mesh is
/// wound outward, so its normal is the outward one, also where a ray from inside leaves it; an
/// open mesh has no outside, so its normal is turned against the ray. `None` where it meets
/// nothing.
pub(crate) fn mesh_ray(m: &TriMesh, o: Vec3, d: Vec3) -> Option<(f64, Vec3)> {
    let mesh = m.to_mesh();
    let (t, ti) = mesh.raycast(o, d)?;
    let [a, b, c] = mesh.tri(mesh.triangles.get(ti)?)?;
    let n = (b - a).cross(c - a).normalized()?;
    Some((t, if !m.closed && n.dot(d) > 0.0 { n * -1.0 } else { n }))
}

impl Body {
    /// Build from the packed coordinates and corner normals stored in a design.
    pub fn from_packed_mesh(positions: &[[f64; 3]], triangles: &[[u32; 3]], normals: &[[f64; 9]]) -> Result<Self> {
        Self::from_packed_mesh_with_fan_diagonals(positions, triangles, normals, &[])
    }

    /// Build from the packed coordinates, corner normals and fan diagonals stored in a design:
    /// `fan_diagonals` are two vertex indices per diagonal, the sides a polygon fan split added
    /// inside a face (an OBJ's `f` with more than three corners). Empty when the source had none.
    pub fn from_packed_mesh_with_fan_diagonals(
        positions: &[[f64; 3]],
        triangles: &[[u32; 3]],
        normals: &[[f64; 9]],
        fan_diagonals: &[u32],
    ) -> Result<Self> {
        let positions = positions.iter().copied().map(Vec3::from);
        let normals = normals.iter().map(|&[ax, ay, az, bx, by, bz, cx, cy, cz]| [[ax, ay, az], [bx, by, bz], [cx, cy, cz]].map(Vec3::from));
        build_mesh(positions, triangles, normals, fan_diagonals.as_chunks::<2>().0)
    }

    /// The reader's fan diagonals (vertex index pairs) of a mesh body, empty when its source
    /// had no polygons whose fan split added sides inside a face.
    pub fn fan_diagonals(&self) -> Option<&[[u32; 2]]> {
        self.mesh.as_ref().map(|m| m.fan_diagonals.as_slice())
    }

    /// Make a flat imported body and the same source with shared vertex indices. The source
    /// retains its facet order and winding, so it can be rebuilt or shaded the usual way.
    pub fn from_packed_flat_mesh_indexed(positions: std::sync::Arc<[f64]>, triangles: std::sync::Arc<[u32]>) -> Result<(Self, Vec<f64>, Vec<u32>)> {
        let _span = solidcraft_profile::span("kernel", "mesh_body");
        let mesh = weld_mesh(positions.as_chunks::<3>().0.iter().copied().map(Vec3::from), triangles.as_chunks::<3>().0, std::iter::empty(), &[])?;
        drop(positions);
        drop(triangles);
        let points = mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect();
        let facets = mesh.triangles.iter().flatten().copied().collect();
        Ok((finish_mesh(mesh), points, facets))
    }

    /// Shared-vertex triangles of a mesh body.
    pub fn triangle_mesh(&self) -> Option<(&[Vec3], &[[u32; 3]])> {
        self.mesh.as_ref().map(|m| (m.positions.as_slice(), m.triangles.as_slice()))
    }
    /// Shading metadata independent of the mesh body's certified geometric triangles.
    pub fn triangle_corner_normals(&self) -> Option<&[[Vec3; 3]]> {
        self.mesh.as_ref().map(|m| m.corner_normals.as_slice())
    }
    /// Does a mesh body enclose a volume (every side shared by two triangles)?
    pub fn is_closed_mesh(&self) -> bool {
        self.mesh.as_ref().is_some_and(|m| m.closed)
    }

    /// A mesh body moved by a column-major affine matrix (reflections keep outward winding).
    pub(crate) fn mesh_transformed(&self, m: &[[f64; 4]; 4]) -> Option<Body> {
        let tm = self.mesh.as_ref()?;
        let f = |p: Vec3| {
            Vec3::new(
                m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
                m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
                m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
            )
        };
        let det = m[0][0] * (m[1][1] * m[2][2] - m[2][1] * m[1][2]) - m[1][0] * (m[0][1] * m[2][2] - m[2][1] * m[0][2])
            + m[2][0] * (m[0][1] * m[1][2] - m[1][1] * m[0][2]);
        // Cofactors have the inverse-transpose direction after the determinant's
        // sign is removed. Avoid division by a tiny/zero determinant; display
        // conversion normalizes and falls back to geometry for a collapsed vector.
        let a = Vec3::new(m[0][0], m[0][1], m[0][2]);
        let b = Vec3::new(m[1][0], m[1][1], m[1][2]);
        let c = Vec3::new(m[2][0], m[2][1], m[2][2]);
        let normal = |n: Vec3| {
            let n = (b.cross(c) * n.x + c.cross(a) * n.y + a.cross(b) * n.z) * if det < 0.0 { -1.0 } else { 1.0 };
            let scale = n.x.abs().max(n.y.abs()).max(n.z.abs());
            // Normal directions are independent of the scale's magnitude. Rescale
            // before normalization so a small valid mesh keeps its authored normals.
            if scale > 0.0 && scale.is_finite() { (n / scale).normalized().unwrap_or(n) } else { n }
        };
        let mut out = TriMesh {
            positions: tm.positions.iter().map(|p| f(*p)).collect(),
            triangles: tm.triangles.clone(),
            corner_normals: tm.corner_normals.iter().map(|n| n.map(normal)).collect(),
            fan_diagonals: tm.fan_diagonals.clone(),
            closed: tm.closed,
        };
        if det < 0.0 {
            for (i, t) in out.triangles.iter_mut().enumerate() {
                t.swap(1, 2);
                if let Some(n) = out.corner_normals.get_mut(i) {
                    n.swap(1, 2);
                }
            }
        }
        let mut placed = Body::of_mesh(out);
        placed.color = self.color;
        placed.paint = self.paint.clone();
        placed.splits = self.splits.clone();
        placed.regularization_protected = self.regularization_protected;
        Some(placed)
    }
}

impl Body {
    /// An authored vertex on a mesh facet group, avoiding a rounded area centroid
    /// when choosing the group's attachment plane origin.
    pub fn mesh_facet_point(&self, face: usize, tol: f64) -> Result<Option<Vec3>> {
        if !self.is_mesh() {
            return Err(KernelError::Invalid("facet point requires a mesh body".into()));
        }
        let mesh = self.mesh(&crate::MeshTolerance::chord(tol))?;
        Ok(facet_triangles(&mesh, face).map(|[a, _, _]| a).next())
    }

    /// Distance to a flat facet group of a mesh body, whose triangles are its model geometry.
    /// B-rep callers must use the exact face queries instead.
    pub fn mesh_facet_distance(&self, face: usize, at: Vec3, tol: f64) -> Result<f64> {
        if !self.is_mesh() {
            return Err(KernelError::Invalid("facet distance requires a mesh body".into()));
        }
        let mesh = self.mesh(&crate::MeshTolerance::chord(tol))?;
        Ok(facet_triangles(&mesh, face)
            .map(|[a, b, c]| crate::mesh_distance::closest_on_triangle(at, a, b, c).dist(at))
            .fold(f64::INFINITY, f64::min))
    }
}

/// The triangles of facet group `face` of `mesh`, malformed ones skipped.
fn facet_triangles(mesh: &Mesh, face: usize) -> impl Iterator<Item = [Vec3; 3]> + '_ {
    mesh.triangles.iter().zip(&mesh.tri_face).filter(move |(_, group)| **group as usize == face).filter_map(|(triangle, _)| mesh.tri(triangle))
}

#[cfg(test)]
mod reduction_tests {
    use super::*;

    #[test]
    fn stopped_reduction_is_refused_and_scope_is_restored() {
        let points =
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 0.0), Vec3::new(0.0, 2.0, 0.0), Vec3::new(1.0, 1.0, 0.0)];
        let body = mesh_body(&points, &[[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]]).unwrap();
        let stop = crate::Stop::new();
        stop.stop();
        let error = stop.within(|| reduce_mesh(&body, 2)).unwrap_err();
        assert!(matches!(&error, KernelError::Failed(_)) && error.to_string().to_lowercase().contains("cancel"));
        assert!(reduce_mesh(&body, 2).is_ok_and(|(reduced, count)| count < 4 && !reduced.is_closed_mesh()));
    }

    #[test]
    fn duplicate_cleanup_repairs_mesh_closure_and_keeps_source_and_corner_attributes() {
        let points = [Vec3::new(0., 0., 0.), Vec3::new(2., 0., 0.), Vec3::new(0., 2., 0.), Vec3::new(0., 0., 2.)];
        let outward = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let per_vertex = [Vec3::new(0., 0., 1.), Vec3::new(1., 0., 1.), Vec3::new(0., 1., 1.), Vec3::new(1., 1., 1.)];
        for reverse in [false, true] {
            let mut facets = outward.to_vec();
            if reverse {
                for facet in &mut facets {
                    facet.swap(1, 2);
                }
            }
            facets.push(facets[0]);
            let normals: Vec<_> = facets.iter().map(|facet| facet.map(|i| per_vertex[i as usize])).collect();
            let source = mesh_body_with_normals(&points, &facets, &normals).unwrap();
            assert!(!source.is_closed_mesh(), "the repeated facet has three uses at its edges");
            let original_positions = source.triangle_mesh().unwrap().0.to_vec();
            let original_facets = source.triangle_mesh().unwrap().1.to_vec();
            let original_normals = source.triangle_corner_normals().unwrap().to_vec();
            let (reduced, count) = reduce_mesh(&source, 1).unwrap();
            assert_eq!(count, 4);
            assert!(reduced.is_closed_mesh());
            // scx welds the soup with vertices numbered by first use: compare the triangles by
            // their corners (point and normal), each turned to start at its least point.
            let corners = |positions: &[Vec3], facets: &[[u32; 3]], normals: &[[Vec3; 3]]| {
                let key = |v: Vec3| [v.x, v.y, v.z].map(f64::to_bits);
                let mut all: Vec<Vec<([u64; 3], [u64; 3])>> = facets
                    .iter()
                    .zip(normals)
                    .map(|(f, n)| {
                        let mut c: Vec<_> = (0..3).map(|k| (key(positions[f[k] as usize]), key(n[k]))).collect();
                        let least = (0..3).min_by_key(|&k| c[k].0).unwrap();
                        c.rotate_left(least);
                        c
                    })
                    .collect();
                all.sort();
                all
            };
            let (positions, facets) = reduced.triangle_mesh().unwrap();
            let mut sorted_positions = positions.to_vec();
            sorted_positions.sort_by(|a, b| [a.x, a.y, a.z].partial_cmp(&[b.x, b.y, b.z]).unwrap());
            let mut sorted_points = points.to_vec();
            sorted_points.sort_by(|a, b| [a.x, a.y, a.z].partial_cmp(&[b.x, b.y, b.z]).unwrap());
            assert_eq!(sorted_positions, sorted_points);
            let expected_normals = outward.map(|facet| facet.map(|i| per_vertex[i as usize]));
            assert_eq!(
                corners(positions, facets, reduced.triangle_corner_normals().unwrap()),
                corners(&points, &outward, &expected_normals),
                "reversed: {reverse}"
            );
            assert_eq!(source.triangle_mesh().unwrap().0, original_positions);
            assert_eq!(source.triangle_mesh().unwrap().1, original_facets);
            assert_eq!(source.triangle_corner_normals().unwrap(), original_normals);
            assert!(!source.is_closed_mesh());
        }
    }
}

#[cfg(test)]
mod point_inside_tests {
    use super::*;

    /// A mesh body's face is a facet of its display mesh: the point inside it is the centroid of
    /// its largest triangle, in the body's own frame, so a placed (moved) copy answers placed.
    #[test]
    fn a_mesh_facets_inside_point_is_its_largest_triangles_centroid_where_the_body_is_placed() {
        // One flat square facet fanned from (1, 2): the triangle (4,0) (4,4) (1,2) is the largest.
        let points =
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(4.0, 0.0, 0.0), Vec3::new(4.0, 4.0, 0.0), Vec3::new(0.0, 4.0, 0.0), Vec3::new(1.0, 2.0, 0.0)];
        let body = mesh_body(&points, &[[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]]).unwrap();
        let near = |p: Vec3, q: Vec3| (p - q).len() < 1e-12;
        let inside = body.point_inside_face(0).unwrap();
        assert!(near(inside, Vec3::new(3.0, 2.0, 0.0)), "{inside:?}");
        let shift = Vec3::new(10.0, 0.0, 5.0);
        let placed = crate::ops::transform(&body, shift, Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let moved = placed.point_inside_face(0).unwrap();
        assert!(near(moved, Vec3::new(13.0, 2.0, 5.0)), "the placed copy's point is placed: {moved:?}");
        assert!(body.point_inside_face(7).is_err(), "a facet with no triangle has no inside point");
    }
}

#[cfg(test)]
mod facet_tests {
    use super::*;

    /// Main's `mesh_facet_queries_use_only_the_requested_group` (cad-geom).
    #[test]
    fn mesh_facet_queries_use_only_the_requested_group() {
        let mesh = Mesh {
            positions: vec![Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0), Vec3::new(0.0, 0.0, 3.0)],
            triangles: vec![[99, 1, 2], [0, 1, 2], [3, 1, 2]],
            tri_face: vec![7, 7, 8],
            ..Default::default()
        };
        assert_eq!(facet_triangles(&mesh, 7).collect::<Vec<_>>(), [[Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0), Vec3::new(0.0, 4.0, 0.0)]]);
        assert_eq!(facet_triangles(&mesh, 8).count(), 1);
        assert_eq!(facet_triangles(&mesh, 9).count(), 0);
    }
}
