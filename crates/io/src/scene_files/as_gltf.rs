//! A scene as a binary glTF file for [`crate::read_gltf`], which makes components of placed, shared
//! and scaled objects. It holds what a design takes of a scene: shapes, normals and plain looks.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use cad_values::Vec3;
use serde_json::{Map as Fields, Value, json};
use solidcraft_scene_files::frame::Frame;
use solidcraft_scene_files::{Material, Mesh, Scene};

use crate::glb::{Chunk, ELEMENT_ARRAY_BUFFER, FLOAT, UNSIGNED_INT, container};
use crate::{IoError, Result};

/// The file, in metres and with Z up as the scene has it. What is hidden, empty, textured or posed
/// by shape keys is the caller's to settle first ([`super::import`]).
///
/// # Errors
/// A placement can't be worked out, or the file would be too large.
pub(super) fn glb(scene: Scene) -> Result<Vec<u8>> {
    let scene = scene.in_frame(&Frame::BLENDER.from_scene())?;
    let mut chunk = Chunk::default();
    // A mesh holds its materials here, so one shown with others is written again.
    let mut meshes: Vec<Value> = Vec::new();
    let mut places: HashMap<(usize, &[Option<usize>]), usize> = HashMap::new();
    let mut children: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut roots = Vec::new();
    let mut nodes: Vec<Value> = Vec::with_capacity(scene.nodes.len());
    for (i, node) in scene.nodes.iter().enumerate() {
        match node.parent {
            Some(parent) => children.entry(parent).or_default().push(i),
            None => roots.push(i),
        }
        let mut fields = json!({"name": node.name, "matrix": node.local.as_flattened()});
        if let Some((m, mesh)) = node.mesh.and_then(|m| Some((m, scene.meshes.get(m)?))).filter(|(_, mesh)| mesh.face_count() > 0) {
            let next = meshes.len();
            let at = *places.entry((m, &node.slots)).or_insert(next);
            if at == next {
                meshes.push(write_mesh(mesh, &node.slots, &mut chunk)?);
            }
            fields["mesh"] = json!(at);
        }
        nodes.push(fields);
    }
    for (parent, list) in children {
        if let Some(node) = nodes.get_mut(parent) {
            node["children"] = json!(list);
        }
    }
    let mut document = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": roots}],
        "nodes": nodes,
        "meshes": meshes,
        "accessors": chunk.accessors,
        "bufferViews": chunk.views,
        "buffers": [{"byteLength": chunk.bin.len()}],
    });
    // A list with nothing in it may not be written.
    if !scene.materials.is_empty() {
        document["materials"] = scene.materials.iter().map(write_material).collect();
    }
    container(document.to_string().as_bytes(), &chunk.bin)
}

/// A mesh with a part for each material slot its faces name.
fn write_mesh(mesh: &Mesh, slots: &[Option<usize>], chunk: &mut Chunk) -> Result<Value> {
    let normals = mesh.shown_normals();
    // The vertices of each slot: corners at one point with one normal are one.
    let mut parts: BTreeMap<u32, (Vec<usize>, Vec<[u32; 3]>)> = BTreeMap::new();
    let mut known: HashMap<(u32, u32, Option<[u32; 3]>), u32> = HashMap::new();
    for (f, face) in mesh.faces().enumerate() {
        let slot = mesh.slot(f);
        let (corners, triangles) = parts.entry(slot).or_default();
        let mut place = |corner: usize| {
            let normal = normals.get(corner).map(|n| n.map(|v| (v as f32 + 0.0).to_bits()));
            let next = corners.len() as u32;
            *known.entry((slot, mesh.corners.get(corner).copied().unwrap_or(0), normal)).or_insert_with(|| {
                corners.push(corner);
                next
            })
        };
        triangles.extend(split_face(mesh, &face).into_iter().map(|t| t.map(|k| place(face.start + k))));
    }
    let mut primitives = Vec::new();
    for (slot, (corners, triangles)) in &parts {
        let single = |v: &[f64; 3]| v.map(|x| x as f32);
        let points: Vec<[f32; 3]> = corners.iter().filter_map(|&c| mesh.points.get(*mesh.corners.get(c)? as usize)).map(single).collect();
        let normals: Vec<[f32; 3]> = corners.iter().filter_map(|&c| normals.get(c)).map(single).collect();
        let mut attributes = Fields::new();
        for (name, values) in [("POSITION", points), ("NORMAL", normals)] {
            let view = chunk.vec3s(&values)?;
            let mut fields = json!({"bufferView": view, "componentType": FLOAT, "count": values.len(), "type": "VEC3"});
            // The format asks for the range of the points.
            let start = ([f32::MAX; 3], [f32::MIN; 3]);
            let (low, high) = values.iter().fold(start, |(low, high), v| ([0, 1, 2].map(|k| low[k].min(v[k])), [0, 1, 2].map(|k| high[k].max(v[k]))));
            (fields["min"], fields["max"]) = (json!(low), json!(high));
            attributes.insert(name.into(), json!(chunk.accessor(fields)));
        }
        let view = chunk.view(triangles.iter().flatten().map(|i| i.to_le_bytes()), ELEMENT_ARRAY_BUFFER)?;
        let indices = chunk.accessor(json!({"bufferView": view, "componentType": UNSIGNED_INT, "count": triangles.len() * 3, "type": "SCALAR"}));
        let mut part = json!({"attributes": attributes, "indices": indices});
        if let Some(material) = slots.get(*slot as usize).copied().flatten() {
            part["material"] = json!(material);
        }
        primitives.push(part);
    }
    if primitives.is_empty() {
        return Err(IoError::Empty);
    }
    Ok(json!({"name": mesh.name, "primitives": primitives}))
}

/// A face's triangles, as places among its corners.
fn split_face(mesh: &Mesh, face: &Range<usize>) -> Vec<[usize; 3]> {
    let count = face.len();
    if count > 3 {
        let corners: Vec<Vec3> = mesh.face_points(face.clone()).map(|[x, y, z]| Vec3::new(x, y, z)).collect();
        if let Some(triangles) = crate::polygon::beyond_a_fan(&corners) {
            return triangles.into_iter().filter(|t| t.iter().all(|&k| k < count)).collect();
        }
    }
    (2..count).map(|k| [0, k - 1, k]).collect()
}

fn write_material(m: &Material) -> Value {
    let [r, g, b] = m.color;
    let mut out = json!({
        "name": m.name,
        "pbrMetallicRoughness": {"baseColorFactor": [r, g, b, m.opacity], "metallicFactor": m.metallic, "roughnessFactor": m.roughness},
    });
    if m.opacity < 1.0 {
        out["alphaMode"] = json!("BLEND");
    }
    out
}
