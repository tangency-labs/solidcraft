//! SprutCAM OpenGL stream 2.00. Vertices are written in design coordinates (mm),
//! with identity placement. Source-file transforms must not be applied a second time.
use super::{IoError, Mesh, Result, Vec3};
use solidcraft_doc::ModelBody;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Body, FaceSurface};
use solidcraft_kernel_api::record::brep::{Curve, Loop, Shell, Surface};

/// Polygonal CAD data already contains the complete trim of each planar face.
/// Triangulate these loops in their plane, reusing original 3D boundary points
/// on both sides of a shared edge. Chord refinement is only needed for curves.
pub(super) fn polygon_mesh(body: &Body) -> Option<Mesh> {
    if body.is_mesh() {
        return None;
    }
    let rec = body.record();
    if rec.edges.iter().any(|e| !matches!(e.curve, Curve::Line { .. })) {
        return None;
    }
    let mut mesh = Mesh::default();
    let mut forward = vec![true; rec.faces.len()];
    for shell in &rec.shells {
        let Shell::Faces { faces, .. } = shell else { return None };
        for use_ in faces {
            *forward.get_mut(use_.face as usize)? = use_.forward;
        }
    }
    let vertex = |i: u32| rec.vertices.get(i as usize).map(|p| Vec3::from(p.point));
    for (id, face) in rec.faces.iter().enumerate() {
        let natural = match face.surface {
            Surface::Plane { u_axis, v_axis, .. } => Vec3::from(u_axis).cross(Vec3::from(v_axis)),
            Surface::PlaneThrough { origin, u_point, v_point } => {
                let origin = Vec3::from(origin);
                (Vec3::from(u_point) - origin).cross(Vec3::from(v_point) - origin)
            }
            _ => return None,
        }
        .normalized()?;
        let normal = if forward[id] { natural } else { -natural };
        let mut rings = Vec::with_capacity(face.loops.len());
        for boundary in &face.loops {
            let Loop::Edges { edges } = boundary else { return None };
            let mut ring = Vec::with_capacity(edges.len());
            for entry in edges {
                let edge = rec.edges.get(entry.edge as usize)?;
                ring.push(vertex(edge.vertices[usize::from(!entry.forward)])?.into());
            }
            rings.push(ring);
        }
        let (points, triangles) = solidcraft_kernel::osd::sheets::triangulate_trims(rings, normal.into())?;
        let base = u32::try_from(mesh.positions.len()).ok()?;
        mesh.normals.extend(std::iter::repeat_n(normal, points.len()));
        mesh.positions.extend(points.into_iter().map(Vec3::from));
        let face_id = u32::try_from(id).ok()?;
        for [a, b, c] in triangles {
            mesh.triangles.push([base.checked_add(a)?, base.checked_add(b)?, base.checked_add(c)?]);
            mesh.tri_face.push(face_id);
        }
    }
    for e in &rec.edges {
        mesh.edges.push(vec![vertex(e.vertices[0])?, vertex(e.vertices[1])?]);
        mesh.edge_faces.push(e.uses.iter().map(|u| u.face).collect());
    }
    Some(mesh)
}

/// Planar polygon faces need no curvature refinement. The display tessellator
/// can triangulate some imported trims which the quality mesher refuses. Only
/// use that triangulation when every face is represented with its exact area.
pub(super) fn verified_planar_mesh(body: &Body, chord: f64) -> Option<Mesh> {
    let record = body.record();
    if body.is_mesh()
        || record.faces.is_empty()
        || !record.faces.iter().all(|f| matches!(f.surface, Surface::Plane { .. } | Surface::PlaneThrough { .. }))
        || !record.edges.iter().all(|e| matches!(e.curve, Curve::Line { .. }))
    {
        return None;
    }
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(chord)).ok()?;
    if mesh.tri_face.len() != mesh.triangles.len() {
        return None;
    }
    let mut areas = vec![0.0; record.faces.len()];
    for (tri, &face) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let [a, b, c] = mesh.tri(tri)?;
        *areas.get_mut(face as usize)? += (b - a).cross(c - a).len() * 0.5;
    }
    for (i, area) in areas.into_iter().enumerate() {
        let exact = body.face_area(i).ok()??;
        if !(exact > 0. && area > 0. && (area - exact).abs() <= exact * 1e-6 + 1e-9) {
            return None;
        }
    }
    Some(mesh)
}

struct Stream {
    bytes: Vec<u8>,
    low: [f32; 3],
    high: [f32; 3],
}

impl Stream {
    fn new() -> Self {
        let mut bytes = vec![0; 170];
        let signature = b"+SprutCAM: OpenGL stream file (version 2.00)";
        bytes[..signature.len()].copy_from_slice(signature);
        bytes[101..106].copy_from_slice(&[2, 0, 0, 0, 6]);
        bytes.push(7);
        for i in 0..16 {
            bytes.extend(if i % 5 == 0 { 1_f64 } else { 0_f64 }.to_le_bytes());
        }
        Self { bytes, low: [f32::INFINITY; 3], high: [f32::NEG_INFINITY; 3] }
    }

    fn record(&mut self, data: &[u8]) -> Result<()> {
        if data.len() > super::osd::MAX_BYTES.saturating_sub(self.bytes.len()) {
            return Err(IoError::Invalid("OSD assembly exceeds 64 MiB. Choose fewer bodies or a coarser mesh quality.".into()));
        }
        self.bytes.extend_from_slice(data);
        Ok(())
    }

    fn triple(&mut self, code: u8, xyz: [f32; 3]) -> Result<()> {
        if !xyz.iter().all(|v| v.is_finite()) {
            return Err(IoError::Invalid("OSD coordinate, colour or normal outside the finite float32 range".into()));
        }
        let mut record = [code; 13];
        for (dst, x) in record[1..].chunks_exact_mut(4).zip(xyz) {
            dst.copy_from_slice(&x.to_le_bytes());
        }
        self.record(&record)
    }

    fn vertex(&mut self, p: Vec3) -> Result<()> {
        let xyz = p.to_f32();
        self.triple(3, xyz)?;
        for (i, x) in xyz.into_iter().enumerate() {
            self.low[i] = self.low[i].min(x);
            self.high[i] = self.high[i].max(x);
        }
        Ok(())
    }

    fn doubles(&mut self, values: impl IntoIterator<Item = f64>) -> Result<()> {
        for v in values {
            if !v.is_finite() {
                return Err(IoError::Invalid("Non-finite OSD analytic geometry".into()));
            }
            self.record(&v.to_le_bytes())?;
        }
        Ok(())
    }

    fn plane(&mut self, body: &Body, face: Option<u32>, boundaries: bool) -> Result<()> {
        if let Some(FaceSurface::Plane { point, normal }) = face.and_then(|id| solidcraft_kernel::face_surface(body, id as usize)) {
            if boundaries && let Some(f) = face.and_then(|id| body.record().faces.get(id as usize)) {
                for boundary in &f.loops {
                    let Loop::Edges { edges } = boundary else { continue };
                    for entry in edges {
                        let rec = body.record();
                        let Some(edge) = rec.edges.get(entry.edge as usize) else { return Err(IoError::Invalid("Invalid OSD boundary edge".into())) };
                        let [a, b] = edge.vertices;
                        let (a, b) = if entry.forward { (a, b) } else { (b, a) };
                        let vertex = |id: u32| {
                            rec.vertices
                                .get(id as usize)
                                .map(|p| Vec3::from(p.point))
                                .ok_or_else(|| IoError::Invalid("Invalid OSD boundary vertex".into()))
                        };
                        let (a, b) = (vertex(a)?, vertex(b)?);
                        let Some(dir) = normal.vec().cross(b - a).normalized() else {
                            return Err(IoError::Invalid("Collapsed OSD boundary edge".into()));
                        };
                        self.record(&[9])?;
                        self.doubles([a.x, a.y, a.z, b.x, b.y, b.z, dir.x, dir.y, dir.z])?;
                    }
                }
            }
            self.record(&[8])?;
            self.doubles([point.x, point.y, point.z, normal.x, normal.y, normal.z])?;
        }
        Ok(())
    }

    fn fill(&mut self, body: &Body, mesh: &Mesh, boundaries: bool) -> Result<()> {
        if mesh.triangles.is_empty() {
            return Err(IoError::Invalid("An OSD body has no triangles".into()));
        }
        let base = body.color().unwrap_or([0.75; 3]);
        let paints: std::collections::BTreeMap<_, _> = body.paint().into_iter().flat_map(|p| &p.faces).map(|p| (p.face, p.color)).collect();
        let face_count = if body.is_mesh() { 0 } else { body.face_count() };
        let mut first = true;
        let mut last_face = None;
        let mut last_normal = None;
        for (i, tri) in mesh.triangles.iter().enumerate() {
            let face = mesh.tri_face.get(i).copied().filter(|&f| (f as usize) < face_count);
            if first || last_face != face {
                if !first {
                    self.record(&[1])?;
                    self.plane(body, last_face, boundaries)?;
                }
                self.triple(4, face.and_then(|f| paints.get(&(f as usize)).copied()).unwrap_or(base))?;
                self.record(&[0, 4, 0, 0, 0])?;
                last_face = face;
                last_normal = None;
                first = false;
            }
            let points = mesh.tri(tri).ok_or_else(|| IoError::Invalid("Invalid OSD mesh triangle index".into()))?;
            let flat = (points[1] - points[0]).cross(points[2] - points[0]).normalized().unwrap_or_default();
            for (&index, p) in tri.iter().zip(points) {
                let normal = mesh.normals.get(index as usize).and_then(|n| n.normalized()).unwrap_or(flat);
                let normal = normal.to_f32();
                if last_normal != Some(normal) {
                    self.triple(2, normal)?;
                    last_normal = Some(normal);
                }
                self.vertex(p)?;
            }
        }
        self.record(&[1])?;
        self.plane(body, last_face, boundaries)
    }

    fn edges(&mut self, body: &Body, mesh: &Mesh, planar: &[Option<[f64; 3]>], outline: bool, hints: bool) -> Result<()> {
        for (id, edge) in mesh.edges.iter().enumerate() {
            if edge.len() < 2 || mesh.seams.get(id) == Some(&true) {
                continue;
            }
            if outline {
                self.record(&[0, 3, 0, 0, 0])?;
                for &p in edge {
                    self.vertex(p)?;
                }
                self.record(&[1])?;
            }
            if !hints || body.is_mesh() || mesh.display_only_edges {
                continue;
            }
            let Some(curve) = body.record().edges.get(id) else { continue };
            if matches!(curve.curve, Curve::Line { .. }) {
                let face = mesh.edge_faces.get(id).and_then(|faces| faces.first());
                let inward = planar.get(id).copied().flatten().or_else(|| face.and_then(|f| body.edge_inward(id, *f as usize).ok()));
                if let (Some(a), Some(b), Some(inward)) = (edge.first(), edge.last(), inward) {
                    self.record(&[9])?;
                    self.doubles([a.x, a.y, a.z, b.x, b.y, b.z].into_iter().chain(inward))?;
                }
            } else if let Some(c) = solidcraft_kernel::edge_circle(body, id) {
                let (p, n, a, b) = (c.center, c.axis, c.start, c.end);
                self.record(&[10])?;
                self.doubles([p.x, p.y, p.z, n.x, n.y, n.z, c.radius, a.x, a.y, a.z, b.x, b.y, b.z])?;
            }
        }
        Ok(())
    }
}

// On a plane the inward direction is to the left of the oriented loop, including
// around holes. Read the loops once instead of opening a kernel query for each edge.
fn planar_inwards(body: &Body, mesh: &Mesh) -> Vec<Option<[f64; 3]>> {
    if body.is_mesh() || mesh.display_only_edges {
        return Vec::new();
    }
    let record = body.record();
    let mut inward = vec![None; record.edges.len()];
    for face in &record.faces {
        let normal = match face.surface {
            Surface::Plane { u_axis, v_axis, .. } => Vec3::from(u_axis).cross(Vec3::from(v_axis)),
            Surface::PlaneThrough { origin, u_point, v_point } => {
                (Vec3::from(u_point) - Vec3::from(origin)).cross(Vec3::from(v_point) - Vec3::from(origin))
            }
            _ => continue,
        };
        for boundary in &face.loops {
            let Loop::Edges { edges } = boundary else { continue };
            for entry in edges {
                let id = entry.edge as usize;
                let Some(slot @ None) = inward.get_mut(id) else { continue };
                let Some(Curve::Line { start, end }) = record.edges.get(id).map(|e| &e.curve) else { continue };
                let tangent = Vec3::from(*end) - Vec3::from(*start);
                *slot = normal.cross(if entry.forward { tangent } else { -tangent }).normalized().map(Into::into);
            }
        }
    }
    inward
}

pub(super) fn write(items: &[(&ModelBody, Mesh)]) -> Result<Vec<u8>> {
    let mut stream = Stream::new();
    for (model, mesh) in items {
        let start = stream.bytes.len();
        // A body owns its fill and its outline. Repeating complete drawing
        // passes keeps touching parts independent without inventing opcodes.
        stream.record(&[5, 1])?;
        let body = &model.body;
        let polygonal = !body.is_mesh()
            && body.record().faces.iter().all(|f| matches!(f.surface, Surface::Plane { .. } | Surface::PlaneThrough { .. }))
            && body.record().edges.iter().all(|e| matches!(e.curve, Curve::Line { .. }));
        let planar = if polygonal { Vec::new() } else { planar_inwards(body, mesh) };
        stream.fill(body, mesh, polygonal)?;
        if !polygonal {
            stream.edges(body, mesh, &planar, false, true)?;
        }
        stream.record(&[5, 0])?;
        stream.triple(4, [0.1; 3])?;
        stream.edges(body, mesh, &planar, true, !polygonal)?;
        if stream.bytes.len() - start > solidcraft_kernel::osd::MAX_BYTES - 299 {
            return Err(IoError::Invalid(format!("OSD drawing for {} exceeds 16 MiB. Choose a coarser mesh quality.", model.name)));
        }
    }
    if !stream.low[0].is_finite() {
        return Err(IoError::Empty);
    }
    for (dst, x) in stream.bytes[106..154].chunks_exact_mut(8).zip(stream.low.into_iter().chain(stream.high)) {
        dst.copy_from_slice(&f64::from(x).to_le_bytes());
    }
    Ok(stream.bytes)
}
