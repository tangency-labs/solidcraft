//! Planar face fills, edge directions and vertex normals for OSD export.
use solidcore_kernel::Vec3;
use solidcore_record::{
    Vec3 as Point,
    brep::{Brep, Curve, Loop, Shell, Surface},
};
use solidcore_tess::Mesh;

fn vector(p: Point) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn normalized(v: Vec3) -> Option<Vec3> {
    let length = v.length();
    (length > 1e-9 && length.is_finite()).then(|| v / length)
}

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

/// Whether the OSD stream can describe this edge with a line record.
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
    let vertex = |i: u32| rec.vertices.get(i as usize).map(|p| Point::from(p.point));
    for (id, face) in rec.faces.iter().enumerate() {
        let natural = normalized(plane_normal(&face.surface)?)?;
        let normal = if *forward.get(id)? { natural } else { -natural }.to_array();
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
        let (points, triangles) = crate::sheets::triangulate_trims(rings, normal)?;
        let base = u32::try_from(mesh.positions.len()).ok()?;
        mesh.normals
            .extend(std::iter::repeat_n(Point::from(normal), points.len()));
        mesh.positions.extend(points.into_iter().map(Point::from));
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
        let [a, b, c] = points.map(vector);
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

/// Corners and unit shading normals in stream order. Missing normals use the triangle plane.
/// An invalid index is reported at its triangle without allocating a second copy of the mesh.
pub fn fill_triangles(
    mesh: &Mesh,
) -> impl ExactSizeIterator<Item = Option<[(Point, [f32; 3]); 3]>> + '_ {
    mesh.triangles.iter().map(|tri| {
        let pts = mesh.tri(tri)?;
        let [a, b, c] = pts.map(vector);
        let flat = normalized((b - a).cross(c - a)).unwrap_or(Vec3::ZERO);
        Some(std::array::from_fn(|i| {
            let n = mesh
                .normals
                .get(tri[i] as usize)
                .and_then(|n| normalized(vector(*n)))
                .unwrap_or(flat);
            (pts[i], n.to_array().map(|x| x as f32))
        }))
    })
}

/// Oriented endpoints and inward direction of each boundary edge of a planar face.
pub fn plane_boundaries(
    rec: &Brep,
    face_id: usize,
    normal: Point,
) -> impl Iterator<Item = Result<[f64; 9], &'static str>> + '_ {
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
                .ok_or("Invalid OSD boundary edge")?;
            let [a, b] = edge.vertices;
            let (a, b) = if entry.forward { (a, b) } else { (b, a) };
            let vertex = |i: u32| {
                rec.vertices
                    .get(i as usize)
                    .map(|p| Vec3::from(p.point))
                    .ok_or("Invalid OSD boundary vertex")
            };
            let (a, b) = (vertex(a)?, vertex(b)?);
            let dir =
                normalized(vector(normal).cross(b - a)).ok_or("Collapsed OSD boundary edge")?;
            Ok([a.x, a.y, a.z, b.x, b.y, b.z, dir.x, dir.y, dir.z])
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
                *slot = normalized(normal.cross(if entry.forward { tangent } else { -tangent }))
                    .map(Vec3::to_array);
            }
        }
    }
    inward
}
