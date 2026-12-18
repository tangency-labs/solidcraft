//! Planar face fills, edge directions and vertex normals for faceted export.
use cad_geom::vec_geom::Vec3Geom;
use cad_mesh::Mesh;
use solidcore_record::{
    Vec3,
    brep::{Brep, Curve, Loop, Shell, Surface},
};

fn plane_normal(surface: &Surface) -> Option<Vec3> {
    match *surface {
        Surface::Plane { u_axis, v_axis, .. } => Some(Vec3::from(u_axis).cross(Vec3::from(v_axis))),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let origin = Vec3::from(origin);
            Some((Vec3::from(u_point) - origin).cross(Vec3::from(v_point) - origin))
        }
        _ => None,
    }
}

/// Whether the edge has a linear representation.
pub fn is_line(curve: &Curve) -> bool {
    matches!(curve, Curve::Line { .. })
}

/// All faces are planes and all edges are line segments.
pub fn is_polygonal(rec: &Brep) -> bool {
    rec.faces.iter().all(|f| {
        matches!(
            f.surface,
            Surface::Plane { .. } | Surface::PlaneThrough { .. }
        )
    }) && rec.edges.iter().all(|e| is_line(&e.curve))
}

/// Polygonal CAD data already contains the complete trim of each planar face.
/// Triangulate these loops in their plane, reusing original 3D boundary points
/// on both sides of a shared edge. Chord refinement is only needed for curves.
pub fn polygon_mesh(rec: &Brep) -> Option<Mesh> {
    if !is_polygonal(rec) {
        return None;
    }
    let mut mesh = Mesh::default();
    let mut forward = vec![true; rec.faces.len()];
    for shell in &rec.shells {
        let Shell::Faces { faces, .. } = shell else {
            return None;
        };
        for use_ in faces {
            *forward.get_mut(use_.face as usize)? = use_.forward;
        }
    }
    let vertex = |i: u32| rec.vertices.get(i as usize).map(|p| Vec3::from(p.point));
    for (id, face) in rec.faces.iter().enumerate() {
        let natural = plane_normal(&face.surface)?.normalized()?;
        let normal = if *forward.get(id)? { natural } else { -natural };
        let mut rings = Vec::with_capacity(face.loops.len());
        for boundary in &face.loops {
            let Loop::Edges { edges } = boundary else {
                return None;
            };
            let mut ring = Vec::with_capacity(edges.len());
            for entry in edges {
                let edge = rec.edges.get(entry.edge as usize)?;
                ring.push(vertex(edge.vertices[usize::from(!entry.forward)])?.into());
            }
            rings.push(ring);
        }
        let (points, triangles) = crate::sheets::triangulate_trims(rings, normal.into())?;
        let base = u32::try_from(mesh.positions.len()).ok()?;
        mesh.normals
            .extend(std::iter::repeat_n(normal, points.len()));
        mesh.positions.extend(points.into_iter().map(Vec3::from));
        let face_id = u32::try_from(id).ok()?;
        for [a, b, c] in triangles {
            mesh.triangles.push([
                base.checked_add(a)?,
                base.checked_add(b)?,
                base.checked_add(c)?,
            ]);
            mesh.tri_face.push(face_id);
        }
    }
    for e in &rec.edges {
        mesh.edges
            .push(vec![vertex(e.vertices[0])?, vertex(e.vertices[1])?]);
        mesh.edge_faces
            .push(e.uses.iter().map(|u| u.face).collect());
    }
    Some(mesh)
}

/// Verify the tessellation covers every exact face area within export tolerance.
pub fn covers_planar_faces(
    mesh: &Mesh,
    face_count: usize,
    mut exact_area: impl FnMut(usize) -> Option<f64>,
) -> bool {
    if mesh.tri_face.len() != mesh.triangles.len() || face_count == 0 {
        return false;
    }
    let mut areas = vec![0.0; face_count];
    for (tri, &face) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let Some(points) = mesh.tri(tri) else {
            return false;
        };
        let [a, b, c] = points;
        let Some(area) = areas.get_mut(face as usize) else {
            return false;
        };
        *area += (b - a).cross(c - a).length() * 0.5;
    }
    areas.into_iter().enumerate().all(|(i, area)| {
        exact_area(i).is_some_and(|exact| {
            exact > 0. && area > 0. && (area - exact).abs() <= exact * 1e-6 + 1e-9
        })
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum TriangleError {
    InvalidIndex,
    Collapsed,
}

fn rounded(p: Vec3) -> Vec3 {
    Vec3::from(p.to_f32().map(f64::from))
}

// A non-degenerate fill triangle defines a plane. As soon as any other
// surviving corner is outside it the fill spans three dimensions. Ignore
// unused positions and triangles that the stream will omit.
fn spans_volume(mesh: &Mesh, encode: fn(Vec3) -> Vec3) -> bool {
    let mut plane = None;
    for tri in &mesh.triangles {
        let Some(points) = mesh.tri(tri) else {
            continue;
        };
        let [a, b, c] = points.map(encode);
        let (u, v) = (b - a, c - a);
        let normal = u.cross(v);
        if normal == Vec3::ZERO {
            continue;
        }
        let (origin, n, bounds): (Vec3, Vec3, Vec3) = *plane.get_or_insert_with(|| {
            // Bound the rounding error of the scalar triple product even
            // when the two terms of a cross product component nearly cancel.
            let bounds = Vec3::new(
                (u.y * v.z).abs() + (u.z * v.y).abs(),
                (u.z * v.x).abs() + (u.x * v.z).abs(),
                (u.x * v.y).abs() + (u.y * v.x).abs(),
            );
            (a, normal, bounds)
        });
        for p in [a, b, c] {
            let d = p - origin;
            let scale = d.x.abs() * bounds.x + d.y.abs() * bounds.y + d.z.abs() * bounds.z;
            if d.dot(n).abs() > 16. * f64::EPSILON * scale {
                return true;
            }
        }
    }
    false
}

/// A thin solid can round to coincident sheets in any orientation. A fill
/// that was already planar is still a valid surface.
pub fn loses_thickness(mesh: &Mesh) -> bool {
    !spans_volume(mesh, rounded) && spans_volume(mesh, std::convert::identity)
}

/// Corners and unit shading normals in stream order. Missing normals use the triangle plane.
/// Flag the zero-area triangles that the reader would discard at single precision.
pub fn fill_triangles(
    mesh: &Mesh,
) -> impl ExactSizeIterator<Item = Result<[(Vec3, [f32; 3]); 3], TriangleError>> + '_ {
    mesh.triangles.iter().map(|tri| {
        let pts = mesh.tri(tri).ok_or(TriangleError::InvalidIndex)?;
        let [a, b, c] = pts;
        let [x, y, z] = pts.map(rounded);
        if (y - x).cross(z - x) == Vec3::ZERO {
            return Err(TriangleError::Collapsed);
        }
        let flat = (b - a).cross(c - a).normalized().unwrap_or(Vec3::ZERO);
        Ok(std::array::from_fn(|i| {
            let n = mesh
                .normals
                .get(tri[i] as usize)
                .and_then(|n| n.normalized())
                .unwrap_or(flat);
            (pts[i], <[f64; 3]>::from(n).map(|x| x as f32))
        }))
    })
}

/// Oriented endpoints and inward direction of each boundary edge of a planar face.
pub struct PlaneBoundary {
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub inward: [f64; 3],
}
pub fn plane_boundaries(
    rec: &Brep,
    face_id: usize,
    normal: Vec3,
) -> impl Iterator<Item = Result<PlaneBoundary, &'static str>> + '_ {
    rec.faces
        .get(face_id)
        .into_iter()
        .flat_map(|f| &f.loops)
        .filter_map(|boundary| {
            if let Loop::Edges { edges } = boundary {
                Some(edges)
            } else {
                None
            }
        })
        .flatten()
        .map(move |entry| {
            let edge = rec
                .edges
                .get(entry.edge as usize)
                .ok_or("Invalid boundary edge")?;
            let [a, b] = edge.vertices;
            let (a, b) = if entry.forward { (a, b) } else { (b, a) };
            let vertex = |i: u32| {
                rec.vertices
                    .get(i as usize)
                    .map(|p| Vec3::from(p.point))
                    .ok_or("Invalid boundary vertex")
            };
            let (a, b) = (vertex(a)?, vertex(b)?);
            let dir = normal
                .cross(b - a)
                .normalized()
                .ok_or("Collapsed boundary edge")?;
            Ok(PlaneBoundary {
                start: a.into(),
                end: b.into(),
                inward: dir.into(),
            })
        })
}

/// On a plane the inward direction is to the left of the oriented loop, including
/// around holes. Read the loops once instead of opening a kernel query for each edge.
pub fn planar_inwards(record: &Brep) -> Vec<Option<[f64; 3]>> {
    let mut inward = vec![None; record.edges.len()];
    for face in &record.faces {
        let Some(normal) = plane_normal(&face.surface) else {
            continue;
        };
        for boundary in &face.loops {
            let Loop::Edges { edges } = boundary else {
                continue;
            };
            for entry in edges {
                let id = entry.edge as usize;
                let Some(slot @ None) = inward.get_mut(id) else {
                    continue;
                };
                let Some(Curve::Line { start, end }) = record.edges.get(id).map(|e| &e.curve)
                else {
                    continue;
                };
                let tangent = Vec3::from(*end) - Vec3::from(*start);
                *slot = normal
                    .cross(if entry.forward { tangent } else { -tangent })
                    .normalized()
                    .map(Into::into);
            }
        }
    }
    inward
}

#[cfg(test)]
mod tests {
    use crate::export;
    #[test]
    fn export_uses_vertex_normals_or_the_oriented_triangle_and_checks_face_coverage() {
        use solidcore_record::Vec3;
        let mut mesh = cad_mesh::Mesh {
            positions: vec![
                Vec3::new(0., 0., 0.),
                Vec3::new(2., 0., 0.),
                Vec3::new(0., 3., 0.),
            ],
            normals: vec![Vec3::new(0., 4., 0.)],
            triangles: vec![[0, 2, 1]],
            tri_face: vec![0],
            ..Default::default()
        };
        let corners = export::fill_triangles(&mesh).next().unwrap().unwrap();
        assert_eq!(
            corners.map(|(_, n)| n),
            [[0., 1., 0.], [0., 0., -1.], [0., 0., -1.]]
        );
        assert!(export::covers_planar_faces(&mesh, 1, |_| Some(3.)));
        assert!(!export::covers_planar_faces(&mesh, 1, |_| Some(4.)));
        assert!(!export::covers_planar_faces(&mesh, 2, |_| Some(3.)));
        mesh.triangles[0][1] = 3;
        assert_eq!(
            export::fill_triangles(&mesh).next().unwrap().unwrap_err(),
            export::TriangleError::InvalidIndex
        );
        assert!(!export::covers_planar_faces(&mesh, 1, |_| Some(3.)));
    }

    #[test]
    fn export_checks_thickness_normal_to_an_oblique_plane() {
        use solidcore_record::Vec3;
        let prism = |base: f64, offset: f64| {
            let cap = [
                Vec3::new(base, base, 0.),
                Vec3::new(base + 16., base + 16., 0.),
                Vec3::new(base + 16., base + 16., 16.),
                Vec3::new(base, base, 16.),
            ];
            let delta = Vec3::new(offset, -offset, 0.);
            let mut mesh = cad_mesh::Mesh {
                positions: cap.into_iter().chain(cap.map(|p| p + delta)).collect(),
                triangles: vec![[0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6]],
                ..Default::default()
            };
            for a in 0..4 {
                let b = (a + 1) % 4;
                mesh.triangles.extend([[a, a + 4, b], [b, a + 4, b + 4]]);
            }
            mesh
        };
        let mut mesh = prism(16_777_216., 0.25);
        mesh.positions.push(Vec3::new(1., 2., 3.)); // unused
        assert!(export::loses_thickness(&mesh));
        mesh.triangles.truncate(4); // both caps survive, no collapsed triangles
        assert!(export::loses_thickness(&mesh));
        mesh.triangles.truncate(2);
        assert!(!export::loses_thickness(&mesh));
        assert!(!export::loses_thickness(&prism(0., 0.25)));
        assert!(!export::loses_thickness(&prism(16_777_216., 4.)));
    }

    #[test]
    fn export_rejects_a_triangle_that_collapses_at_stream_precision() {
        use solidcore_record::Vec3;
        let mesh = cad_mesh::Mesh {
            positions: vec![
                Vec3::new(1e8, 0., 0.),
                Vec3::new(1e8 + 1., 0., 0.),
                Vec3::new(1e8, 1., 0.),
            ],
            triangles: vec![[0, 1, 2]],
            ..Default::default()
        };
        let error = export::fill_triangles(&mesh).next().unwrap().unwrap_err();
        assert_eq!(error, export::TriangleError::Collapsed);
    }
}
