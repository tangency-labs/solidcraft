//! The indexed triangle mesh a plan evaluates to. The type is the neutral display mesh
//! (`cad-mesh`, docs/design/kernel-layer.md §3), re-exported here so solidcore's paths keep
//! naming it; what turning it into another form needs of the kernel stays here.

pub use cad_mesh::{Mesh, MeshBufferLimits};

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Surface};
use std::collections::HashMap;

/// Total area, area centroid and common oriented normal for a mesh body treated as one face.
/// The normal is absent where its facets face in different directions or have no normal.
#[must_use]
pub fn faceted_face_properties(mesh: &Mesh) -> (f64, Vec3, Option<Vec3>) {
    use crate::vec::VecExt as _;

    let mut area = 0.0;
    let mut first_moment = Vec3::ZERO;
    let mut normal = Vec3::ZERO;
    let mut planar = true;
    for &triangle in &mesh.triangles {
        let [Some(a), Some(b), Some(c)] =
            triangle.map(|index| mesh.positions.get(index as usize).copied())
        else {
            continue;
        };
        let cross = (b - a).cross(c - a);
        let triangle_area = cross.len() * 0.5;
        area += triangle_area;
        first_moment += (a + b + c) * (triangle_area / 3.0);
        if let Some(n) = cross.normalized() {
            if normal == Vec3::ZERO {
                normal = n;
            } else if normal.dot(n) < 1.0 - 1e-6 {
                planar = false;
            }
        }
    }
    let centroid = if area > 0.0 {
        first_moment / area
    } else {
        Vec3::ZERO
    };
    (
        area,
        centroid,
        (planar && normal != Vec3::ZERO).then_some(normal),
    )
}

/// Whether the straight chord between `pa` and `pb` on `face_idx` lies on the exact B-rep surface
/// with zero chord sag: any chord on a plane, an axial ruling on a cylinder, or a generator
/// through the apex of a cone. Curved chords on cylinders, cones, spheres, tori, splines, or
/// blends return `false` so midpoints never drift off the exact surface.
fn chord_is_exact_on_face(face_idx: u32, pa: Vec3, pb: Vec3, record: &Brep) -> bool {
    let Some(face) = record.faces.get(face_idx as usize) else {
        return false;
    };
    match &face.surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => true,
        Surface::Cylinder { frame, .. } => {
            let x = frame.x_axis;
            let y = frame.y_axis;
            let zx = x[1] * y[2] - x[2] * y[1];
            let zy = x[2] * y[0] - x[0] * y[2];
            let zz = x[0] * y[1] - x[1] * y[0];
            let z2 = zx * zx + zy * zy + zz * zz;
            if !(z2 > 1e-24 && z2.is_finite()) {
                return false;
            }
            let (dx, dy, dz) = (pb.x - pa.x, pb.y - pa.y, pb.z - pa.z);
            let d2 = dx * dx + dy * dy + dz * dz;
            if !(d2 > 0.0 && d2.is_finite()) {
                return false;
            }
            let cx = dy * zz - dz * zy;
            let cy = dz * zx - dx * zz;
            let cz = dx * zy - dy * zx;
            let c2 = cx * cx + cy * cy + cz * cz;
            c2 <= 1e-12 * d2 * z2
        }
        Surface::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => {
            let tan_a = solidcore::math::det::tan(*half_angle);
            if !(tan_a.is_finite() && tan_a.abs() > 1e-12) {
                return false;
            }
            let x = frame.x_axis;
            let y = frame.y_axis;
            let zx = x[1] * y[2] - x[2] * y[1];
            let zy = x[2] * y[0] - x[0] * y[2];
            let zz = x[0] * y[1] - x[1] * y[0];
            let z_len = (zx * zx + zy * zy + zz * zz).sqrt();
            if !(z_len > 1e-12 && z_len.is_finite()) {
                return false;
            }
            let scale = *radius_at_origin / (tan_a * z_len);
            let ax = frame.origin[0] - zx * scale;
            let ay = frame.origin[1] - zy * scale;
            let az = frame.origin[2] - zz * scale;
            let (vax, vay, vaz) = (pa.x - ax, pa.y - ay, pa.z - az);
            let (vbx, vby, vbz) = (pb.x - ax, pb.y - ay, pb.z - az);
            let va2 = vax * vax + vay * vay + vaz * vaz;
            let vb2 = vbx * vbx + vby * vby + vbz * vbz;
            if !(va2 > 1e-24 && vb2 > 1e-24 && va2.is_finite() && vb2.is_finite()) {
                return false;
            }
            let cx = vay * vbz - vaz * vby;
            let cy = vaz * vbx - vax * vbz;
            let cz = vax * vby - vay * vbx;
            let c2 = cx * cx + cy * cy + cz * cz;
            c2 <= 1e-12 * va2 * vb2
        }
        _ => false,
    }
}

/// Conformingly subdivide coarse planar or straight-ruling triangles of `source` (decided from
/// `record`'s exact B-rep surfaces) so planar faces (whose display mesh only carries boundary
/// corner vertices) gain interior sample points with zero chord sag. Original vertices
/// `0..source.positions.len()` stay untouched at the front; edges, seams, and face labels are
/// preserved. Returns `None` when no exact flat/ruling edge exceeds `max_edge` or `source`
/// already reaches `max_verts`.
#[must_use]
pub fn subdivide_flat_edges(
    source: &Mesh,
    record: &Brep,
    max_edge: f64,
    max_verts: usize,
) -> Option<Mesh> {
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
        let should_split = |a: u32, b: u32, f: u32, pos: &[Vec3]| -> bool {
            let (Some(&pa), Some(&pb)) = (pos.get(a as usize), pos.get(b as usize)) else {
                return false;
            };
            let (dx, dy, dz) = (pa.x - pb.x, pa.y - pb.y, pa.z - pb.z);
            if dx * dx + dy * dy + dz * dz <= max_edge_sq {
                return false;
            }
            chord_is_exact_on_face(f, pa, pb, record)
        };
        let mut get_or_make =
            |a: u32, b: u32, f: u32, pos: &mut Vec<Vec3>, norm: &mut Vec<Vec3>| -> Option<u32> {
                let key = edge_key(a, b, f);
                if let Some(&m) = midpoints.get(&key) {
                    return Some(m);
                }
                if !should_split(a, b, f, pos) || pos.len() >= max_verts {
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
