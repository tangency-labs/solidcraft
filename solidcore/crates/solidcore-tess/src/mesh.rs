//! The indexed triangle mesh a plan evaluates to. The type is the neutral display mesh
//! (`cad-mesh`, docs/design/kernel-layer.md §3), re-exported here so solidcore's paths keep
//! naming it; what turning it into another form needs of the kernel stays here.

pub use cad_mesh::{Mesh, MeshBufferLimits};

use solidcore_record::Vec3;
use std::collections::HashMap;

/// Conformingly subdivide coarse flat or straight-ruling triangles of `source` so planar faces
/// (whose display mesh only carries boundary corner vertices) gain interior sample points.
/// Original vertices `0..source.positions.len()` stay untouched at the front; edges, seams, and
/// face labels are preserved. Returns `None` when no edge exceeds `max_edge` or `source` already
/// reaches `max_verts`.
#[must_use]
pub fn subdivide_flat_edges(source: &Mesh, max_edge: f64, max_verts: usize) -> Option<Mesh> {
    if source.positions.len() >= max_verts || !(max_edge.is_finite() && max_edge > 0.0) {
        return None;
    }
    let max_edge_sq = max_edge * max_edge;
    let mut positions = source.positions.clone();
    let mut normals = source.normals.clone();
    let mut triangles = source.triangles.clone();
    let mut tri_face = source.tri_face.clone();
    let mut changed = false;

    for _pass in 0..5 {
        if positions.len() >= max_verts {
            break;
        }
        let mut midpoints: HashMap<(u32, u32, u32), u32> = HashMap::new();
        let edge_key = |a: u32, b: u32, f: u32| if a < b { (a, b, f) } else { (b, a, f) };
        let should_split = |a: u32, b: u32, pos: &[Vec3], norm: &[Vec3]| -> bool {
            let (Some(&pa), Some(&pb), Some(&na), Some(&nb)) = (
                pos.get(a as usize),
                pos.get(b as usize),
                norm.get(a as usize),
                norm.get(b as usize),
            ) else {
                return false;
            };
            let (dx, dy, dz) = (pa.x - pb.x, pa.y - pb.y, pa.z - pb.z);
            if dx * dx + dy * dy + dz * dz <= max_edge_sq {
                return false;
            }
            // Only split flat or straight-ruling edges whose endpoint normals agree within ~5°
            // so newly created midpoints lie on the exact B-rep surface with zero chord sag.
            na.x * nb.x + na.y * nb.y + na.z * nb.z > 0.996
        };
        let mut get_or_make =
            |a: u32, b: u32, f: u32, pos: &mut Vec<Vec3>, norm: &mut Vec<Vec3>| -> Option<u32> {
                let key = edge_key(a, b, f);
                if let Some(&m) = midpoints.get(&key) {
                    return Some(m);
                }
                if !should_split(a, b, pos, norm) || pos.len() >= max_verts {
                    return None;
                }
                let (Some(&pa), Some(&pb), Some(&na), Some(&nb)) = (
                    pos.get(a as usize),
                    pos.get(b as usize),
                    norm.get(a as usize),
                    norm.get(b as usize),
                ) else {
                    return None;
                };
                let mp = Vec3::new(
                    0.5 * (pa.x + pb.x),
                    0.5 * (pa.y + pb.y),
                    0.5 * (pa.z + pb.z),
                );
                let (nx, ny, nz) = (na.x + nb.x, na.y + nb.y, na.z + nb.z);
                let nlen = (nx * nx + ny * ny + nz * nz).sqrt();
                let mn = if nlen > 1e-12 {
                    Vec3::new(nx / nlen, ny / nlen, nz / nlen)
                } else {
                    na
                };
                let idx = u32::try_from(pos.len()).ok()?;
                pos.push(mp);
                norm.push(mn);
                midpoints.insert(key, idx);
                Some(idx)
            };

        let mut next_tris: Vec<[u32; 3]> = Vec::new();
        let mut next_face: Vec<u32> = Vec::new();
        let mut pass_split = false;
        for (&[a, b, c], &f) in triangles.iter().zip(&tri_face) {
            let mab = get_or_make(a, b, f, &mut positions, &mut normals);
            let mbc = get_or_make(b, c, f, &mut positions, &mut normals);
            let mca = get_or_make(c, a, f, &mut positions, &mut normals);
            match (mab, mbc, mca) {
                (Some(ab), Some(bc), Some(ca)) => {
                    pass_split = true;
                    next_tris.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
                    next_face.extend([f, f, f, f]);
                }
                (Some(ab), Some(bc), None) => {
                    pass_split = true;
                    next_tris.extend([[a, ab, c], [ab, b, bc], [ab, bc, c]]);
                    next_face.extend([f, f, f]);
                }
                (Some(ab), None, Some(ca)) => {
                    pass_split = true;
                    next_tris.extend([[a, ab, ca], [ab, b, c], [ab, c, ca]]);
                    next_face.extend([f, f, f]);
                }
                (None, Some(bc), Some(ca)) => {
                    pass_split = true;
                    next_tris.extend([[a, b, bc], [a, bc, ca], [ca, bc, c]]);
                    next_face.extend([f, f, f]);
                }
                (Some(ab), None, None) => {
                    pass_split = true;
                    next_tris.extend([[a, ab, c], [ab, b, c]]);
                    next_face.extend([f, f]);
                }
                (None, Some(bc), None) => {
                    pass_split = true;
                    next_tris.extend([[a, b, bc], [a, bc, c]]);
                    next_face.extend([f, f]);
                }
                (None, None, Some(ca)) => {
                    pass_split = true;
                    next_tris.extend([[a, b, ca], [ca, b, c]]);
                    next_face.extend([f, f]);
                }
                (None, None, None) => {
                    next_tris.push([a, b, c]);
                    next_face.push(f);
                }
            }
        }
        if !pass_split {
            break;
        }
        changed = true;
        triangles = next_tris;
        tri_face = next_face;
    }

    if !changed {
        return None;
    }
    let mut out = source.clone();
    out.positions = positions;
    out.normals = normals;
    out.triangles = triangles;
    out.tri_face = tri_face;
    Some(out)
}

/// The triangles of `mesh` as the indexed mesh exchange formats carry: positions and
/// triangles, no normals, edges or face ids.
#[must_use]
pub fn faceted(mesh: &Mesh) -> solidcore::faceted_exchange::mesh::Mesh {
    solidcore::faceted_exchange::mesh::Mesh::new(
        mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect(),
        mesh.triangles.clone(),
    )
}
