//! Decode SprutCAM OpenGL stream 2.00 and recover geometric surfaces and shells.
#![forbid(unsafe_code)]

pub mod attributes;
pub mod bores;
pub mod bosses;
pub mod export;
pub mod interface;
mod placement;
pub mod planar;
pub mod repair;
pub mod revolution;
pub mod rim;
pub mod sheets;
pub mod solid;
pub mod turned;

use attributes::{Attributes, Corner};
use std::collections::HashMap;
use std::io::{Cursor, Read};

pub const MAX_BYTES: usize = 16 << 20;
const HEADER: &[u8] = b"+SprutCAM: OpenGL stream file (version 2.00)";

fn take<const N: usize>(r: &mut Cursor<&[u8]>) -> Result<[u8; N], String> {
    let mut data = [0; N];
    r.read_exact(&mut data)
        .map_err(|_| format!("Incomplete OSD record at byte {}", r.position()))?;
    Ok(data)
}

#[derive(Default)]
pub struct Mesh {
    pub points: Vec<[f32; 3]>,
    ids: HashMap<[u32; 3], usize>,
    pub indices: Vec<usize>,
    colors: Vec<Option<[u8; 3]>>,
}

impl Mesh {
    pub fn release_vertex_index(&mut self) {
        self.ids = HashMap::new();
    }
    fn vertex(&mut self, p: [f32; 3]) -> usize {
        let key = p.map(|x| if x == 0.0 { 0 } else { x.to_bits() });
        *self.ids.entry(key).or_insert_with(|| {
            self.points.push(p);
            self.points.len() - 1
        })
    }

    fn triangle(&mut self, a: usize, b: usize, c: usize) {
        let [p, q, r] = [self.points[a], self.points[b], self.points[c]].map(|v| v.map(f64::from));
        let u: [f64; 3] = std::array::from_fn(|i| q[i] - p[i]);
        let v: [f64; 3] = std::array::from_fn(|i| r[i] - p[i]);
        if (0..3).any(|i| u[i] * v[(i + 1) % 3] != u[(i + 1) % 3] * v[i]) {
            self.indices.extend([a, b, c]);
        }
    }

    fn finish(
        &mut self,
        mode: u32,
        vertices: &[Corner],
        attrs: &mut Attributes,
    ) -> Result<(), String> {
        let mut emit = |a: Corner, b: Corner, c: Corner| {
            let before = self.indices.len();
            self.triangle(a.id, b.id, c.id);
            if self.indices.len() > before {
                self.colors
                    .push(if a.color == b.color && b.color == c.color {
                        a.color
                    } else {
                        None
                    });
                attrs.normals.extend([a.normal, b.normal, c.normal]);
            }
        };
        match mode {
            3 => (), // line strip
            4 if vertices.len().is_multiple_of(3) => {
                for t in vertices.as_chunks::<3>().0 {
                    emit(t[0], t[1], t[2]);
                }
            }
            5 => {
                for (i, t) in vertices.windows(3).enumerate() {
                    emit(t[i % 2], t[1 - i % 2], t[2]);
                }
            }
            6 => {
                for t in vertices.windows(3) {
                    emit(vertices[0], t[1], t[2]);
                }
            }
            _ => {
                return Err(format!(
                    "Invalid primitive {mode} with {} vertices",
                    vertices.len()
                ));
            }
        }
        Ok(())
    }
}

pub fn decode(
    data: &[u8],
) -> Result<(Mesh, Vec<bores::Circle>, Vec<bores::Circle>, Attributes), String> {
    if data.len() > MAX_BYTES {
        return Err("OSD exceeds the 16 MiB import limit".into());
    }
    if !(data.starts_with(HEADER)
        || data.starts_with(b"+ The CAM: OpenGL stream file (version 2.00)"))
    {
        return Err(
            "Unsupported OSD signature or version (expected OpenGL stream file 2.00)".into(),
        );
    }
    // Both producers place the first matrix after the same 170-byte preamble.
    // The last 16 preamble bytes vary between writers.
    if data.get(101..106) != Some(&[2, 0, 0, 0, 6]) || data.get(170) != Some(&7) {
        return Err("Unsupported OSD 2.00 preamble or missing initial placement".into());
    }
    let mut r = Cursor::new(data);
    r.set_position(171);
    let mut values = [0.; 16];
    for x in &mut values {
        *x = f64::from_le_bytes(take(&mut r)?);
    }
    let placement = placement::Placement::new(values)?;
    let mut circles = Vec::new();
    let mut arcs: Vec<bores::Circle> = Vec::new();
    let mut mesh = Mesh::default();
    let mut attrs = Attributes::default();
    let mut color = None;
    let mut normal = None;
    let mut line_last = None;
    let mut group_start = 0;
    let mut mode = None;
    let mut outline_pass = false;
    let mut boundary = Vec::new();
    let mut vertices = Vec::new();
    while r.position() < data.len() as u64 {
        let offset = r.position();
        // Some streams pad the last outline plane to a later offset with zeroes.
        // Only accept padding when the entire remaining record has a known size
        // and opcode. Never search ahead for a vertex or resume a broken draw.
        let tail = &data[offset as usize..];
        if outline_pass && mode.is_none() && tail.len() > 49 && tail.len() <= 65 {
            let pad = tail.len() - 49;
            if tail[pad] == 8 && tail[..pad].iter().all(|&b| b == 0) {
                r.set_position(offset + pad as u64);
            }
        }
        match take::<1>(&mut r)?[0] {
            0 if mode.is_none() => {
                boundary.clear();
                let m = u32::from_le_bytes(take(&mut r)?);
                if !(3..=6).contains(&m) {
                    return Err(format!("Unsupported primitive {m} at {offset}"));
                }
                mode = Some(m);
                vertices.clear();
                line_last = None;
            }
            1 if mode.is_some() => {
                let before = mesh.indices.len();
                mesh.finish(mode.take().unwrap_or_default(), &vertices, &mut attrs)?;
                if mesh.indices.len() > before {
                    attrs.draw_ends.push(mesh.indices.len() / 3);
                }
            }
            3 if mode.is_some() => {
                let mut p = [0.; 3];
                for x in &mut p {
                    *x = f32::from_le_bytes(take(&mut r)?);
                    if !x.is_finite() {
                        return Err(format!("Invalid vertex at {offset}"));
                    }
                }
                if mode != Some(3) {
                    let p = placement.point(p.map(f64::from)).map(|v| v as f32);
                    if !p.iter().all(|v| v.is_finite()) {
                        return Err(format!("Invalid placed vertex at {offset}"));
                    }
                    vertices.push(Corner {
                        id: mesh.vertex(p),
                        color,
                        normal,
                    });
                } else {
                    let k = attributes::key(p.map(f64::from));
                    if let Some(prev) = line_last {
                        attrs.outline.insert(attributes::edge(prev, k));
                    }
                    line_last = Some(k);
                }
            }
            op @ (2 | 4) => {
                let mut v = [0.; 3];
                for x in &mut v {
                    *x = f32::from_le_bytes(take(&mut r)?);
                }
                if op == 4 {
                    color = v
                        .iter()
                        .all(|x| x.is_finite())
                        .then(|| v.map(|x| (255. * x.clamp(0., 1.)).round() as u8));
                } else {
                    normal = attributes::unit(placement.vector(v.map(f64::from)));
                }
            }
            5 => {
                boundary.clear();
                let pass = take::<1>(&mut r)?[0];
                outline_pass = pass == 0;
                attrs.observe_pass(pass);
                group_start = mesh.indices.len();
            }
            7 => {
                return Err(format!(
                    "Unsupported additional OSD placement at byte {offset}"
                ));
            }
            // Supplementary geometric records in the sample, outside draw calls.
            8 if mode.is_none() => {
                let mut v = [0.; 6];
                for x in &mut v {
                    *x = f64::from_le_bytes(take(&mut r)?);
                }
                attrs.observe_plane(&v, &placement, &mesh, group_start);
                if !outline_pass && !boundary.is_empty() {
                    attrs
                        .polygon_edges
                        .push((mesh.indices.len() / 3, std::mem::take(&mut boundary)));
                }
                group_start = mesh.indices.len();
            }
            9 if mode.is_none() => {
                let mut v = [0.; 9];
                for x in &mut v {
                    *x = f64::from_le_bytes(take(&mut r)?);
                }
                if v.iter().all(|x| x.is_finite()) {
                    if !outline_pass {
                        boundary.push([
                            placement.point([v[0], v[1], v[2]]),
                            placement.point([v[3], v[4], v[5]]),
                        ]);
                    }
                    attrs.edges.insert(attributes::edge(
                        attributes::key([v[0], v[1], v[2]]),
                        attributes::key([v[3], v[4], v[5]]),
                    ));
                }
            }
            10 if mode.is_none() => {
                let mut a = [0.; 13];
                for x in &mut a {
                    *x = f64::from_le_bytes(take(&mut r)?);
                }
                let start = [a[7], a[8], a[9]];
                let mut full = a;
                full[10..13].copy_from_slice(&start);
                if let Some(mut c) = bores::Circle::from_record(full) {
                    let end = [a[10], a[11], a[12]];
                    let v: [f64; 3] = std::array::from_fn(|i| end[i] - c.center[i]);
                    if (v.iter().map(|x| x * x).sum::<f64>().sqrt() - c.radius).abs() < 0.003
                        && v.iter().zip(c.axis).map(|(x, n)| x * n).sum::<f64>().abs() < 0.003
                    {
                        c.center = placement.point(c.center);
                        c.axis = placement.vector(c.axis);
                        if arcs.len() <= 256 && !arcs.iter().any(|b| c.same(b)) {
                            arcs.push(c);
                        }
                    }
                }
                if circles.len() < 256
                    && let Some(mut c) = bores::Circle::from_record(a)
                {
                    c.center = placement.point(c.center);
                    let axis = placement.vector(c.axis);
                    let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
                    c.axis = axis.map(|v| v / length);
                    if !circles.iter().any(|b| c.same(b)) {
                        circles.push(c);
                    }
                }
            }
            op => {
                return Err(format!(
                    "Unsupported or misplaced OSD record {op} at byte {offset}"
                ));
            }
        }
    }
    if mode.is_some() || mesh.indices.is_empty() {
        return Err("Incomplete or empty surface mesh".into());
    }
    Ok((mesh, circles, arcs, attrs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_uses_vertex_normals_or_the_oriented_triangle_and_checks_face_coverage() {
        use solidcore_record::Vec3;
        let mut mesh = solidcore_tess::Mesh {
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
        assert!(export::fill_triangles(&mesh).next().unwrap().is_none());
        assert!(!export::covers_planar_faces(&mesh, 1, |_| Some(3.)));
    }

    // A single open triangle, expressed directly as OSD records.
    fn triangle() -> Vec<u8> {
        let mut bytes = vec![0; 170];
        bytes[..HEADER.len()].copy_from_slice(HEADER);
        bytes[101..106].copy_from_slice(&[2, 0, 0, 0, 6]);
        bytes.push(7);
        for i in 0..16 {
            bytes.extend(if i % 5 == 0 { 1_f64 } else { 0_f64 }.to_le_bytes());
        }
        bytes.push(0);
        bytes.extend(4_u32.to_le_bytes());
        for p in [[0_f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
            bytes.push(3);
            for x in p {
                bytes.extend(x.to_le_bytes());
            }
        }
        bytes.push(1);
        bytes
    }

    #[test]
    fn recovers_a_bounded_draw_face_only_when_its_line_records_cover_the_fill() {
        let mut bytes = triangle();
        let polygon = [[0_f64, 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            bytes.push(9);
            for n in a.iter().chain(b).chain(&[0., 0., 1.]) {
                bytes.extend(n.to_le_bytes());
            }
        }
        bytes.push(8);
        for n in [0_f64, 0., 0., 0., 0., 1.] {
            bytes.extend(n.to_le_bytes());
        }
        let (mesh, _, _, mut attrs) = decode(&bytes).unwrap();
        let faces = sheets::drawn_polygons(&mesh, &attrs).unwrap();
        let step = faces.to_step(true);
        assert!(!faces.closed);
        assert!(step.contains("SHELL_BASED_SURFACE_MODEL"));
        assert!(step.contains("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT"));
        attrs.polygon_edges[0].1[1][0][0] = 2.;
        assert!(sheets::drawn_polygons(&mesh, &attrs).is_none());
    }

    #[test]
    fn triangulates_a_vertical_trim_with_a_hole_and_collinear_sides() {
        let points = |xy: &[[f64; 2]]| {
            xy.iter()
                .map(|&[x, z]| [x + 12500., 7., z - 9800.])
                .collect()
        };
        let hole = points(&[[2., 2.], [2., 4.], [4., 4.], [4., 2.]]);
        let outer = points(&[[0., 0.], [3., 0.], [8., 0.], [8., 8.], [0., 8.]]);
        let (p, t) = sheets::triangulate_trims(vec![hole, outer], [0., -1., 0.]).unwrap();
        let mut area = 0.;
        for tri in t {
            let [a, b, c] = tri.map(|i| p[i as usize]);
            let twice = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
            assert!(twice >= 0.);
            area += twice / 2.;
        }
        assert_eq!(area, 60.);
    }

    #[test]
    fn crossing_sheet_trim_fills_both_lobes_up_to_the_intersection() {
        let ring = vec![[0., 0., 0.], [4., 4., 0.], [0., 4., 0.], [4., 0., 0.]];
        let (p, tris) = sheets::triangulate_trims(vec![ring], [0., 0., 1.]).unwrap();
        let mut area = 0.;
        assert!(p.contains(&[2., 2., 0.]));
        for t in tris {
            let [a, b, c] = t.map(|i| p[i as usize]);
            area += ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])) / 2.;
        }
        assert_eq!(area, 8.);
    }

    #[test]
    fn terminal_outline_plane_allows_zero_padding_but_draw_data_does_not() {
        let mut bytes = triangle();
        bytes.extend([5, 0]);
        let end = bytes.len();
        bytes.extend([0; 9]);
        bytes.push(8);
        for value in [0_f64, 0., 0., 0., 0., 1.] {
            bytes.extend(value.to_le_bytes());
        }
        assert_eq!(decode(&bytes).unwrap().0.indices.len(), 3);
        bytes[end + 6] = 255;
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn reads_triangle_and_rejects_truncated_records() {
        let mut bytes = triangle();
        let (mesh, _, _, _) = decode(&bytes).unwrap();
        assert_eq!(mesh.indices, [0, 1, 2]);
        assert_eq!(mesh.points[2], [0., 1., 0.]);
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_err());
        }
        bytes.push(255);
        assert!(decode(&bytes).is_err());
    }
}
