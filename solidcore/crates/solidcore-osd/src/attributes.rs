use super::{Mesh, placement::Placement};
use cad_geom::det;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

type Color = [u8; 3];
type Key = [i64; 3];
pub fn key(p: [f64; 3]) -> Key {
    p.map(|x| (x * 1000.).round() as i64)
}
pub fn edge(a: Key, b: Key) -> (Key, Key) {
    (a.min(b), a.max(b))
}
pub fn unit(v: [f64; 3]) -> Option<[f32; 3]> {
    let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    (len.is_finite() && len > 1e-10).then(|| v.map(|x| (x / len) as f32))
}

#[derive(Clone, Copy)]
pub struct Corner {
    pub id: usize,
    pub color: Option<Color>,
    pub normal: Option<[f32; 3]>,
}
#[derive(Default)]
pub struct Attributes {
    pub draw_ends: Vec<usize>,
    pub polygon_edges: Vec<(usize, Vec<[[f64; 3]; 2]>)>,
    pub normals: Vec<Option<[f32; 3]>>,
    pub edges: HashSet<(Key, Key)>,
    pub outline: HashSet<(Key, Key)>,
    pub passes: [usize; 3],
    pub planar_triangles: usize,
    pub filled_normals: usize,
}
impl Attributes {
    pub fn observe_pass(&mut self, value: u8) {
        let i = match value {
            1 => 0,
            0 => 1,
            _ => 2,
        };
        self.passes[i] += 1;
    }
    pub fn observe_plane(
        &mut self,
        v: &[f64; 6],
        placement: &Placement,
        mesh: &Mesh,
        start: usize,
    ) {
        if !v.iter().all(|x| x.is_finite()) {
            return;
        }
        let n = placement.vector([v[3], v[4], v[5]]);
        let length = n.iter().map(|x| x * x).sum::<f64>().sqrt();
        if (length - 1.).abs() > 1e-5 {
            return;
        }
        let n = n.map(|x| x / length);
        let origin = placement.point([v[0], v[1], v[2]]);
        // A plane record follows a draw group. Require agreement with both the
        // vertex positions and winding before using it as a shading fallback.
        for (i, t) in mesh.indices[start..].as_chunks::<3>().0.iter().enumerate() {
            let p = [t[0], t[1], t[2]].map(|j| mesh.points[j].map(f64::from));
            if !p
                .iter()
                .all(|q| (0..3).map(|k| (q[k] - origin[k]) * n[k]).sum::<f64>().abs() <= 0.002)
            {
                continue;
            }
            let [a, b, c] = p;
            let u = std::array::from_fn::<_, 3, _>(|k| b[k] - a[k]);
            let v = std::array::from_fn::<_, 3, _>(|k| c[k] - a[k]);
            let cross = std::array::from_fn(|k| {
                u[(k + 1) % 3] * v[(k + 2) % 3] - v[(k + 1) % 3] * u[(k + 2) % 3]
            });
            if !unit(cross)
                .is_some_and(|f| (0..3).map(|k| f64::from(f[k]) * n[k]).sum::<f64>() > 0.99999)
            {
                continue;
            }
            self.planar_triangles += 1;
            for normal in &mut self.normals[start + 3 * i..start + 3 * i + 3] {
                if normal.is_none() {
                    *normal = Some(n.map(|x| x as f32));
                    self.filled_normals += 1;
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Paint {
    base: Option<Color>,
    faces: Vec<([f64; 3], Color)>,
}
pub fn paint(mesh: &Mesh) -> Paint {
    let mut area = BTreeMap::<Option<Color>, f64>::new();
    for (tri, &color) in mesh.indices.as_chunks::<3>().0.iter().zip(&mesh.colors) {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| mesh.points[i].map(f64::from));
        let v = std::array::from_fn::<_, 3, _>(|k| b[k] - a[k]);
        let w = std::array::from_fn::<_, 3, _>(|k| c[k] - a[k]);
        let twice_area = (0..3)
            .map(|k| det::powi(v[k] * w[(k + 1) % 3] - v[(k + 1) % 3] * w[k], 2))
            .sum::<f64>()
            .sqrt();
        *area.entry(color).or_default() += twice_area;
    }
    let base = if area.contains_key(&None) {
        None
    } else {
        area.into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .and_then(|x| x.0)
    };
    let mut faces = Vec::new();
    for (t, &color) in mesh.indices.as_chunks::<3>().0.iter().zip(&mesh.colors) {
        if let Some(rgb) = color.filter(|_| color != base) {
            faces.push((
                std::array::from_fn(|k| {
                    t.iter().map(|&j| f64::from(mesh.points[j][k])).sum::<f64>() / 3.
                }),
                rgb,
            ));
        }
    }
    Paint { base, faces }
}
fn look(rgb: Color) -> Value {
    json!({"name":format!("OSD #{:02X}{:02X}{:02X}",rgb[0],rgb[1],rgb[2]),"color":rgb})
}
pub fn assign(bodies: &mut Map<String, Value>, faces: &mut Vec<Value>, name: &str, paint: &Paint) {
    if let Some(rgb) = paint.base {
        bodies.insert(name.into(), look(rgb));
    }
    faces.extend(
        paint
            .faces
            .iter()
            .map(|(point, color)| json!({"body":name,"point":point,"look":look(*color)})),
    );
}
#[derive(serde::Serialize)]
pub struct MeshGroup {
    pub name: String,
    #[serde(skip)]
    pub component: usize,
    pub positions: Vec<f32>,
    pub triangles: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub corner_normals: Vec<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[f64; 3]>,
}
impl MeshGroup {
    /// Transfer the connectivity to a 32-bit index buffer for a mesh body.
    /// Validate it before handing the mesh to the document layer.
    pub fn take_triangle_indices(&mut self) -> Result<(usize, std::sync::Arc<[u32]>), String> {
        let vertices = self.positions.len() / 3;
        if !self.triangles.len().is_multiple_of(3)
            || self
                .triangles
                .iter()
                .any(|&i| i >= vertices || u32::try_from(i).is_err())
        {
            return Err("Invalid OSD mesh connectivity".into());
        }
        let count = self.triangles.len() / 3;
        let indices = std::mem::take(&mut self.triangles)
            .into_iter()
            .map(|i| i as u32)
            .collect();
        Ok((count, indices))
    }

    pub fn replace_geometry(&mut self, mesh: Mesh) {
        self.positions = mesh.points.into_iter().flatten().collect();
        self.triangles = mesh.indices;
        self.corner_normals.clear();
    }
}
/// Large single-colour drawings can hand off the original indices and points.
/// Only split and reindex when more than one colour is actually used.
pub(super) fn into_mesh_groups(
    mut mesh: Mesh,
    attrs: Attributes,
    name: &str,
) -> Result<Vec<MeshGroup>, String> {
    mesh.release_vertex_index();
    let mut colours = HashSet::new();
    for &colour in &mesh.colors {
        colours.insert(colour);
        if colours.len() > 1024 {
            return Err("OSD exceeds the mesh colour group limit".into());
        }
    }
    if colours.len() > 1 {
        return Ok(mesh_groups(&mesh, &attrs, name, &[]));
    }
    // A collapsed triangle or an unfinished strip can leave unreferenced
    // points. Keep them out of the body's extent, just as reindexing does.
    let mut remap = vec![0; mesh.points.len()];
    for &id in &mesh.indices {
        *remap.get_mut(id).ok_or("Invalid OSD mesh vertex index")? = 1;
    }
    let mut used = 0;
    let mut slots = remap.iter_mut();
    mesh.points.retain(|_| {
        let Some(id) = slots.next().filter(|id| **id != 0) else {
            return false;
        };
        *id = used;
        used += 1;
        true
    });
    for id in &mut mesh.indices {
        *id = *remap.get(*id).ok_or("Invalid OSD mesh vertex index")?;
    }
    drop(remap);
    let color = mesh.colors.first().copied().flatten();
    let corner_normals = if attrs.normals.iter().all(Option::is_some) {
        attrs.normals.into_iter().flatten().flatten().collect()
    } else {
        Vec::new()
    };
    Ok(vec![MeshGroup {
        name: name.into(),
        component: 0,
        positions: mesh.points.into_iter().flatten().collect(),
        triangles: mesh.indices,
        corner_normals,
        color: color.map(|c| c.map(|x| f64::from(x) / 255.)),
    }])
}
pub fn mesh_groups(
    mesh: &Mesh,
    attrs: &Attributes,
    name: &str,
    components: &[usize],
) -> Vec<MeshGroup> {
    let mut groups = BTreeMap::<(usize, Option<Color>), Vec<usize>>::new();
    for (i, &color) in mesh.colors.iter().enumerate() {
        if components.get(i) == Some(&usize::MAX) {
            continue;
        }
        groups
            .entry((components.get(i).copied().unwrap_or(0), color))
            .or_default()
            .push(i);
    }
    let multi = groups.len() > 1;
    groups
        .into_iter()
        .map(|((component, color), triangles)| {
            let mut group = Mesh::default();
            let mut normals = Vec::new();
            let mut complete = true;
            for face in triangles {
                for j in face * 3..face * 3 + 3 {
                    let vertex = group.vertex(mesh.points[mesh.indices[j]]);
                    group.indices.push(vertex);
                    if let Some(n) = attrs.normals[j] {
                        normals.extend(n);
                    } else {
                        complete = false;
                    }
                }
            }
            let label = if component > 0 {
                format!("{name} · {component}")
            } else {
                match (multi, color) {
                    (true, Some([r, g, b])) => format!("{name} #{r:02X}{g:02X}{b:02X}"),
                    (true, None) => format!("{name} (default)"),
                    _ => name.into(),
                }
            };
            MeshGroup {
                name: label,
                component,
                positions: group.points.into_iter().flatten().collect(),
                triangles: group.indices,
                color: color.map(|c| c.map(|x| f64::from(x) / 255.)),
                corner_normals: if complete { normals } else { Vec::new() },
            }
        })
        .collect()
}
