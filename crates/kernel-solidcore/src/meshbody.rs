//! Mesh bodies: triangles without a B-rep (imported 3MF/STL). They render, measure, move and
//! export; B-rep features refuse them.

use solidcraft_geom::prelude::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use solidcore_record::Vec3;
use solidcraft_geom::Mesh;

use crate::body::{Body, FaceInfo};
use crate::{KernelError, Result};
use solidcraft_kernel_api::{MeshCut, MeshCutKeep, MeshCutOpen, MeshCutRim};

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

/// Cut a mesh body with the plane through `origin` across `normal`: its own triangles, in its own
/// coordinates. Triangles the plane does not cross stay as they are, colour and shading normals
/// are kept, and with `cap` the loops of the cut are filled, holes left open. A contour that can't
/// be filled stays open and says why; the mesh's old openings are never filled.
///
/// # Errors
/// The body is no mesh, the plane does not cut it, a triangle in the cut can't be cut cleanly, a
/// result would pass the triangle limit, no memory is left, or the work was stopped.
pub fn cut_mesh(body: &Body, origin: Vec3, normal: Vec3, keep: MeshCutKeep, cap: bool) -> Result<MeshCut<Body>> {
    use solidcore_ops::mesh_cut::{Keep, Piece, Source, cap::Uncapped};
    let (positions, triangles) = body.triangle_mesh().ok_or_else(|| KernelError::Invalid("select a mesh body".into()))?;
    let points: Vec<[f64; 3]> = positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let normals: Vec<[[f64; 3]; 3]> = body.triangle_corner_normals().unwrap_or_default().iter().map(|t| t.map(|n| [n.x, n.y, n.z])).collect();
    let source = Source { positions: &points, triangles, normals: &normals };
    let keep = match keep {
        MeshCutKeep::Positive => Keep::Positive,
        MeshCutKeep::Negative => Keep::Negative,
        MeshCutKeep::Both => Keep::Both,
    };
    let fill = |loops: &[Vec<[f64; 2]>]| solidcore_tess::triangulate_loops(loops).ok();
    let run = || solidcore_ops::cut_mesh(source, [origin, normal].map(|v| [v.x, v.y, v.z]), keep, MAX_TRIANGLES, cap.then_some(fill));
    let (cut, capped) = match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, run),
        None => run(),
    }
    .map_err(|e| match e {
        solidcore_ops::Error::Refused { reason, .. } => KernelError::Invalid(format!("the mesh was not cut: {reason}")),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("mesh cut: {m}")),
        e => KernelError::Failed(format!("the mesh was not cut: {e}")),
    })?;
    let mut rims: Vec<MeshCutRim> = cut
        .rims
        .into_iter()
        .map(|rim| MeshCutRim { points: rim.points.into_iter().map(Vec3::from).collect(), closed: rim.closed, open: None })
        .collect();
    for &(rim, why) in &capped.open {
        if let Some(rim) = rims.get_mut(rim) {
            rim.open = Some(match why {
                Uncapped::Open => MeshCutOpen::Chain,
                Uncapped::Branch => MeshCutOpen::Branch,
                Uncapped::Winding => MeshCutOpen::Winding,
                Uncapped::Unclear => MeshCutOpen::Unclear,
            });
        }
    }
    let made = |piece: Piece| -> Result<Body> {
        // The triangles keep the winding they have: only whether they close is read.
        let mut turned = false;
        let closed = solidcore_ops::faceted_exchange::winding::orient_like_source(&mut piece.triangles.clone(), |_| turned = true)
            .map_err(|e| KernelError::Invalid(e.to_string()))?;
        Ok(Body::of_mesh(TriMesh {
            positions: piece.positions.into_iter().map(Vec3::from).collect(),
            triangles: piece.triangles,
            corner_normals: piece.normals.into_iter().map(|t| t.map(Vec3::from)).collect(),
            // The cut numbers the vertices anew: a marked diagonal no longer names one of its sides.
            fan_diagonals: Vec::new(),
            closed: closed && !turned,
        })
        .with_color(body.color()))
    };
    Ok(MeshCut {
        positive: cut.positive.map(made).transpose()?,
        negative: cut.negative.map(made).transpose()?,
        rims,
        cap_triangles: capped.triangles,
    })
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

#[cfg(test)]
mod cut_tests {
    use super::*;

    /// A 40 x 24 x 10 plate with a square 6 x 6 hole through it, wound outward. Without `top` its
    /// upper face is missing, as on an open scan.
    fn plate(top: bool) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let ring = |a: f64, b: f64, c: f64, d: f64, z: f64| [[a, b], [c, b], [c, d], [a, d]].map(|[x, y]| Vec3::new(x, y, z));
        let points =
            [ring(0.0, 0.0, 40.0, 24.0, 0.0), ring(9.0, 9.0, 15.0, 15.0, 0.0), ring(0.0, 0.0, 40.0, 24.0, 10.0), ring(9.0, 9.0, 15.0, 15.0, 10.0)]
                .concat();
        let mut triangles = Vec::new();
        for i in 0..4_u32 {
            let j = (i + 1) % 4;
            let mut quad = |a, b, c, d| triangles.extend([[a, b, c], [a, c, d]]);
            // The outer side, the hole's side facing its axis, and the lower and upper faces.
            quad(i, j, 8 + j, 8 + i);
            quad(4 + j, 4 + i, 12 + i, 12 + j);
            quad(j, i, 4 + i, 4 + j);
            if top {
                quad(8 + i, 8 + j, 12 + j, 12 + i);
            }
        }
        (points, triangles)
    }

    /// The enclosed volume: the sum of the signed tetrahedra to the origin.
    fn volume(body: &Body) -> f64 {
        let (points, triangles) = body.triangle_mesh().unwrap();
        triangles.iter().map(|t| t.map(|i| points[i as usize])).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum()
    }

    #[test]
    fn a_cut_mesh_gives_two_closed_halves_and_leaves_the_source() {
        let (points, triangles) = plate(true);
        let source = mesh_body(&points, &triangles).unwrap().with_color(Some([0.25, 0.5, 0.75]));
        let cut = cut_mesh(&source, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 1.0), MeshCutKeep::Both, true).unwrap();
        // An outer loop and the hole's: eight corners and a corner on each of the eight side
        // diagonals. A face with one hole takes as many triangles as it has corners.
        assert_eq!(cut.rims.iter().map(|r| (r.points.len(), r.closed, r.open)).collect::<Vec<_>>(), [(8, true, None); 2]);
        assert_eq!(cut.cap_triangles, 16);
        for half in [cut.positive.unwrap(), cut.negative.unwrap()] {
            assert!(half.is_closed_mesh());
            assert_eq!(half.color(), Some([0.25, 0.5, 0.75]));
            // (40 x 24 - 6 x 6) x 5, by hand.
            assert!((volume(&half) - 4620.0).abs() < 1e-9, "{}", volume(&half));
        }
        assert_eq!(source.triangle_mesh().unwrap(), (points.as_slice(), triangles.as_slice()));

        let open = cut_mesh(&source, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 1.0), MeshCutKeep::Negative, false).unwrap();
        assert!(open.positive.is_none() && open.cap_triangles == 0);
        assert!(!open.negative.unwrap().is_closed_mesh());
    }

    #[test]
    fn a_cut_keeps_corner_normals_and_an_old_opening() {
        let (points, triangles) = plate(false);
        // Shading that is not the facets' own, so that made up normals would show.
        let shade = Vec3::new(0.6, 0.0, 0.8);
        let source = mesh_body_with_normals(&points, &triangles, &vec![[shade; 3]; triangles.len()]).unwrap();
        let cut = cut_mesh(&source, Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 1.0), MeshCutKeep::Both, true).unwrap();
        let (upper, lower) = (cut.positive.unwrap(), cut.negative.unwrap());
        assert!(!upper.is_closed_mesh(), "the plate's missing upper face is not filled");
        assert!(lower.is_closed_mesh());
        let normals = lower.triangle_corner_normals().unwrap();
        let (kept, cap) = normals.split_at(normals.len() - cut.cap_triangles);
        assert!(kept.iter().flatten().all(|n| n.dist(shade) < 1e-12));
        assert!(cap.iter().flatten().all(|n| n.dist(Vec3::new(0.0, 0.0, 1.0)) < 1e-12), "a cap is flat");
    }

    /// A ring of 2 x 12 x 12 facets with radii 40 and 15, cut on the slant: the cut has points in a
    /// row but for rounding, where a triangle of its fill is thinner than its own middle can say on
    /// which side of the loop it is.
    #[test]
    fn the_cut_of_a_round_mesh_is_filled_where_its_points_lie_in_a_row() {
        const N: u32 = 12;
        let angle = |i: u32, shift: f64| std::f64::consts::TAU * (f64::from(i) + shift) / f64::from(N);
        let (mut points, mut triangles) = (Vec::new(), Vec::new());
        for i in 0..N {
            for j in 0..N {
                let (a, b) = (angle(i, 0.0), angle(j, 0.37));
                let r = 40.0 + 15.0 * b.cos();
                points.push(Vec3::from([r * a.cos(), r * a.sin(), 15.0 * b.sin()].map(|x| f64::from(x as f32))));
                let at = |i: u32, j: u32| (i % N) * N + j % N;
                triangles.extend([[at(i, j), at(i + 1, j), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i, j + 1)]]);
            }
        }
        let source = mesh_body(&points, &triangles).unwrap();
        let cut = cut_mesh(&source, Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.3, 0.2, 1.0), MeshCutKeep::Both, true).unwrap();
        assert_eq!(cut.rims.iter().map(|r| (r.points.len(), r.closed, r.open)).collect::<Vec<_>>(), [(62, true, None)]);
        // One loop without a hole takes two triangles fewer than it has points.
        assert_eq!(cut.cap_triangles, 60);
        let halves = [cut.positive.unwrap(), cut.negative.unwrap()];
        assert!(halves.iter().all(Body::is_closed_mesh));
        let sum: f64 = halves.iter().map(volume).sum();
        assert!((sum - volume(&source)).abs() < 1e-6, "{sum}");
    }

    #[test]
    fn a_miss_and_a_stopped_cut_are_refused() {
        let (points, triangles) = plate(true);
        let source = mesh_body(&points, &triangles).unwrap();
        let at = |z: f64| cut_mesh(&source, Vec3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, 1.0), MeshCutKeep::Both, true);
        for z in [-1.0, 10.0, 11.0, f64::NAN] {
            assert!(matches!(at(z), Err(KernelError::Invalid(_))), "{z}");
        }
        let stop = crate::Stop::new();
        stop.stop();
        assert!(matches!(stop.within(|| at(5.0)), Err(KernelError::Failed(why)) if why.to_lowercase().contains("cancel")));
        assert!(at(5.0).is_ok());
    }
}
