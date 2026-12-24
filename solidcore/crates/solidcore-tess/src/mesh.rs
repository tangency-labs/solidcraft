//! The indexed triangle mesh a plan evaluates to. The type is the neutral display mesh
//! (`cad-mesh`, docs/design/kernel-layer.md §3), re-exported here so solidcore's paths keep
//! naming it; what turning it into another form needs of the kernel stays here.

pub use cad_mesh::{Mesh, MeshBufferLimits};

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Surface};
use std::collections::{BTreeMap, BTreeSet, HashMap};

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

fn face_is_planar(face_idx: u32, record: &Brep) -> bool {
    record.faces.get(face_idx as usize).is_some_and(|f| {
        matches!(
            f.surface,
            Surface::Plane { .. } | Surface::PlaneThrough { .. }
        )
    })
}

fn vec_sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn vec_cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

fn vec_dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn vec_len(v: Vec3) -> f64 {
    vec_dot(v, v).sqrt()
}

fn normalize_or(v: Vec3, fallback: Vec3) -> Vec3 {
    let len = vec_len(v);
    if len.is_finite() && len > 1e-12 {
        Vec3::new(v.x / len, v.y / len, v.z / len)
    } else {
        fallback
    }
}

fn point_segment_dist(p: Vec3, a: Vec3, b: Vec3) -> f64 {
    let ab = vec_sub(b, a);
    let ab2 = vec_dot(ab, ab);
    if !(ab2.is_finite() && ab2 > 1e-24) {
        return vec_len(vec_sub(p, a));
    }
    let t = (vec_dot(vec_sub(p, a), ab) / ab2).clamp(0.0, 1.0);
    let proj = Vec3::new(a.x + t * ab.x, a.y + t * ab.y, a.z + t * ab.z);
    vec_len(vec_sub(p, proj))
}

#[derive(Clone, Copy)]
struct EdgeTris {
    count: u32,
    t0: usize,
    t1: Option<usize>,
}

enum TriSplit {
    Two([[u32; 3]; 2]),
    Three([[u32; 3]; 3]),
}

fn other_vertex([a, b, c]: [u32; 3], u: u32, v: u32) -> Option<u32> {
    if (a == u && b == v) || (a == v && b == u) {
        Some(c)
    } else if (b == u && c == v) || (b == v && c == u) {
        Some(a)
    } else if (c == u && a == v) || (c == v && a == u) {
        Some(b)
    } else {
        None
    }
}

fn split_triangle_edge([a, b, c]: [u32; 3], u: u32, v: u32, m: u32) -> Option<[[u32; 3]; 2]> {
    if (a == u && b == v) || (a == v && b == u) {
        Some([[a, m, c], [m, b, c]])
    } else if (b == u && c == v) || (b == v && c == u) {
        Some([[a, b, m], [a, m, c]])
    } else if (c == u && a == v) || (c == v && a == u) {
        Some([[a, b, m], [m, b, c]])
    } else {
        None
    }
}

type FaceEdgeMap = BTreeMap<(u32, u32, u32), EdgeTris>;

fn collect_uncovered_faces(
    triangles: &[[u32; 3]],
    tri_face: &[u32],
) -> (FaceEdgeMap, BTreeSet<u32>) {
    let mut edge_map: FaceEdgeMap = BTreeMap::new();
    let mut face_seen: BTreeSet<u32> = BTreeSet::new();
    for (ti, (&[a, b, c], &f)) in triangles.iter().zip(tri_face).enumerate() {
        face_seen.insert(f);
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let key = if u < v { (f, u, v) } else { (f, v, u) };
            edge_map
                .entry(key)
                .and_modify(|e| {
                    e.count = e.count.saturating_add(1);
                    if e.t1.is_none() {
                        e.t1 = Some(ti);
                    }
                })
                .or_insert(EdgeTris {
                    count: 1,
                    t0: ti,
                    t1: None,
                });
        }
    }
    let mut boundary_verts: BTreeSet<(u32, u32)> = BTreeSet::new();
    for (&(f, u, v), e) in &edge_map {
        if e.count == 1 {
            boundary_verts.insert((f, u));
            boundary_verts.insert((f, v));
        }
    }
    let mut has_interior: BTreeSet<u32> = BTreeSet::new();
    for (&[a, b, c], &f) in triangles.iter().zip(tri_face) {
        if !boundary_verts.contains(&(f, a))
            || !boundary_verts.contains(&(f, b))
            || !boundary_verts.contains(&(f, c))
        {
            has_interior.insert(f);
        }
    }
    let uncovered = face_seen.difference(&has_interior).copied().collect();
    (edge_map, uncovered)
}

fn face_can_add_interior(
    f: u32,
    edge_map: &FaceEdgeMap,
    positions: &[Vec3],
    record: &Brep,
) -> bool {
    if face_is_planar(f, record) {
        return true;
    }
    for (&(_, u, v), e) in edge_map.range((f, 0, 0)..=(f, u32::MAX, u32::MAX)) {
        if e.count == 2
            && let (Some(&pu), Some(&pv)) = (positions.get(u as usize), positions.get(v as usize))
            && chord_is_exact_on_face(f, pu, pv, record)
        {
            return true;
        }
    }
    false
}

/// Ensures every planar face (and ruled cylinder/cone face with an interior exact ruling) that
/// has no interior vertex gains one strictly interior sample point with zero chord sag and no
/// T-junctions, up to `max_verts`.
fn ensure_exact_face_interiors(
    positions: &mut Vec<Vec3>,
    normals: &mut Vec<Vec3>,
    triangles: &mut Vec<[u32; 3]>,
    tri_face: &mut Vec<u32>,
    record: &Brep,
    max_verts: usize,
) -> bool {
    if positions.len() >= max_verts {
        return false;
    }
    let (edge_map, uncovered) = collect_uncovered_faces(triangles, tri_face);
    if uncovered.is_empty() {
        return false;
    }
    let mut face_tris: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (ti, &f) in tri_face.iter().enumerate() {
        if uncovered.contains(&f) {
            face_tris.entry(f).or_default().push(ti);
        }
    }

    let mut splits: BTreeMap<usize, TriSplit> = BTreeMap::new();
    for f in uncovered {
        if positions.len() >= max_verts {
            break;
        }
        let planar = face_is_planar(f, record);
        // Candidate 1: midpoint of an interior exact edge shared by two triangles of face `f`.
        let mut best_edge: Option<(f64, u32, u32, usize, usize)> = None;
        for (&(_, u, v), e) in edge_map.range((f, 0, 0)..=(f, u32::MAX, u32::MAX)) {
            if e.count != 2 {
                continue;
            }
            let Some(t1) = e.t1 else {
                continue;
            };
            let (Some(&pu), Some(&pv), Some(&tri0), Some(&tri1)) = (
                positions.get(u as usize),
                positions.get(v as usize),
                triangles.get(e.t0),
                triangles.get(t1),
            ) else {
                continue;
            };
            if !chord_is_exact_on_face(f, pu, pv, record) {
                continue;
            }
            let len = vec_len(vec_sub(pv, pu));
            if !(len.is_finite() && len > 1e-12) {
                continue;
            }
            let score = if planar {
                let (Some(w0), Some(w1)) = (other_vertex(tri0, u, v), other_vertex(tri1, u, v))
                else {
                    continue;
                };
                let (Some(&pw0), Some(&pw1)) =
                    (positions.get(w0 as usize), positions.get(w1 as usize))
                else {
                    continue;
                };
                let mid = Vec3::new(
                    0.5 * (pu.x + pv.x),
                    0.5 * (pu.y + pv.y),
                    0.5 * (pu.z + pv.z),
                );
                let d0 = point_segment_dist(mid, pu, pw0);
                let d1 = point_segment_dist(mid, pw0, pv);
                let d2 = point_segment_dist(mid, pv, pw1);
                let d3 = point_segment_dist(mid, pw1, pu);
                d0.min(d1).min(d2).min(d3)
            } else {
                0.5 * len
            };
            if score.is_finite()
                && score > 1e-12
                && best_edge.is_none_or(|(best, _, _, _, _)| score > best)
            {
                best_edge = Some((score, u, v, e.t0, t1));
            }
        }

        // Candidate 2 (planar faces only): incenter of the largest-inradius triangle of face `f`.
        let mut best_tri: Option<(f64, usize, Vec3, Vec3)> = None;
        if planar && let Some(tis) = face_tris.get(&f) {
            for &ti in tis {
                let Some(&[a, b, c]) = triangles.get(ti) else {
                    continue;
                };
                let (Some(&pa), Some(&pb), Some(&pc), Some(&na), Some(&nb), Some(&nc)) = (
                    positions.get(a as usize),
                    positions.get(b as usize),
                    positions.get(c as usize),
                    normals.get(a as usize),
                    normals.get(b as usize),
                    normals.get(c as usize),
                ) else {
                    continue;
                };
                let lbc = vec_len(vec_sub(pc, pb));
                let lca = vec_len(vec_sub(pa, pc));
                let lab = vec_len(vec_sub(pb, pa));
                let perim = lab + lbc + lca;
                let twice_area = vec_len(vec_cross(vec_sub(pb, pa), vec_sub(pc, pa)));
                if !(perim.is_finite()
                    && twice_area.is_finite()
                    && perim > 1e-12
                    && twice_area > 1e-24)
                {
                    continue;
                }
                let inradius = twice_area / perim;
                if inradius.is_finite()
                    && inradius > 1e-12
                    && best_tri.is_none_or(|(best, _, _, _)| inradius > best)
                {
                    let mp = Vec3::new(
                        (lbc * pa.x + lca * pb.x + lab * pc.x) / perim,
                        (lbc * pa.y + lca * pb.y + lab * pc.y) / perim,
                        (lbc * pa.z + lca * pb.z + lab * pc.z) / perim,
                    );
                    let mn = normalize_or(
                        Vec3::new(
                            lbc * na.x + lca * nb.x + lab * nc.x,
                            lbc * na.y + lca * nb.y + lab * nc.y,
                            lbc * na.z + lca * nb.z + lab * nc.z,
                        ),
                        na,
                    );
                    best_tri = Some((inradius, ti, mp, mn));
                }
            }
        }

        let pick_edge = match (best_edge, best_tri) {
            (Some((es, _, _, _, _)), Some((ts, _, _, _))) => es >= ts,
            (Some(_), None) => true,
            (None, _) => false,
        };
        if pick_edge && let Some((_, u, v, t0, t1)) = best_edge {
            let (Some(&pu), Some(&pv), Some(&nu), Some(&nv), Some(&tri0), Some(&tri1)) = (
                positions.get(u as usize),
                positions.get(v as usize),
                normals.get(u as usize),
                normals.get(v as usize),
                triangles.get(t0),
                triangles.get(t1),
            ) else {
                continue;
            };
            let Ok(idx) = u32::try_from(positions.len()) else {
                break;
            };
            let (Some(s0), Some(s1)) = (
                split_triangle_edge(tri0, u, v, idx),
                split_triangle_edge(tri1, u, v, idx),
            ) else {
                continue;
            };
            let mp = Vec3::new(
                0.5 * (pu.x + pv.x),
                0.5 * (pu.y + pv.y),
                0.5 * (pu.z + pv.z),
            );
            let mn = normalize_or(Vec3::new(nu.x + nv.x, nu.y + nv.y, nu.z + nv.z), nu);
            positions.push(mp);
            normals.push(mn);
            splits.insert(t0, TriSplit::Two(s0));
            splits.insert(t1, TriSplit::Two(s1));
        } else if let Some((_, ti, mp, mn)) = best_tri {
            let Some(&[a, b, c]) = triangles.get(ti) else {
                continue;
            };
            let Ok(idx) = u32::try_from(positions.len()) else {
                break;
            };
            positions.push(mp);
            normals.push(mn);
            splits.insert(ti, TriSplit::Three([[a, b, idx], [b, c, idx], [c, a, idx]]));
        }
    }

    if splits.is_empty() {
        return false;
    }
    let mut next_tris: Vec<[u32; 3]> = Vec::new();
    let mut next_face: Vec<u32> = Vec::new();
    for (ti, (&tri, &f)) in triangles.iter().zip(tri_face.iter()).enumerate() {
        match splits.get(&ti) {
            Some(TriSplit::Two([t0, t1])) => {
                next_tris.extend([*t0, *t1]);
                next_face.extend([f, f]);
            }
            Some(TriSplit::Three([t0, t1, t2])) => {
                next_tris.extend([*t0, *t1, *t2]);
                next_face.extend([f, f, f]);
            }
            None => {
                next_tris.push(tri);
                next_face.push(f);
            }
        }
    }
    *triangles = next_tris;
    *tri_face = next_face;
    true
}

/// Conformingly subdivide coarse planar or straight-ruling triangles of `source` (decided from
/// `record`'s exact B-rep surfaces) so planar faces (whose display mesh only carries boundary
/// corner vertices) gain interior sample points with zero chord sag. Original vertices
/// `0..source.positions.len()` stay untouched at the front; edges, seams, and face labels are
/// preserved. Returns `None` when no exact flat/ruling face needs subdivision or `source`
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

    // Reserve one vertex slot per uncovered planar or ruled face so multi-pass refinement of
    // large faces cannot starve smaller faces of an interior sample.
    let (init_edges, init_uncovered) = collect_uncovered_faces(&triangles, &tri_face);
    let reserve = init_uncovered
        .into_iter()
        .filter(|&f| face_can_add_interior(f, &init_edges, &positions, record))
        .count();
    let refine_cap = max_verts.saturating_sub(reserve);

    for _pass in 0..5 {
        if positions.len() >= refine_cap {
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
                if !should_split(a, b, f, pos) || pos.len() >= refine_cap {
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
                let mn = normalize_or(Vec3::new(na.x + nb.x, na.y + nb.y, na.z + nb.z), na);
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

    if ensure_exact_face_interiors(
        &mut positions,
        &mut normals,
        &mut triangles,
        &mut tri_face,
        record,
        max_verts,
    ) {
        changed = true;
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

/// A point well inside facet `facet` of `mesh` (its `tri_face` id), off the facet's boundary: the
/// centroid of its largest triangle, so a pick there falls in the facet's own region (a profile
/// drawn from a mesh body's face). In `mesh`'s own frame. `None` for a facet with no triangle.
#[must_use]
pub fn facet_inside(mesh: &Mesh, facet: u32) -> Option<Vec3> {
    use cad_geom::prelude::*;
    mesh.triangles
        .iter()
        .zip(&mesh.tri_face)
        .filter(|(_, tf)| **tf == facet)
        .filter_map(|(t, _)| mesh.tri(t))
        .max_by(|[a, b, c], [x, y, z]| {
            ((*b - *a).cross(*c - *a).len()).total_cmp(&((*y - *x).cross(*z - *x).len()))
        })
        .map(|[a, b, c]| (a + b + c) / 3.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::brep::Face;

    fn planar_record(num_faces: usize) -> Brep {
        let face = Face {
            surface: Surface::Plane {
                origin: [0.0, 0.0, 0.0],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            },
            nurbs: None,
            domain: [[0.0, 1.0], [0.0, 1.0]],
            loops: Vec::new(),
        };
        Brep {
            version: 1,
            tolerance: 1e-5,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: vec![face; num_faces],
            edges: Vec::new(),
            vertices: Vec::new(),
        }
    }

    fn mesh_from(positions: Vec<Vec3>, triangles: Vec<[u32; 3]>, tri_face: Vec<u32>) -> Mesh {
        Mesh {
            normals: vec![Vec3::new(0.0, 0.0, 1.0); positions.len()],
            positions,
            triangles,
            tri_face,
            ..Default::default()
        }
    }

    #[test]
    fn small_planar_quad_gets_center_interior_vertex() {
        let record = planar_record(1);
        let source = mesh_from(
            vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(2.0, 2.0, 0.0),
                Vec3::new(0.0, 2.0, 0.0),
            ],
            vec![[0, 1, 2], [0, 2, 3]],
            vec![0, 0],
        );
        // Diagonal is 2*sqrt(2) ≈ 2.83 < max_edge = 3.0, yet the face must still get an interior vertex.
        let out = subdivide_flat_edges(&source, &record, 3.0, 100).expect("subdivided");
        assert_eq!(out.positions.len(), 5);
        assert_eq!(out.triangles.len(), 4);
        assert_eq!(out.tri_face, vec![0; 4]);
        let p = out.positions[4];
        assert!((p.x - 1.0).abs() < 1e-12 && (p.y - 1.0).abs() < 1e-12 && p.z.abs() < 1e-12);
        let (_, uncovered) = collect_uncovered_faces(&out.triangles, &out.tri_face);
        assert!(uncovered.is_empty(), "uncovered: {uncovered:?}");
        for &[a, b, c] in &out.triangles {
            let n = vec_cross(
                vec_sub(out.positions[b as usize], out.positions[a as usize]),
                vec_sub(out.positions[c as usize], out.positions[a as usize]),
            );
            assert!(n.z > 0.0, "winding flipped on {:?}: {n:?}", [a, b, c]);
        }
    }

    #[test]
    fn single_planar_triangle_gets_incenter_interior_vertex() {
        let record = planar_record(1);
        let source = mesh_from(
            vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 2.0, 0.0),
            ],
            vec![[0, 1, 2]],
            vec![0],
        );
        let out = subdivide_flat_edges(&source, &record, 3.0, 100).expect("subdivided");
        assert_eq!(out.positions.len(), 4);
        assert_eq!(out.triangles.len(), 3);
        let p = out.positions[3];
        let want = 2.0 / (2.0 + 2.0_f64.sqrt());
        assert!((p.x - want).abs() < 1e-12 && (p.y - want).abs() < 1e-12 && p.z.abs() < 1e-12);
        let (_, uncovered) = collect_uncovered_faces(&out.triangles, &out.tri_face);
        assert!(uncovered.is_empty(), "uncovered: {uncovered:?}");
        for &[a, b, c] in &out.triangles {
            let n = vec_cross(
                vec_sub(out.positions[b as usize], out.positions[a as usize]),
                vec_sub(out.positions[c as usize], out.positions[a as usize]),
            );
            assert!(n.z > 0.0, "winding flipped on {:?}: {n:?}", [a, b, c]);
        }
    }

    #[test]
    fn tight_vertex_cap_reserves_interior_vertex_for_small_face() {
        let record = planar_record(2);
        let source = mesh_from(
            vec![
                // Face 0: huge 100x100 square
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(100.0, 0.0, 0.0),
                Vec3::new(100.0, 100.0, 0.0),
                Vec3::new(0.0, 100.0, 0.0),
                // Face 1: small 2x2 square (< max_edge = 3.0)
                Vec3::new(200.0, 0.0, 0.0),
                Vec3::new(202.0, 0.0, 0.0),
                Vec3::new(202.0, 2.0, 0.0),
                Vec3::new(200.0, 2.0, 0.0),
            ],
            vec![[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]],
            vec![0, 0, 1, 1],
        );
        // Tight cap: only 4 added vertices total (max_verts = 12).
        let out = subdivide_flat_edges(&source, &record, 3.0, 12).expect("subdivided");
        assert!(out.positions.len() <= 12);
        let (_, uncovered) = collect_uncovered_faces(&out.triangles, &out.tri_face);
        assert!(
            uncovered.is_empty(),
            "both faces must get an interior vertex: {uncovered:?}"
        );
    }
}
