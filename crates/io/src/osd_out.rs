//! SprutCAM OpenGL stream 2.00. Vertices are written in design coordinates (mm),
//! with identity placement. Source-file transforms must not be applied a second time.
use super::{IoError, Mesh, Result, Vec3};
use solidcraft_doc::ModelBody;
use solidcraft_osd::export;
use solidcraft_kernel::{Body, FaceSurface};

pub(super) fn verified_planar_mesh(body: &Body, chord: f64) -> Option<Mesh> {
    let record = body.record();
    if body.is_mesh() || record.faces.is_empty() || !export::is_polygonal(record) {
        return None;
    }
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(chord)).ok()?;
    export::covers_planar_faces(&mesh, record.faces.len(), |id| body.face_area(id).ok().flatten()).then_some(mesh)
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
        if data.len() > super::osd::MAX_ASSEMBLY_BYTES.saturating_sub(self.bytes.len()) {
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
        for (dst, x) in record[1..].as_chunks_mut::<4>().0.iter_mut().zip(xyz) {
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
            if boundaries && let Some(id) = face {
                for edge in export::plane_boundaries(body.record(), id as usize, normal.vec()) {
                    let edge = edge.map_err(|reason| IoError::Invalid(reason.into()))?;
                    self.record(&[9])?;
                    self.doubles(edge.start.into_iter().chain(edge.end).chain(edge.inward))?;
                }
            }
            self.record(&[8])?;
            self.doubles([point.x, point.y, point.z, normal.x, normal.y, normal.z])?;
        }
        Ok(())
    }

    fn fill(&mut self, body: &Body, mesh: &Mesh, boundaries: bool) -> Result<usize> {
        let triangles = export::fill_triangles(mesh);
        if triangles.len() == 0 {
            return Err(IoError::Invalid("An OSD body has no triangles".into()));
        }
        let base = body.color().unwrap_or([0.75; 3]);
        let paints: std::collections::BTreeMap<_, _> = body.paint().into_iter().flat_map(|p| &p.faces).map(|p| (p.face, p.color)).collect();
        let face_count = if body.is_mesh() { 0 } else { body.face_count() };
        let mut first = true;
        let mut last_face = None;
        let mut last_normal = None;
        let mut collapsed = 0;
        for (i, tri) in triangles.enumerate() {
            let corners = match tri {
                Ok(corners) => corners,
                Err(export::TriangleError::InvalidIndex) => return Err(IoError::Invalid("Invalid OSD mesh triangle index".into())),
                Err(export::TriangleError::Collapsed) => {
                    collapsed += 1;
                    continue;
                }
            };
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
            for (p, normal) in corners {
                if last_normal != Some(normal) {
                    self.triple(2, normal)?;
                    last_normal = Some(normal);
                }
                self.vertex(p)?;
            }
        }
        // Two opposite faces can survive rounding as coincident sheets even when
        // the entire thickness of the body has disappeared along one axis.
        if first || (collapsed != 0 && lost_axis(mesh)) {
            return Err(IoError::Invalid("An OSD body collapsed at float32 precision. Move the model closer to the origin.".into()));
        }
        self.record(&[1])?;
        self.plane(body, last_face, boundaries)?;
        Ok(collapsed)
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
            if export::is_line(&curve.curve) {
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

fn lost_axis(mesh: &Mesh) -> bool {
    let Some(&first) = mesh.positions.first() else { return false };
    let original = <[f64; 3]>::from(first);
    let encoded = first.to_f32();
    (0..3)
        .any(|i| mesh.positions.iter().all(|p| p.to_f32()[i] == encoded[i]) && mesh.positions.iter().any(|&p| <[f64; 3]>::from(p)[i] != original[i]))
}

pub(super) fn write(items: &[(&ModelBody, Mesh)], notes: &mut Vec<String>) -> Result<Vec<u8>> {
    let mut stream = Stream::new();
    for (model, mesh) in items {
        let start = stream.bytes.len();
        // A body owns its fill and its outline. Repeating complete drawing
        // passes keeps touching parts independent without inventing opcodes.
        stream.record(&[5, 1])?;
        let body = &model.body;
        let polygonal = !body.is_mesh() && export::is_polygonal(body.record());
        let planar = if polygonal || body.is_mesh() || mesh.display_only_edges { Vec::new() } else { export::planar_inwards(body.record()) };
        let collapsed = stream.fill(body, mesh, polygonal)?;
        if collapsed != 0 {
            notes.push(format!("{}: omitted {collapsed} zero-area triangles at OSD float32 precision", model.name));
        }
        if !polygonal {
            stream.edges(body, mesh, &planar, false, true)?;
        }
        stream.record(&[5, 0])?;
        stream.triple(4, [0.1; 3])?;
        stream.edges(body, mesh, &planar, true, !polygonal)?;
        if stream.bytes.len() - start > solidcraft_osd::MAX_BYTES - 299 {
            return Err(IoError::Invalid(format!("OSD drawing for {} exceeds 16 MiB. Choose a coarser mesh quality.", model.name)));
        }
    }
    if !stream.low[0].is_finite() {
        return Err(IoError::Empty);
    }
    for (dst, x) in stream.bytes[106..154].as_chunks_mut::<8>().0.iter_mut().zip(stream.low.into_iter().chain(stream.high)) {
        dst.copy_from_slice(&f64::from(x).to_le_bytes());
    }
    Ok(stream.bytes)
}

#[cfg(test)]
#[test]
fn osd_closed_fill_survives_an_extra_vertex_on_one_side_of_a_shared_edge() {
    let mut stream = Stream::new();
    stream.record(&[5, 1]).unwrap();
    let o = [0., 0., 0.];
    let x = [2., 0., 0.];
    let y = [0., 2., 0.];
    let z = [0., 0., 2.];
    let diagonal = [1. / 3_f64.sqrt(); 3];
    for (face, normal) in [([o, y, x], [0., 0., -1.]), ([o, x, z], [0., -1., 0.]), ([o, z, y], [-1., 0., 0.]), ([x, y, z], diagonal)] {
        stream.record(&[0, 4, 0, 0, 0]).unwrap();
        stream.triple(2, normal.map(|v| v as f32)).unwrap();
        for point in face {
            stream.vertex(Vec3::from(point)).unwrap();
        }
        stream.record(&[1]).unwrap();
        let mut outline = face.to_vec();
        if face == [o, y, x] {
            outline.push([1., 0., 0.]);
        }
        outline.push(face[0]);
        for pair in outline.windows(2) {
            stream.record(&[9]).unwrap();
            stream.doubles(pair.iter().flatten().copied().chain(normal)).unwrap();
        }
        stream.record(&[8]).unwrap();
        stream.doubles(face[0].into_iter().chain(normal)).unwrap();
        if face == [o, y, x] {
            let (_, report) = super::osd::read(&stream.bytes, "sheet.osd", true).unwrap();
            assert_eq!(report["summary"], "Surface from verified planar boundaries");
        }
    }
    let (_, report) = super::osd::read(&stream.bytes, "closed.osd", true).unwrap();
    assert!(report["items"].as_array().unwrap().iter().any(|item| item["code"] == "faceted_solid"));
}
