use super::{Mesh, facets::placement::Placement};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

type Color = [u8; 3];
pub use crate::facets::attributes::{Paint, edge, key, paint, unit};
type Key = [i64; 3];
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
    pub fn observe_plane(&mut self, v: &[f64; 6], placement: &Placement, mesh: &Mesh, start: usize) {
        if !v.iter().all(|x| x.is_finite()) {
            return;
        }
        let n = placement.vector([v[3], v[4], v[5]]);
        let origin = placement.point([v[0], v[1], v[2]]);
        crate::facets::attributes::matching_plane_triangles(mesh, start, origin, n, |i, n| {
            self.planar_triangles += 1;
            for normal in &mut self.normals[start + 3 * i..start + 3 * i + 3] {
                if normal.is_none() {
                    *normal = Some(n);
                    self.filled_normals += 1;
                }
            }
        });
    }
}
fn look(rgb: Color) -> Value {
    json!({"name":format!("OSD #{:02X}{:02X}{:02X}",rgb[0],rgb[1],rgb[2]),"color":rgb})
}
pub fn assign(bodies: &mut Map<String, Value>, faces: &mut Vec<Value>, name: &str, paint: &Paint) {
    if let Some(rgb) = paint.base {
        bodies.insert(name.into(), look(rgb));
    }
    faces.extend(paint.faces.iter().map(|(point, color)| json!({"body":name,"point":point,"look":look(*color)})));
}
#[derive(serde::Serialize)]
pub struct MeshGroup {
    pub name: String,
    #[serde(skip)]
    pub component: usize,
    pub positions: Vec<f32>,
    #[serde(rename = "triangles")]
    pub indices: Vec<usize>,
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
        if !self.indices.len().is_multiple_of(3) || self.indices.iter().any(|&i| i >= vertices || u32::try_from(i).is_err()) {
            return Err("Invalid OSD mesh connectivity".into());
        }
        let count = self.indices.len() / 3;
        let indices = std::mem::take(&mut self.indices).into_iter().map(|i| i as u32).collect();
        Ok((count, indices))
    }

    pub fn replace_geometry(&mut self, mesh: Mesh) {
        self.positions = mesh.points.into_iter().flatten().collect();
        self.indices = mesh.indices;
        self.corner_normals.clear();
    }
}
/// Large single-colour drawings can hand off the original indices and points.
/// Only split and reindex when more than one colour is actually used.
pub(super) fn into_mesh_groups(mut mesh: Mesh, attrs: Attributes, name: &str) -> Result<Vec<MeshGroup>, String> {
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
    let corner_normals = if attrs.normals.iter().all(Option::is_some) { attrs.normals.into_iter().flatten().flatten().collect() } else { Vec::new() };
    Ok(vec![MeshGroup {
        name: name.into(),
        component: 0,
        positions: mesh.points.into_iter().flatten().collect(),
        indices: mesh.indices,
        corner_normals,
        color: color.map(|c| c.map(|x| f64::from(x) / 255.)),
    }])
}
pub fn mesh_groups(mesh: &Mesh, attrs: &Attributes, name: &str, components: &[usize]) -> Vec<MeshGroup> {
    let mut groups = BTreeMap::<(usize, Option<Color>), Vec<usize>>::new();
    for (i, &color) in mesh.colors.iter().enumerate() {
        if components.get(i) == Some(&usize::MAX) {
            continue;
        }
        groups.entry((components.get(i).copied().unwrap_or(0), color)).or_default().push(i);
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
                indices: group.indices,
                color: color.map(|c| c.map(|x| f64::from(x) / 255.)),
                corner_normals: if complete { normals } else { Vec::new() },
            }
        })
        .collect()
}
