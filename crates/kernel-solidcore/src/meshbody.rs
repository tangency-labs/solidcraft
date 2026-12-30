//! Mesh bodies: triangles without a B-rep (imported 3MF/STL). They render, measure, move and
//! export; B-rep features refuse them.

use solidcraft_geom::prelude::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use solidcore_record::Vec3;
use solidcraft_geom::Mesh;

use crate::body::{Body, FaceInfo};
use crate::{KernelError, Result};

/// Most triangles in one mesh body: kernel-api's, so every build names it.
pub use solidcraft_kernel_api::op_values::MAX_TRIANGLES;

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
    let measures = cad_geom::mass::faceted_area_properties(points, triangles, crate::watch::stopped);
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

/// Create a reduced copy using SolidCore's checked connectivity, without import-time welding.
/// Exact duplicates and proven zero-area facets are removed before simplification.
/// Returns the mesh and its achieved triangle count.
pub fn reduce_mesh(body: &Body, target: usize) -> Result<(Body, usize)> {
    reduce_mesh_with_cleanup(body, target).map(|(mesh, achieved, _)| (mesh, achieved))
}

/// Like `reduce_mesh`, also returning how many exact zero-area facets were dropped.
pub fn reduce_mesh_with_cleanup(body: &Body, target: usize) -> Result<(Body, usize, usize)> {
    let (positions, triangles) = body.triangle_mesh().ok_or_else(|| KernelError::Invalid("select a mesh body".into()))?;
    let points: Vec<[f64; 3]> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let normals: Vec<[f64; 3]> = body.triangle_corner_normals().unwrap_or_default().iter().flatten().map(|n| [n.x, n.y, n.z]).collect();
    let run = || solidcore_ops::reduce_mesh(&points, triangles.as_flattened(), (!normals.is_empty()).then_some(normals.as_slice()), target);
    let reduction = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, run),
        None => run(),
    }
    .map_err(|e| match e {
        e @ (solidcore_ops::Error::Refused { .. }
        | solidcore_ops::Error::MeshReductionTriangleUncertain { .. }
        | solidcore_ops::Error::MeshReductionBoundarySeal { .. }) => KernelError::Invalid(format!("mesh reduction failed: {e}")),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("mesh reduction: {m}")),
        e => KernelError::Failed(format!("mesh reduction failed: {e}")),
    })?;
    let mesh = TriMesh {
        positions: reduction.positions.into_iter().map(Vec3::from).collect(),
        triangles: reduction.indices.as_chunks::<3>().0.to_vec(),
        corner_normals: reduction.corner_normals.as_deref().unwrap_or_default().as_chunks::<3>().0.iter().map(|n| n.map(Vec3::from)).collect(),
        // Reduction re-topologizes the mesh: a marked diagonal no longer names one of its sides.
        fan_diagonals: Vec::new(),
        // Facet cleanup can repair closure; Ops restores its winding.
        closed: if reduction.removed_duplicate_triangles > 0 || reduction.removed_degenerate_triangles > 0 {
            reduction.closed
        } else {
            body.is_closed_mesh()
        },
    };
    Ok((Body::of_mesh(mesh).with_color(body.color()), reduction.reduced_triangles, reduction.removed_degenerate_triangles))
}

/// Most bodies one mesh may be split into: beyond it the mesh is noise, not parts.
pub const MAX_MESH_PIECES: usize = 1000;

/// The separate pieces of a mesh body, each a mesh body of its own with the source's colour:
/// triangles that share an edge stay together, and a hollow's wall stays with the piece round it.
/// The pieces come in the order of their first triangle, with the source's vertices and shading
/// normals. A closed mesh body is wound outward, so a piece that was inside out by itself is
/// turned, as it is when it comes in alone. One body, as the source, when the mesh is one piece.
///
/// # Errors
/// When `body` is no mesh body or has more than [`MAX_MESH_PIECES`] pieces, and
/// [`KernelError::Stopped`] when the work is stopped before all bodies are made.
pub fn split_mesh(body: &Body) -> Result<Vec<Body>> {
    let (positions, triangles) = body.triangle_mesh().ok_or_else(|| KernelError::Invalid("select a mesh body".into()))?;
    let normals = body.triangle_corner_normals().unwrap_or_default();
    let points: Vec<[f64; 3]> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let run = || solidcore_ops::split_mesh(&points, triangles, body.fan_diagonals().unwrap_or_default());
    let pieces = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, run),
        None => run(),
    }
    .map_err(|e| match e {
        e @ solidcore_ops::Error::Refused { .. } => KernelError::Invalid(format!("the mesh can't be split: {e}")),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("mesh split: {m}")),
        solidcore_ops::Error::Cancelled => KernelError::Stopped("mesh split: cancelled".into()),
        e => KernelError::Failed(format!("the mesh can't be split: {e}")),
    })?;
    if pieces.len() < 2 {
        return Ok(vec![body.clone()]);
    }
    if pieces.len() > MAX_MESH_PIECES {
        return Err(KernelError::Invalid(format!("the mesh has {} separate pieces; at most {MAX_MESH_PIECES} can become bodies", pieces.len())));
    }
    let mut bodies = Vec::new();
    for solidcore_ops::MeshPiece { positions, triangles, source_triangles, marked } in pieces {
        let corner_normals = source_triangles.iter().filter_map(|index| normals.get(*index).copied()).collect();
        let positions = positions.iter().map(|p| Vec3::new(p.x, p.y, p.z)).collect();
        bodies.push(finish_mesh(TriMesh { positions, triangles, corner_normals, fan_diagonals: marked, closed: false })?.with_color(body.color()));
        if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) {
            return Err(KernelError::Stopped("mesh split: cancelled".into()));
        }
    }
    Ok(bodies)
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
    weld_mesh(positions, triangles, normals, fan_diagonals).and_then(finish_mesh)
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

fn finish_mesh(mut out: TriMesh) -> Result<Body> {
    out.closed = solidcore_ops::faceted_exchange::winding::orient_like_source(&mut out.triangles, |i| {
        if let Some(n) = out.corner_normals.get_mut(i) {
            n.swap(1, 2);
        }
    })
    .map_err(|e| KernelError::Invalid(e.to_string()))?;
    if out.closed && out.volume6() < 0.0 {
        for (i, t) in out.triangles.iter_mut().enumerate() {
            t.swap(1, 2);
            if let Some(n) = out.corner_normals.get_mut(i) {
                n.swap(1, 2);
            }
        }
    }
    Ok(Body::of_mesh(out))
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

    /// Make a flat imported body and the same source with shared vertex indices. The source
    /// retains its facet order and winding, so it can be rebuilt or shaded the usual way.
    pub fn from_packed_flat_mesh_indexed(positions: std::sync::Arc<[f64]>, triangles: std::sync::Arc<[u32]>) -> Result<(Self, Vec<f64>, Vec<u32>)> {
        let _span = solidcraft_profile::span("kernel", "mesh_body");
        let mesh = weld_mesh(positions.as_chunks::<3>().0.iter().copied().map(Vec3::from), triangles.as_chunks::<3>().0, std::iter::empty(), &[])?;
        drop(positions);
        drop(triangles);
        let points = mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect();
        let facets = mesh.triangles.iter().flatten().copied().collect();
        Ok((finish_mesh(mesh)?, points, facets))
    }

    /// Shared-vertex triangles of a mesh body.
    pub fn triangle_mesh(&self) -> Option<(&[Vec3], &[[u32; 3]])> {
        self.mesh.as_ref().map(|m| (m.positions.as_slice(), m.triangles.as_slice()))
    }
    /// Shading metadata independent of the mesh body's certified geometric triangles.
    pub fn triangle_corner_normals(&self) -> Option<&[[Vec3; 3]]> {
        self.mesh.as_ref().map(|m| m.corner_normals.as_slice())
    }
    /// The reader's fan diagonals (vertex index pairs) of a mesh body, empty when its source
    /// had no polygons whose fan split added sides inside a face.
    pub fn fan_diagonals(&self) -> Option<&[[u32; 2]]> {
        self.mesh.as_ref().map(|m| m.fan_diagonals.as_slice())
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
            // A move keeps vertex identity, so the diagonals still name their vertices.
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
        let typed = stop.within(|| {
            let token = solidcraft_smlib::stop::token().unwrap();
            solidcore_ops::cancel::within(&token, || {
                solidcore_ops::reduce_mesh(
                    &[[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0], [1.0, 1.0, 0.0]],
                    &[0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4],
                    None,
                    2,
                )
            })
        });
        assert!(matches!(typed, Err(solidcore_ops::Error::Cancelled)));
        let error = stop.within(|| reduce_mesh(&body, 2)).unwrap_err();
        assert!(matches!(&error, KernelError::Failed(_)) && error.to_string().to_lowercase().contains("cancel"));
        assert!(reduce_mesh(&body, 2).is_ok_and(|(reduced, count)| count < 4 && !reduced.is_closed_mesh()));
    }

    #[test]
    fn a_split_keeps_each_pieces_triangles_normals_and_diagonals() {
        // Two flat squares apart, each fanned over one marked diagonal, and shaded their own way.
        let square = |x: f64| [Vec3::new(x, 0., 0.), Vec3::new(x + 2., 0., 0.), Vec3::new(x + 2., 2., 0.), Vec3::new(x, 2., 0.)];
        let points: Vec<Vec3> = square(0.).into_iter().chain(square(5.)).collect();
        // The facets of the two take turns, so a piece's facets do not lie side by side.
        let facets = [[4, 5, 6], [0, 1, 2], [4, 6, 7], [0, 2, 3]];
        let (up, tilted) = (Vec3::Z, Vec3::new(0., 0.6, 0.8));
        let normals = [[tilted; 3], [up; 3], [tilted; 3], [up; 3]];
        let source =
            build_mesh(points.iter().copied(), &facets, normals.iter().copied(), &[[0, 2], [4, 6]]).unwrap().with_color(Some([0.2, 0.5, 0.8]));
        let pieces = split_mesh(&source).unwrap();
        assert_eq!(pieces.len(), 2);
        for (piece, (x, normal)) in pieces.iter().zip([(5., tilted), (0., up)]) {
            let (positions, triangles) = piece.triangle_mesh().unwrap();
            assert_eq!(triangles, [[0, 1, 2], [0, 2, 3]]);
            assert_eq!(positions, square(x));
            assert_eq!(piece.triangle_corner_normals().unwrap(), [[normal; 3]; 2]);
            assert_eq!(piece.fan_diagonals().unwrap(), [[0, 2]]);
            assert_eq!(piece.color(), source.color());
        }
        assert_eq!(split_mesh(pieces.first().unwrap()).unwrap().len(), 1, "one piece stays as it is");
    }

    #[test]
    fn a_split_stopped_at_any_check_gives_no_bodies() {
        let points: Vec<Vec3> = (0..4).flat_map(|k| [0., 1., 2.].map(|i| Vec3::new(3. * f64::from(k) + i, i * i, 0.))).collect();
        let source = mesh_body(&points, &[[0, 1, 2], [3, 4, 5], [6, 7, 8], [9, 10, 11]]).unwrap();
        let mut stopped = 0;
        for polls in 1..100 {
            let (made, spent) = solidcraft_smlib::stop::within_polls(polls, || split_mesh(&source));
            if !spent {
                assert_eq!(made.unwrap().len(), 4);
                break;
            }
            assert!(matches!(made, Err(KernelError::Stopped(_))), "stopped at check {polls}");
            stopped = polls;
        }
        assert!((4..99).contains(&stopped), "a check after each body: {stopped}");
    }

    #[test]
    fn a_piece_that_is_inside_out_by_itself_is_turned_outward() {
        // A tetrahedron, and a smaller one apart from it that looks inward: the whole counts as
        // wound outward, so the small one comes in as it is.
        let at = |x: f64, s: f64| [Vec3::new(x, 0., 0.), Vec3::new(x + s, 0., 0.), Vec3::new(x, s, 0.), Vec3::new(x, 0., s)];
        let points: Vec<Vec3> = at(0., 4.).into_iter().chain(at(9., 1.)).collect();
        let outward = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let facets: Vec<[u32; 3]> = outward.into_iter().chain(outward.map(|[a, b, c]| [a + 4, c + 4, b + 4])).collect();
        let source = mesh_body(&points, &facets).unwrap();
        assert_eq!(source.triangle_mesh().unwrap().1, facets);
        let pieces = split_mesh(&source).unwrap();
        assert_eq!(pieces.len(), 2);
        for (piece, corners) in pieces.iter().zip([at(0., 4.), at(9., 1.)]) {
            let alone = mesh_body(&corners, &outward).unwrap();
            assert!(piece.is_closed_mesh());
            assert_eq!(corners_of(piece), corners_of(&alone));
        }
    }

    /// Each triangle's corners, from its least one on, sorted.
    fn corners_of(body: &Body) -> Vec<[[u64; 3]; 3]> {
        let (positions, triangles) = body.triangle_mesh().unwrap();
        let mut all: Vec<_> = triangles
            .iter()
            .map(|t| {
                let mut corners = t.map(|i| {
                    let p = positions.get(i as usize).unwrap();
                    [p.x, p.y, p.z].map(f64::to_bits)
                });
                let least = (0..3).min_by_key(|i| corners.get(*i).copied()).unwrap();
                corners.rotate_left(least);
                corners
            })
            .collect();
        all.sort_unstable();
        all
    }

    #[test]
    fn a_split_into_too_many_pieces_is_refused_with_their_number() {
        let count = MAX_MESH_PIECES + 1;
        let points: Vec<Vec3> = (0..count).flat_map(|k| [0., 1., 2.].map(|i| Vec3::new(3. * k as f64 + i, i * i, 0.))).collect();
        let facets: Vec<[u32; 3]> = (0..count as u32).map(|k| [3 * k, 3 * k + 1, 3 * k + 2]).collect();
        let error = split_mesh(&mesh_body(&points, &facets).unwrap()).unwrap_err().to_string();
        assert!(error.contains("1001 separate pieces; at most 1000"), "{error}");
        assert_eq!(split_mesh(&mesh_body(&points, facets.get(1..).unwrap()).unwrap()).unwrap().len(), MAX_MESH_PIECES);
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
            assert_eq!(reduced.triangle_mesh().unwrap().0, points);
            assert_eq!(reduced.triangle_mesh().unwrap().1, outward);
            let expected_normals = outward.map(|facet| facet.map(|i| per_vertex[i as usize]));
            assert_eq!(reduced.triangle_corner_normals().unwrap(), expected_normals);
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

impl Body {
    /// An authored vertex on a mesh facet group, avoiding a rounded area centroid
    /// when choosing the group's attachment plane origin.
    pub fn mesh_facet_point(&self, face: usize, tol: f64) -> Result<Option<Vec3>> {
        if !self.is_mesh() {
            return Err(KernelError::Invalid("facet point requires a mesh body".into()));
        }
        let mesh = self.mesh(&crate::MeshTolerance::chord(tol))?;
        Ok(cad_geom::mesh_facet::point(&mesh, face))
    }

    /// Distance to a flat facet group of a mesh body, whose triangles are its model geometry.
    /// B-rep callers must use the exact face queries instead.
    pub fn mesh_facet_distance(&self, face: usize, at: Vec3, tol: f64) -> Result<f64> {
        if !self.is_mesh() {
            return Err(KernelError::Invalid("facet distance requires a mesh body".into()));
        }
        let mesh = self.mesh(&crate::MeshTolerance::chord(tol))?;
        Ok(cad_geom::mesh_facet::distance(&mesh, face, at))
    }
}
