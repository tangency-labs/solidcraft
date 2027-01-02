//! glTF 2.0 import (`.glb`, `.gltf` with its `.bin` files next to it or embedded as `data:`
//! URIs): triangle meshes become mesh bodies, the node tree a component plan (#1505).
//!
//! The `gltf` crate reads the JSON document and checks its references; the GLB container and
//! every buffer, view and accessor are read here, with each length checked against the bytes
//! that are really there. The file is untrusted: sizes, counts, nesting and the nodes visited
//! are capped, and anything wrong is an error or a warning, never a panic.
//!
//! Geometry: glTF is in metres with Y up. Coordinates are scaled to millimetres here; turning
//! Y up into Z up is the caller's (the import component's placement, as for STEP). A node's
//! placement becomes an occurrence when it can be one (the rigid part of its transform); what
//! is left (scale, shear, a mirror) is baked into the node's meshes, so the hierarchy is kept
//! even under a scaled parent. A node that places the same mesh (and the same subtree) the
//! same way as an earlier one is another occurrence of that node's component.
//!
//! Materials: one body per mesh and material; the material's base colour (linear in glTF,
//! sRGB here), alpha (blended materials only) and metallic/roughness factors give the body's
//! look. Textures are not read.

use solidcraft_geom::prelude::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use cad_values::Vec3;
use gltf::accessor::{DataType, Dimensions};
use gltf::mesh::Mode;
use serde::de;
use solidcraft_doc::appearance::Look;
use solidcraft_doc::{Mat, MeshData, mat_mul};

use crate::{IoError, MeshFeature, Result};

/// Most bytes of external and embedded buffers read for one file.
const MAX_BUFFER_BYTES: usize = 1 << 30;
/// Most bytes allocated across zero-initialized sparse accessors (those without a base bufferView).
const MAX_SPARSE_ZERO_BYTES: usize = 64 << 20;
/// Most vertices and triangles, over all bodies.
const MAX_VERTICES: usize = 20_000_000;
const MAX_TRIANGLES: usize = 20_000_000;
/// Most node placements followed (a node tree that shares or loops is cut off here).
const MAX_PLACEMENTS: usize = 100_000;
/// JSON holds descriptions and references, not the binary vertex arrays. Allow
/// up to one placement-sized collection, and 64 values per allowed placement
/// across the document, including nested collections and their contents.
const MAX_JSON_ITEMS: usize = MAX_PLACEMENTS;
const MAX_JSON_VALUES: usize = 64 * MAX_PLACEMENTS;
/// A key examines up to nine levels, counting both nodes and child references.
/// Bound that work separately from the placements actually created.
const MAX_KEY_WORK: usize = 18 * MAX_PLACEMENTS;
/// Deepest nesting kept as components; deeper nodes are baked into their parent's.
const MAX_COMPONENT_DEPTH: usize = 32;
/// Deepest nesting followed at all.
const MAX_DEPTH: usize = 64;
/// Most components one file makes.
const MAX_COMPONENTS: usize = 5_000;
/// Millimetres in a metre.
const MM: f64 = 1000.0;

/// Is this a glTF file (`.glb`, `.gltf`, any case)?
pub fn is_gltf_path(path: &str) -> bool {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("glb") || e.eq_ignore_ascii_case("gltf"))
}

/// A placement of a component of the plan in another (`parent`, or the import's own component
/// when `None`), by a rigid transform in millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanPlace {
    pub slot: usize,
    pub parent: Option<usize>,
    pub transform: Mat,
    /// The occurrence's own name (a KiCad footprint's reference, such as `R33`); `None`: the
    /// component's name and a number, as any occurrence.
    pub name: Option<String>,
}

/// How a glTF file's nodes become components below the import's own: `slots` are the
/// components (by name), `places` their placements (the first one makes the component, later
/// ones are more occurrences of it), and `bodies` the component each mesh body goes into
/// (`None`: the import's own). Each body's coordinates are already in its component's frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshPlan {
    pub slots: Vec<String>,
    pub places: Vec<PlanPlace>,
    pub bodies: Vec<Option<usize>>,
}

/// A glTF file read for import.
pub struct GltfImport {
    /// The MeshImport feature: one mesh body per glTF mesh and material.
    pub feature: MeshFeature,
    /// Where the bodies go.
    pub plan: MeshPlan,
    /// Each body's look from its material (`None`: no material).
    pub looks: Vec<Option<Look>>,
}

impl GltfImport {
    /// Build every body where its component's first placement puts it, in the import's own
    /// frame, and drop the components.
    pub fn flatten(&mut self) {
        if self.plan.places.is_empty() {
            return;
        }
        let mut world: Vec<Option<Mat>> = vec![None; self.plan.slots.len()];
        for p in &self.plan.places {
            let parent = match p.parent {
                None => Some(solidcraft_doc::IDENTITY),
                Some(q) => world.get(q).copied().flatten(),
            };
            if let (Some(parent), Some(slot @ None)) = (parent, world.get_mut(p.slot)) {
                *slot = Some(mat_mul(&parent, &p.transform));
            }
        }
        if let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &mut self.feature.kind {
            for (m, slot) in meshes.iter_mut().zip(&self.plan.bodies) {
                let Some(frame) = slot.and_then(|s| world.get(s).copied().flatten()) else { continue };
                // Placements are rigid, so shading normals turn with the rotation alone.
                if !m.corner_normals.is_empty() {
                    m.corner_normals = m
                        .corner_normals
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .flat_map(|n| {
                            let v = solidcraft_doc::apply_vector(&frame, Vec3::new(n[0], n[1], n[2]));
                            [v.x, v.y, v.z]
                        })
                        .collect();
                }
                m.positions = m
                    .positions
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .flat_map(|p| {
                        let q = solidcraft_doc::apply_point(&frame, Vec3::new(p[0], p[1], p[2]));
                        [q.x, q.y, q.z]
                    })
                    .collect();
            }
        }
        self.plan = MeshPlan::default();
    }
}

/// Reads an external file the glTF names (`uri`, relative to the glTF file's folder, already
/// percent-decoded and checked to stay in that folder).
pub type Loader<'a> = &'a mut dyn FnMut(&str) -> std::result::Result<Vec<u8>, String>;

/// Read a `.glb` or `.gltf` file (`file` names it; its stem names the meshes when nothing in the
/// file does). External buffers are read through `load`. The file may be as large as the limit for
/// STEP and import files ([`crate::limits`], #17446).
pub fn read_gltf(bytes: &[u8], file: &str, load: Loader<'_>) -> Result<GltfImport> {
    crate::limits::check(crate::limits::Kind::Step, bytes.len() as u64).map_err(|e| IoError::Invalid(format!("glTF {e}")))?;
    let (json, blob) = if bytes.starts_with(b"glTF") { split_glb(bytes)? } else { (bytes, None) };
    let (doc, instancing) = parse_document_with_extensions(json)?;
    let stem = std::path::Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Mesh".into());
    let mut reader = Reader {
        doc: &doc,
        instancing,
        buffers: Buffers { blob, data: HashMap::new(), total: 0, load },
        meshes: Vec::new(),
        looks: Vec::new(),
        plan: MeshPlan::default(),
        keys: HashMap::new(),
        has_mesh: HashMap::new(),
        open: Vec::new(),
        slot_meshes: Vec::new(),
        placements: 0,
        key_work: 0,
        vertices: 0,
        triangles: 0,
        sparse_zero_bytes: 0,
        skipped: Vec::new(),
        non_triangles: 0,
        degenerate: 0,
        stray_indices: 0,
        cut_off: false,
        stem: stem.clone(),
    };
    let roots = scene_roots(&doc);
    if roots.is_empty() {
        return Err(IoError::Invalid("glTF has no nodes to import".into()));
    }
    // One root node is the import's own component (its placement baked in); several are
    // components in it.
    let units = scale(MM);
    if let [root] = roots.as_slice() {
        let m = reader.node(*root).map(|n| mat_mul(&units, &node_matrix(&n))).unwrap_or(units);
        reader.walk_flat(*root, None, &m, 0)?;
    } else {
        for r in &roots {
            reader.walk(*r, None, &units, 0)?;
        }
    }
    if reader.meshes.is_empty() {
        let why = reader.skipped.first().map(|s| format!(": {s}")).unwrap_or_default();
        return Err(IoError::Invalid(format!("glTF has no triangle meshes{why}")));
    }
    let mut warnings = Vec::new();
    if !reader.skipped.is_empty() {
        let n = reader.skipped.len();
        let first = reader.skipped.first().cloned().unwrap_or_default();
        warnings.push(if n == 1 { format!("left out: {first}") } else { format!("{n} parts left out (first: {first})") });
    }
    if reader.non_triangles > 0 {
        warnings.push(format!("{} point or line primitive(s) were left out: only triangles are imported", reader.non_triangles));
    }
    if reader.degenerate > 0 {
        warnings.push(format!("{} triangle(s) with a repeated corner were left out", reader.degenerate));
    }
    if reader.stray_indices > 0 {
        warnings.push(format!("{} index(es) after the last whole triangle were left out", reader.stray_indices));
    }
    if reader.cut_off {
        warnings.push(format!("the node tree is too large or too deep: only the first {MAX_PLACEMENTS} placements were read"));
    }
    if doc.textures().len() > 0 {
        warnings.push("textures are not imported: bodies take their materials' base colours".into());
    }
    if doc.skins().len() > 0 || doc.animations().len() > 0 {
        warnings.push("skins and animations are not imported: meshes are placed in their rest pose".into());
    }
    let name = match reader.meshes.as_slice() {
        [only] if !only.name.trim().is_empty() => only.name.clone(),
        _ => stem,
    };
    let file_name = std::path::Path::new(file).file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let body_names = reader.meshes.iter().map(|m| m.name.clone()).collect();
    Ok(GltfImport {
        feature: MeshFeature { name, body_names, kind: solidcraft_doc::FeatureKind::MeshImport { file: file_name, meshes: reader.meshes }, warnings },
        plan: reader.plan,
        looks: reader.looks,
    })
}

/// The JSON and binary chunks of a GLB container.
fn split_glb(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>)> {
    let bad = |m: &str| IoError::Invalid(format!("GLB: {m}"));
    let u32_at = |at: usize| bytes.get(at..at + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
    let version = u32_at(4).ok_or_else(|| bad("truncated header"))?;
    if version != 2 {
        return Err(bad(&format!("version {version} is not glTF 2.0")));
    }
    let length = u32_at(8).ok_or_else(|| bad("truncated header"))? as usize;
    if length > bytes.len() {
        return Err(bad(&format!("truncated: the header says {length} bytes, the file has {}", bytes.len())));
    }
    let mut at = 12usize;
    let (mut json, mut bin) = (None, None);
    while at + 8 <= length {
        let (Some(len), Some(kind)) = (u32_at(at), u32_at(at + 4)) else { break };
        let start = at + 8;
        let end = start.checked_add(len as usize).filter(|e| *e <= length).ok_or_else(|| bad("a chunk runs past the end of the file"))?;
        let data = bytes.get(start..end).ok_or_else(|| bad("a chunk runs past the end of the file"))?;
        match kind {
            0x4E4F_534A if json.is_none() => json = Some(data),
            0x004E_4942 if json.is_some() && bin.is_none() => bin = Some(data),
            0x4E4F_534A | 0x004E_4942 => return Err(bad("chunks out of order")),
            // Chunks of unknown types are skipped, as the specification asks.
            _ => {}
        }
        at = end;
    }
    Ok((json.ok_or_else(|| bad("no JSON chunk"))?, bin))
}

/// Required extensions that only change how a file looks (textures, material models): the
/// geometry reads without them.
const LOOK_EXTENSIONS: [&str; 5] = ["KHR_texture_transform", "KHR_texture_basisu", "EXT_texture_webp", "MSFT_texture_dds", "KHR_materials_unlit"];

/// Count JSON values and collection entries before the typed decoder allocates
/// its records. Inspect token boundaries without converting numbers: unknown
/// properties and extras may contain valid JSON numbers outside the f64 range.
fn check_json_budget(json: &[u8], max_items: usize, mut max_values: usize) -> std::result::Result<(), serde_json::Error> {
    let mut bytes = json.iter().copied().peekable();
    let mut containers = Vec::<usize>::new();
    while let Some(byte) = bytes.next() {
        let opens_collection = match byte {
            b' ' | b'\t' | b'\r' | b'\n' | b',' | b':' => continue,
            b'}' | b']' => {
                containers.pop();
                continue;
            }
            b'{' | b'[' => true,
            b'"' => {
                // Ignore punctuation inside strings, including escaped quotes.
                while let Some(ch) = bytes.next() {
                    match ch {
                        b'\\' => {
                            bytes.next();
                        }
                        b'"' => break,
                        _ => {}
                    }
                }
                while bytes.next_if(|ch| ch.is_ascii_whitespace()).is_some() {}
                // Object keys are counted by their values, not as extra values.
                if bytes.peek() == Some(&b':') {
                    continue;
                }
                false
            }
            _ => {
                // A number or literal occupies one value, regardless of its length.
                while bytes.next_if(|ch| !ch.is_ascii_whitespace() && !matches!(ch, b',' | b':' | b'{' | b'}' | b'[' | b']' | b'"')).is_some() {}
                false
            }
        };
        max_values = max_values.checked_sub(1).ok_or_else(|| <serde_json::Error as de::Error>::custom("glTF JSON value budget exceeded"))?;
        if let Some(count) = containers.last_mut() {
            *count += 1;
            if *count > max_items {
                return Err(<serde_json::Error as de::Error>::custom("glTF JSON collection limit exceeded"));
            }
        }
        if opens_collection {
            containers.push(0);
        }
    }
    // Let Serde check the syntax (including trailing data) without materializing
    // the document or converting numbers in values the typed decoder can skip.
    serde_json::from_slice::<de::IgnoredAny>(json).map(|_| ())
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct NodeInstancing {
    translation: Option<usize>,
    rotation: Option<usize>,
    /// Read from `root.accessors[r_idx].normalized` field in `parse_document_with_extensions`
    /// so `place_instanced_meshes` does not call `.normalized()`.
    rotation_normalized: bool,
    scale: Option<usize>,
    /// Every attribute accessor index in `EXT_mesh_gpu_instancing.attributes` (including custom
    /// attributes), in deterministic order, to validate equal `count()` across all.
    all_accessors: Vec<usize>,
}

#[derive(serde::Deserialize)]
struct RawDocExtensions {
    #[serde(default)]
    nodes: Vec<RawNodeExtensions>,
}

#[derive(serde::Deserialize)]
struct RawNodeExtensions {
    #[serde(default)]
    extensions: Option<RawNodeExtMap>,
}

#[derive(serde::Deserialize)]
struct RawNodeExtMap {
    #[serde(rename = "EXT_mesh_gpu_instancing", default)]
    gpu_instancing: Option<RawGpuInstancing>,
}

#[derive(serde::Deserialize)]
struct RawGpuInstancing {
    #[serde(default)]
    attributes: std::collections::BTreeMap<String, usize>,
}

#[cfg(test)]
fn parse_document(json: &[u8]) -> Result<gltf::Document> {
    parse_document_with_extensions(json).map(|(doc, _)| doc)
}

/// The checked glTF document and any parsed per-node `EXT_mesh_gpu_instancing` attributes.
fn parse_document_with_extensions(json: &[u8]) -> Result<(gltf::Document, HashMap<usize, NodeInstancing>)> {
    check_json_budget(json, MAX_JSON_ITEMS, MAX_JSON_VALUES).map_err(|e| IoError::Invalid(format!("not a glTF file: {e}")))?;
    let parsed = solidcraft_kernel::guard("glTF", || {
        let mut root: gltf::json::Root = match gltf::json::deserialize::from_slice(json) {
            Ok(r) => r,
            Err(e) => return Ok(Err(format!("not a glTF file: {e}"))),
        };
        if let Some(asset) = root.asset.version.split('.').next().filter(|major| *major != "2") {
            return Ok(Err(format!("glTF version {asset} (only 2.x is read)")));
        }
        let geometry: Vec<String> = root
            .extensions_required
            .iter()
            .filter(|e| {
                !LOOK_EXTENSIONS.contains(&e.as_str())
                    && !e.starts_with("KHR_materials_")
                    && e.as_str() != "KHR_mesh_quantization"
                    && e.as_str() != "EXT_mesh_gpu_instancing"
            })
            .cloned()
            .collect();
        if !geometry.is_empty() {
            let hint = if geometry.iter().any(|e| e.contains("draco") || e.contains("meshopt")) {
                " (compressed meshes: save the file uncompressed)"
            } else {
                ""
            };
            return Ok(Err(format!("the file needs glTF extensions that aren't supported: {}{hint}", geometry.join(", "))));
        }
        // The ones left only change looks (or are the quantized/instancing attributes read below).
        root.extensions_required.clear();
        let raw_ext: RawDocExtensions = match serde_json::from_slice(json) {
            Ok(r) => r,
            Err(e) => return Ok(Err(format!("invalid glTF: EXT_mesh_gpu_instancing: {e}"))),
        };
        let accessors = root.accessors.len();
        let mut instancing = HashMap::new();
        for (i, node_ext) in raw_ext.nodes.into_iter().enumerate() {
            let Some(gpu) = node_ext.extensions.and_then(|e| e.gpu_instancing) else { continue };
            for (attr_name, &idx) in &gpu.attributes {
                if idx >= accessors {
                    return Ok(Err(format!(
                        "invalid glTF: node {i}: EXT_mesh_gpu_instancing attribute `{attr_name}` names accessor {idx}, but the file has {accessors}"
                    )));
                }
            }
            let translation = gpu.attributes.get("TRANSLATION").copied();
            let rotation = gpu.attributes.get("ROTATION").copied();
            let rotation_normalized = rotation.and_then(|idx| root.accessors.get(idx)).is_some_and(|a| a.normalized);
            let scale = gpu.attributes.get("SCALE").copied();
            let all_accessors = gpu.attributes.into_values().collect();
            instancing.insert(i, NodeInstancing { translation, rotation, rotation_normalized, scale, all_accessors });
        }
        // gltf-json's primitive check reads the POSITION accessor without a bounds check, so one
        // naming an accessor the file lacks panics inside it. The guard catches that on the
        // desktop, but in the browser a panic aborts the app: refuse such a file before (#469).
        let positions = gltf::json::validation::Checked::Valid(gltf::json::mesh::Semantic::Positions);
        for (m, mesh) in root.meshes.iter().enumerate() {
            for (p, primitive) in mesh.primitives.iter().enumerate() {
                if let Some(a) = primitive.attributes.get(&positions).filter(|a| a.value() >= accessors) {
                    return Ok(Err(format!(
                        "invalid glTF: mesh {m}, primitive {p}: POSITION names accessor {}, but the file has {accessors}",
                        a.value()
                    )));
                }
            }
        }
        Ok(gltf::Document::from_json(root).map(|doc| (doc, instancing)).map_err(|e| format!("invalid glTF: {e}")))
    });
    match parsed {
        Ok(Ok(doc)) => Ok(doc),
        Ok(Err(e)) => Err(IoError::Invalid(e)),
        Err(e) => Err(IoError::Invalid(format!("glTF could not be read: {e}"))),
    }
}

/// The nodes to import: the default scene's (else the first scene's), else every node that is
/// no other's child.
fn scene_roots(doc: &gltf::Document) -> Vec<usize> {
    if let Some(scene) = doc.default_scene().or_else(|| doc.scenes().next()) {
        return scene.nodes().map(|n| n.index()).collect();
    }
    let mut child = vec![false; doc.nodes().len()];
    for n in doc.nodes() {
        for c in n.children() {
            if let Some(x) = child.get_mut(c.index()) {
                *x = true;
            }
        }
    }
    child.iter().enumerate().filter(|(_, c)| !**c).map(|(i, _)| i).collect()
}

/// The file's buffers, read when first needed.
struct Buffers<'a, 'l> {
    blob: Option<&'a [u8]>,
    data: HashMap<usize, std::result::Result<Vec<u8>, String>>,
    total: usize,
    load: Loader<'l>,
}

impl Buffers<'_, '_> {
    fn get(&mut self, buffer: &gltf::Buffer<'_>) -> std::result::Result<&[u8], String> {
        let index = buffer.index();
        if let gltf::buffer::Source::Bin = buffer.source() {
            let blob = self.blob.ok_or("the file has no binary chunk for its buffer")?;
            if blob.len() < buffer.length() {
                return Err(format!("the binary chunk is shorter ({} bytes) than its buffer says ({})", blob.len(), buffer.length()));
            }
            return Ok(blob);
        }
        if !self.data.contains_key(&index) {
            let r = self.read(buffer);
            if let Ok(d) = &r {
                self.total = self.total.saturating_add(d.len());
            }
            self.data.insert(index, r);
        }
        match self.data.get(&index) {
            Some(Ok(d)) => Ok(d.as_slice()),
            Some(Err(e)) => Err(e.clone()),
            None => Err("buffer".into()),
        }
    }

    fn ensure(&mut self, buffer: &gltf::Buffer<'_>) -> std::result::Result<(), String> {
        self.get(buffer).map(|_| ())
    }

    fn get_loaded(&self, buffer: &gltf::Buffer<'_>) -> std::result::Result<&[u8], String> {
        if let gltf::buffer::Source::Bin = buffer.source() {
            let blob = self.blob.ok_or("the file has no binary chunk for its buffer")?;
            if blob.len() < buffer.length() {
                return Err(format!("the binary chunk is shorter ({} bytes) than its buffer says ({})", blob.len(), buffer.length()));
            }
            return Ok(blob);
        }
        match self.data.get(&buffer.index()) {
            Some(Ok(d)) => Ok(d.as_slice()),
            Some(Err(e)) => Err(e.clone()),
            None => Err("buffer".into()),
        }
    }

    fn read(&mut self, buffer: &gltf::Buffer<'_>) -> std::result::Result<Vec<u8>, String> {
        let gltf::buffer::Source::Uri(uri) = buffer.source() else { return Err("buffer".into()) };
        if buffer.length() > MAX_BUFFER_BYTES.saturating_sub(self.total) {
            return Err(format!("buffers larger than {} MB in all", MAX_BUFFER_BYTES >> 20));
        }
        let data = if let Some(rest) = uri.strip_prefix("data:") {
            let (_, payload) = rest.split_once(";base64,").ok_or("an embedded buffer that isn't base64")?;
            base64(payload).ok_or("an embedded buffer with bad base64")?
        } else {
            let path = relative_path(uri)?;
            let data = (self.load)(&path).map_err(|e| format!("buffer file `{path}`: {e}"))?;
            if data.len() > MAX_BUFFER_BYTES.saturating_sub(self.total) {
                return Err(format!("buffers larger than {} MB in all", MAX_BUFFER_BYTES >> 20));
            }
            data
        };
        if data.len() < buffer.length() {
            return Err(format!("buffer `{}` is shorter ({} bytes) than the file says ({})", short(uri), data.len(), buffer.length()));
        }
        Ok(data)
    }
}

/// A URI for messages: an embedded buffer by its kind only.
fn short(uri: &str) -> String {
    if uri.starts_with("data:") { "(embedded)".into() } else { uri.chars().take(80).collect() }
}

/// A buffer's URI as a path relative to the glTF file, percent-decoded. Absolute paths, other
/// schemes and paths leaving the file's folder are refused.
fn relative_path(uri: &str) -> std::result::Result<String, String> {
    let mut bytes = Vec::with_capacity(uri.len());
    let raw = uri.as_bytes();
    let mut i = 0;
    while let Some(&b) = raw.get(i) {
        let hex = |k: usize| raw.get(k).and_then(|c| (*c as char).to_digit(16));
        match (b, hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                bytes.push((h * 16 + l) as u8);
                i += 3;
            }
            _ => {
                bytes.push(b);
                i += 1;
            }
        }
    }
    let path = String::from_utf8_lossy(&bytes).replace('\\', "/");
    let outside = path.starts_with('/') || path.contains(':') || path.split('/').any(|p| p == "..");
    if path.trim().is_empty() || outside {
        return Err(format!("buffer `{}` is not a file next to the glTF file", short(uri)));
    }
    Ok(path)
}

/// Standard base64 (padding optional).
fn base64(s: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let s = s.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    for chunk in s.chunks(4) {
        let mut n = 0u32;
        for (k, c) in chunk.iter().enumerate() {
            n |= u32::from(value(*c)?) << (18 - 6 * k);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        match chunk.len() {
            4 => out.extend_from_slice(&bytes),
            3 => out.extend_from_slice(&bytes[..2]),
            2 => out.push(bytes[0]),
            _ => return None,
        }
    }
    Some(out)
}

/// Uniform scale.
fn scale(s: f64) -> Mat {
    [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0], [0.0, 0.0, 0.0, 1.0]]
}

/// Translation, quaternion rotation `(x, y, z, w)`, and scale as a column-major 4×4 matrix.
fn trs_matrix(t: [f64; 3], r: [f64; 4], s: [f64; 3]) -> Mat {
    let [mut x, mut y, mut z, mut w] = r;
    let n = (x * x + y * y + z * z + w * w).sqrt();
    if n.is_finite() && n > 1e-12 {
        (x, y, z, w) = (x / n, y / n, z / n, w / n);
    } else {
        (x, y, z, w) = (0.0, 0.0, 0.0, 1.0);
    }
    let [sx, sy, sz] = s;
    let rot = [
        [1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w)],
        [2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w)],
        [2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y)],
    ];
    let col = |c: usize, k: f64| {
        let r = rot.get(c).copied().unwrap_or([0.0; 3]);
        [r[0] * k, r[1] * k, r[2] * k, 0.0]
    };
    [col(0, sx), col(1, sy), col(2, sz), [t[0], t[1], t[2], 1.0]]
}

/// A node's transform (in the file's units).
fn node_matrix(node: &gltf::Node<'_>) -> Mat {
    match node.transform() {
        gltf::scene::Transform::Matrix { matrix } => matrix.map(|c| c.map(f64::from)),
        gltf::scene::Transform::Decomposed { translation: t, rotation: r, scale: s } => {
            trs_matrix(t.map(f64::from), r.map(f64::from), s.map(f64::from))
        }
    }
}

/// `m` as a rigid placement and what is left: `m = place · rest`, `rest` without translation.
/// `None` when `m` is not finite or its translation is out of range.
fn split_rigid(m: &Mat) -> Option<(Mat, Mat)> {
    if !m.iter().flatten().all(|v| v.is_finite()) || m[3][..3].iter().any(|v| v.abs() > 1e9) {
        return None;
    }
    let col = |i: usize| Vec3::new(m[i][0], m[i][1], m[i][2]);
    let frame = (|| {
        let x = col(0).normalized()?;
        let y = (col(1) - x * col(1).dot(x)).normalized()?;
        Some((x, y, x.cross(y)))
    })();
    let (x, y, z) = frame.unwrap_or((Vec3::X, Vec3::Y, Vec3::Z));
    let place = [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [m[3][0], m[3][1], m[3][2], 1.0]];
    // The inverse of a rotation is its transpose; the translation goes with the placement.
    let inverse_rotation = [[x.x, y.x, z.x, 0.0], [x.y, y.y, z.y, 0.0], [x.z, y.z, z.z, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let mut linear = *m;
    linear[3] = [0.0, 0.0, 0.0, 1.0];
    Some((place, mat_mul(&inverse_rotation, &linear)))
}

fn hash_mat(m: &Mat, h: &mut impl Hasher) {
    for v in m.iter().flatten() {
        // Equal to within rounding is equal.
        ((v * 1e6).round() as i64).hash(h);
    }
}

fn det3(m: &Mat) -> f64 {
    let a = |r: usize, c: usize| m[c][r];
    a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0))
}

fn transform_normal(nm: &cad_geom::affine::Matrix, n: Vec3) -> Option<Vec3> {
    let raw = cad_geom::affine::apply_point(nm, [n.x, n.y, n.z]);
    let (_, unit) = cad_geom::vector::length_and_unit(raw)?;
    Some(Vec3::new(unit[0], unit[1], unit[2]))
}

fn triangle_face_normal(positions: &[Vec3], t: [u32; 3]) -> Vec3 {
    let (Some(&a), Some(&b), Some(&c)) = (positions.get(t[0] as usize), positions.get(t[1] as usize), positions.get(t[2] as usize)) else {
        return Vec3::Z;
    };
    cad_geom::retained_triangle::triangle_unit_normal([a, b, c]).unwrap_or(Vec3::Z)
}

struct PrimitiveMesh {
    positions: Vec<Vec3>,
    tris: Vec<[u32; 3]>,
    /// Per-vertex normals (1:1 with `positions`), when the primitive supplies a valid `NORMAL` attribute.
    normals: Option<Vec<Vec3>>,
}

struct MaterialGroup {
    material: Option<usize>,
    positions: Vec<Vec3>,
    tris: Vec<[u32; 3]>,
    corner_normals: Vec<[Vec3; 3]>,
}

fn clean_name(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(128).collect()
}

/// Refuse a key that cannot be completed within the aggregate traversal budget.
/// A truncated key could make unrelated components appear identical.
fn charge_key_work(work: &mut usize) -> Result<()> {
    *work = work.checked_add(1).filter(|n| *n <= MAX_KEY_WORK).ok_or_else(|| IoError::Invalid("glTF component key work limit exceeded".into()))?;
    Ok(())
}

struct Reader<'d, 'a, 'l> {
    doc: &'d gltf::Document,
    instancing: HashMap<usize, NodeInstancing>,
    buffers: Buffers<'a, 'l>,
    meshes: Vec<MeshData>,
    looks: Vec<Option<Look>>,
    plan: MeshPlan,
    /// Instance keys of the components made, to their slots.
    keys: HashMap<u64, usize>,
    has_mesh: HashMap<usize, bool>,
    /// Each component's mesh's name.
    slot_meshes: Vec<Option<String>>,
    /// The components being filled (the current node's ancestors).
    open: Vec<usize>,
    placements: usize,
    key_work: usize,
    vertices: usize,
    triangles: usize,
    sparse_zero_bytes: usize,
    /// What was left out, and why.
    skipped: Vec<String>,
    /// Primitives that are points or lines, degenerate triangles, and indices after the last
    /// whole triangle: all left out, and counted so the import says so.
    non_triangles: usize,
    degenerate: usize,
    stray_indices: usize,
    cut_off: bool,
    stem: String,
}

impl<'d> Reader<'d, '_, '_> {
    fn node(&self, index: usize) -> Option<gltf::Node<'d>> {
        self.doc.nodes().nth(index)
    }

    /// Does the subtree of node `index` hold a mesh? (Loops count as no.)
    fn subtree_has_mesh(&mut self, index: usize, depth: usize) -> bool {
        if let Some(&known) = self.has_mesh.get(&index) {
            return known;
        }
        if depth > MAX_DEPTH {
            return false;
        }
        // In progress: a loop back here adds nothing.
        self.has_mesh.insert(index, false);
        let Some(node) = self.node(index) else { return false };
        let children: Vec<usize> = node.children().map(|c| c.index()).collect();
        let mut any = node.mesh().is_some();
        for c in children {
            any |= self.subtree_has_mesh(c, depth + 1);
        }
        self.has_mesh.insert(index, any);
        any
    }

    fn budget(&mut self, depth: usize) -> bool {
        self.placements += 1;
        if self.placements > MAX_PLACEMENTS || depth > MAX_DEPTH {
            self.cut_off = true;
            return false;
        }
        true
    }

    /// Node `index` under component `parent` (`None`: the import's own), whose frame sees the
    /// node's parent through `outer` (the parent's leftover scale, with the units).
    fn walk(&mut self, index: usize, parent: Option<usize>, outer: &Mat, depth: usize) -> Result<()> {
        if !self.subtree_has_mesh(index, 0) || !self.budget(depth) {
            return Ok(());
        }
        let Some(node) = self.node(index) else { return Ok(()) };
        let local = mat_mul(outer, &node_matrix(&node));
        let split = split_rigid(&local);
        let Some((place, rest)) = split.filter(|_| depth < MAX_COMPONENT_DEPTH && self.plan.slots.len() < MAX_COMPONENTS) else {
            // No component of its own: built where its parent is.
            return self.walk_flat(index, parent, &local, depth);
        };
        let key = self.key(index, &rest, 0)?;
        if let Some(&slot) = self.keys.get(&key) {
            if self.open.contains(&slot) {
                // A node inside itself (the file's tree loops): not followed.
                self.cut_off = true;
                return Ok(());
            }
            // The same mesh and subtree placed again: another occurrence. Placed by nodes of
            // other names, it goes by its mesh's.
            let name = node.name().map(clean_name).unwrap_or_default();
            if let (Some(own), Some(Some(mesh))) = (self.plan.slots.get_mut(slot), self.slot_meshes.get(slot))
                && *own != name
            {
                own.clone_from(mesh);
            }
            self.plan.places.push(PlanPlace { slot, parent, transform: place, name: None });
            return Ok(());
        }
        let slot = self.plan.slots.len();
        let name = node.name().map(clean_name).filter(|n| !n.is_empty());
        let name = name.or_else(|| node.mesh().and_then(|m| m.name().map(clean_name)).filter(|n| !n.is_empty()));
        self.plan.slots.push(name.unwrap_or_else(|| format!("Node {index}")));
        self.slot_meshes.push(node.mesh().and_then(|m| m.name().map(clean_name)).filter(|n| !n.is_empty()));
        self.plan.places.push(PlanPlace { slot, parent, transform: place, name: None });
        self.keys.insert(key, slot);
        self.open.push(slot);
        if let Some(ext) = self.instancing.get(&index).cloned() {
            self.place_instanced_meshes(index, Some(slot), &rest, depth + 1, &ext)?;
        } else {
            self.node_meshes(index, Some(slot), &rest)?;
        }
        let children: Vec<usize> = node.children().map(|c| c.index()).collect();
        for c in children {
            self.walk(c, Some(slot), &rest, depth + 1)?;
        }
        self.open.pop();
        Ok(())
    }

    /// Node `index` built in component `parent`, `local` being its whole placement there (scale
    /// and all): its meshes are baked with it.
    fn walk_flat(&mut self, index: usize, parent: Option<usize>, local: &Mat, depth: usize) -> Result<()> {
        if !self.subtree_has_mesh(index, 0) || !self.budget(depth) {
            return Ok(());
        }
        let Some(node) = self.node(index) else { return Ok(()) };
        if let Some(ext) = self.instancing.get(&index).cloned() {
            self.place_instanced_meshes(index, parent, local, depth + 1, &ext)?;
        } else {
            self.node_meshes(index, parent, local)?;
        }
        let children: Vec<usize> = node.children().map(|c| c.index()).collect();
        for c in children {
            if depth + 1 < MAX_COMPONENT_DEPTH && self.plan.slots.len() < MAX_COMPONENTS {
                self.walk(c, parent, local, depth + 1)?;
            } else {
                let Some(child) = self.node(c) else { continue };
                let m = mat_mul(local, &node_matrix(&child));
                self.walk_flat(c, parent, &m, depth + 1)?;
            }
        }
        Ok(())
    }

    /// What makes two placements the same component: the node's mesh, how it is baked, and the
    /// same children placed the same way below it.
    fn key(&mut self, index: usize, rest: &Mat, depth: usize) -> Result<u64> {
        charge_key_work(&mut self.key_work)?;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        0u8.hash(&mut h);
        let Some(node) = self.node(index) else { return Ok(0) };
        node.mesh().map(|m| m.index()).hash(&mut h);
        if let Some(ext) = self.instancing.get(&index) {
            1u8.hash(&mut h);
            (ext.translation, ext.rotation, ext.rotation_normalized, ext.scale).hash(&mut h);
        } else {
            0u8.hash(&mut h);
        }
        hash_mat(rest, &mut h);
        if depth < 8 {
            for child in node.children() {
                charge_key_work(&mut self.key_work)?;
                let c = child.index();
                if !self.subtree_has_mesh(c, 0) {
                    continue;
                }
                let local = mat_mul(rest, &node_matrix(&child));
                match split_rigid(&local) {
                    Some((place, child_rest)) => {
                        hash_mat(&place, &mut h);
                        self.key(c, &child_rest, depth + 1)?.hash(&mut h);
                    }
                    None => c.hash(&mut h),
                }
            }
        } else {
            // Too deep to compare: only the very same node is the same.
            index.hash(&mut h);
        }
        Ok(h.finish())
    }

    /// Place `EXT_mesh_gpu_instancing` instances of node `index`'s mesh under `parent` in `frame`.
    fn place_instanced_meshes(&mut self, index: usize, parent: Option<usize>, frame: &Mat, depth: usize, ext: &NodeInstancing) -> Result<()> {
        let Some(node) = self.node(index) else { return Ok(()) };
        let Some(mesh) = node.mesh() else { return Ok(()) };
        if depth > MAX_DEPTH {
            self.cut_off = true;
            return Ok(());
        }
        let mesh_index = mesh.index();
        let mesh_name_opt = mesh.name().map(clean_name).filter(|n| !n.is_empty());
        let node_name_opt = node.name().map(clean_name).filter(|n| !n.is_empty());
        let base = mesh_name_opt.clone().or_else(|| node_name_opt.clone()).unwrap_or_else(|| self.stem.clone());
        if !frame.iter().flatten().all(|v| v.is_finite()) || det3(frame).abs() < 1e-18 {
            self.skipped.push(format!("mesh `{base}` (its node scales it to nothing)"));
            return Ok(());
        }
        if ext.all_accessors.is_empty() {
            self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing has no attributes"));
            return Ok(());
        }
        let mut expected_count: Option<usize> = None;
        for &acc_idx in &ext.all_accessors {
            let Some(acc) = self.doc.accessors().nth(acc_idx) else {
                self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing accessor {acc_idx} is missing"));
                return Ok(());
            };
            match expected_count {
                None => expected_count = Some(acc.count()),
                Some(n) if acc.count() != n => {
                    self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing attribute counts do not match"));
                    return Ok(());
                }
                Some(_) => {}
            }
        }
        let count = expected_count.unwrap_or(0);
        if count == 0 {
            self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing has no instances"));
            return Ok(());
        }
        if let Some(t_idx) = ext.translation {
            let Some(acc) = self.doc.accessors().nth(t_idx) else {
                self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing TRANSLATION accessor {t_idx} is missing"));
                return Ok(());
            };
            if acc.dimensions() != Dimensions::Vec3 || acc.data_type() != DataType::F32 {
                self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing TRANSLATION must be VEC3 F32"));
                return Ok(());
            }
        }
        if let Some(s_idx) = ext.scale {
            let Some(acc) = self.doc.accessors().nth(s_idx) else {
                self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing SCALE accessor {s_idx} is missing"));
                return Ok(());
            };
            if acc.dimensions() != Dimensions::Vec3 || acc.data_type() != DataType::F32 {
                self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing SCALE must be VEC3 F32"));
                return Ok(());
            }
        }
        if let Some(r_idx) = ext.rotation {
            let Some(acc) = self.doc.accessors().nth(r_idx) else {
                self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing ROTATION accessor {r_idx} is missing"));
                return Ok(());
            };
            let ok_type =
                matches!(acc.data_type(), DataType::F32) || (matches!(acc.data_type(), DataType::I8 | DataType::I16) && ext.rotation_normalized);
            if acc.dimensions() != Dimensions::Vec4 || !ok_type {
                self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing ROTATION must be VEC4 F32 or normalized I8/I16"));
                return Ok(());
            }
        }
        let allowed = MAX_PLACEMENTS.saturating_sub(self.placements);
        if allowed == 0 {
            self.cut_off = true;
            return Ok(());
        }
        let take = count.min(allowed);
        let translations = match ext.translation.and_then(|idx| self.doc.accessors().nth(idx)) {
            Some(acc) => match self.accessor(&acc, Dimensions::Vec3, Some(take)) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing TRANSLATION: {e}"));
                    return Ok(());
                }
            },
            None => None,
        };
        let rotations = match ext.rotation.and_then(|idx| self.doc.accessors().nth(idx)) {
            Some(acc) => match self.accessor(&acc, Dimensions::Vec4, Some(take)) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing ROTATION: {e}"));
                    return Ok(());
                }
            },
            None => None,
        };
        let scales = match ext.scale.and_then(|idx| self.doc.accessors().nth(idx)) {
            Some(acc) => match self.accessor(&acc, Dimensions::Vec3, Some(take)) {
                Ok(v) => Some(v),
                Err(e) => {
                    self.skipped.push(format!("mesh `{base}`: EXT_mesh_gpu_instancing SCALE: {e}"));
                    return Ok(());
                }
            },
            None => None,
        };
        if count > allowed {
            self.cut_off = true;
        }
        let mut singular = 0usize;
        for k in 0..take {
            if !self.budget(depth) {
                break;
            }
            let t = translations.as_ref().and_then(|v| v.get(k * 3..k * 3 + 3)).map_or([0.0, 0.0, 0.0], |s| [s[0], s[1], s[2]]);
            let r = rotations.as_ref().and_then(|v| v.get(k * 4..k * 4 + 4)).map_or([0.0, 0.0, 0.0, 1.0], |s| [s[0], s[1], s[2], s[3]]);
            let s = scales.as_ref().and_then(|v| v.get(k * 3..k * 3 + 3)).map_or([1.0, 1.0, 1.0], |s| [s[0], s[1], s[2]]);
            let inst_local = mat_mul(frame, &trs_matrix(t, r, s));
            if !inst_local.iter().flatten().all(|v| v.is_finite()) || det3(&inst_local).abs() < 1e-18 {
                singular += 1;
                continue;
            }
            if let Some((place, rest)) = split_rigid(&inst_local).filter(|_| depth < MAX_COMPONENT_DEPTH) {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                1u8.hash(&mut h);
                mesh_index.hash(&mut h);
                hash_mat(&rest, &mut h);
                let key = h.finish();
                if let Some(&slot) = self.keys.get(&key)
                    && !self.open.contains(&slot)
                {
                    self.plan.places.push(PlanPlace { slot, parent, transform: place, name: None });
                } else if self.plan.slots.len() < MAX_COMPONENTS {
                    let slot = self.plan.slots.len();
                    let slot_name = mesh_name_opt.clone().or_else(|| node_name_opt.clone()).unwrap_or_else(|| format!("Node {index}"));
                    self.plan.slots.push(slot_name);
                    self.slot_meshes.push(mesh_name_opt.clone());
                    self.plan.places.push(PlanPlace { slot, parent, transform: place, name: None });
                    self.keys.insert(key, slot);
                    self.node_meshes(index, Some(slot), &rest)?;
                } else {
                    self.node_meshes(index, parent, &inst_local)?;
                }
            } else {
                self.node_meshes(index, parent, &inst_local)?;
            }
        }
        if singular > 0 {
            self.skipped.push(format!("mesh `{base}`: {singular} instance(s) scaled to nothing"));
        }
        Ok(())
    }

    /// Bodies of node `index`'s mesh, baked with `bake` (its frame in component `slot`).
    fn node_meshes(&mut self, index: usize, slot: Option<usize>, bake: &Mat) -> Result<()> {
        let Some(node) = self.node(index) else { return Ok(()) };
        let Some(mesh) = node.mesh() else { return Ok(()) };
        let base = mesh
            .name()
            .map(clean_name)
            .filter(|n| !n.is_empty())
            .or_else(|| node.name().map(clean_name).filter(|n| !n.is_empty()))
            .unwrap_or_else(|| self.stem.clone());
        if !bake.iter().flatten().all(|v| v.is_finite()) || det3(bake).abs() < 1e-18 {
            self.skipped.push(format!("mesh `{base}` (its node scales it to nothing)"));
            return Ok(());
        }
        let flip = det3(bake) < 0.0;
        let nm = cad_geom::affine::normal_matrix([
            [bake[0][0], bake[0][1], bake[0][2]],
            [bake[1][0], bake[1][1], bake[1][2]],
            [bake[2][0], bake[2][1], bake[2][2]],
        ]);
        // Primitives by material, in the order they first appear.
        let mut groups: Vec<MaterialGroup> = Vec::new();
        for (k, prim) in mesh.primitives().enumerate() {
            let prim_mesh = match self.primitive(&prim) {
                Ok(Some(m)) => m,
                Ok(None) => continue,
                Err(e) => {
                    self.skipped.push(format!("mesh `{base}` part {k}: {e}"));
                    continue;
                }
            };
            let material = prim.material().index();
            let at = match groups.iter().position(|g| g.material == material) {
                Some(at) => at,
                None => {
                    groups.push(MaterialGroup { material, positions: Vec::new(), tris: Vec::new(), corner_normals: Vec::new() });
                    groups.len() - 1
                }
            };
            let Some(group) = groups.get_mut(at) else { continue };
            let offset = u32::try_from(group.positions.len()).map_err(|_| IoError::Invalid("glTF mesh too large".into()))?;
            group.positions.extend(prim_mesh.positions.iter().map(|p| solidcraft_doc::apply_point(bake, *p)));
            let new_tris: Vec<[u32; 3]> = prim_mesh
                .tris
                .iter()
                .map(|t| {
                    let t = t.map(|i| i + offset);
                    if flip { [t[0], t[2], t[1]] } else { t }
                })
                .collect();
            if let Some(vnorms) = &prim_mesh.normals {
                if group.corner_normals.is_empty() && !group.tris.is_empty() {
                    group.corner_normals.extend(group.tris.iter().map(|&t| [triangle_face_normal(&group.positions, t); 3]));
                }
                group.corner_normals.extend(new_tris.iter().map(|&t| {
                    let fallback = triangle_face_normal(&group.positions, t);
                    t.map(|c| {
                        c.checked_sub(offset).and_then(|local| vnorms.get(local as usize)).and_then(|&n| transform_normal(&nm, n)).unwrap_or(fallback)
                    })
                }));
            } else if !group.corner_normals.is_empty() {
                group.corner_normals.extend(new_tris.iter().map(|&t| [triangle_face_normal(&group.positions, t); 3]));
            }
            group.tris.extend(new_tris);
        }
        let several = groups.len() > 1;
        for (k, group) in groups.into_iter().enumerate() {
            if group.tris.is_empty() {
                continue;
            }
            let look = group.material.and_then(|m| self.doc.materials().nth(m)).map(|m| look_of(&m));
            let name = if several {
                let suffix = look.as_ref().map(|l| l.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("{}", k + 1));
                format!("{base} ({suffix})")
            } else {
                base.clone()
            };
            if let Err(e) = solidcraft_kernel::mesh_body_with_normals(&group.positions, &group.tris, &group.corner_normals) {
                self.skipped.push(format!("mesh `{name}`: {e}"));
                continue;
            }
            self.meshes.push(MeshData {
                name,
                positions: group.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: group.tris.iter().flatten().copied().collect(),
                color: look.as_ref().map(Look::rgb),
                corner_normals: group.corner_normals.iter().flatten().flat_map(|n| [n.x, n.y, n.z]).collect(),
                fan_diagonals: Default::default(),
                placement: None,
            });
            self.looks.push(look);
            self.plan.bodies.push(slot);
        }
        Ok(())
    }

    /// A primitive's vertices (file units), triangles, and optional per-vertex normals; `None`
    /// for points and lines.
    fn primitive(&mut self, prim: &gltf::Primitive<'_>) -> std::result::Result<Option<PrimitiveMesh>, String> {
        let mode = prim.mode();
        if !matches!(mode, Mode::Triangles | Mode::TriangleStrip | Mode::TriangleFan) {
            self.non_triangles += 1;
            return Ok(None);
        }
        let acc = prim.get(&gltf::Semantic::Positions).ok_or("no positions")?;
        let raw = self.accessor(&acc, Dimensions::Vec3, None)?;
        let positions: Vec<Vec3> = raw.as_chunks::<3>().0.iter().map(|c| Vec3::new(c[0], c[1], c[2])).collect();
        let n = positions.len();
        if n > MAX_VERTICES {
            return Err(format!("more than {MAX_VERTICES} vertices in a primitive"));
        }
        let normals: Option<Vec<Vec3>> = match prim.get(&gltf::Semantic::Normals) {
            Some(nacc) if nacc.count() == n => self
                .accessor(&nacc, Dimensions::Vec3, None)
                .ok()
                .map(|raw| raw.as_chunks::<3>().0.iter().map(|c| Vec3::new(c[0], c[1], c[2])).collect()),
            _ => None,
        };
        let indices: Vec<u32> = match prim.indices() {
            Some(a) => {
                if !matches!(a.data_type(), DataType::U8 | DataType::U16 | DataType::U32) {
                    return Err("indices that aren't unsigned integers".into());
                }
                self.accessor(&a, Dimensions::Scalar, None)?.into_iter().map(|v| v as u32).collect()
            }
            None => (0..u32::try_from(n).map_err(|_| "too many vertices")?).collect(),
        };
        if let Some(bad) = indices.iter().find(|i| **i as usize >= n) {
            return Err(format!("index {bad} past its {n} vertices"));
        }
        let at = |k: usize| indices.get(k).copied().unwrap_or(0);
        let mut tris = Vec::new();
        match mode {
            Mode::TriangleStrip => {
                for k in 0..indices.len().saturating_sub(2) {
                    tris.push(if k % 2 == 0 { [at(k), at(k + 1), at(k + 2)] } else { [at(k + 1), at(k), at(k + 2)] });
                }
            }
            Mode::TriangleFan => {
                for k in 1..indices.len().saturating_sub(1) {
                    tris.push([at(0), at(k), at(k + 1)]);
                }
            }
            _ => {
                tris.extend(indices.as_chunks::<3>().0.iter().copied());
                self.stray_indices += indices.len() % 3;
            }
        }
        // Degenerate triangles (a repeated corner) close nothing. Only the ones a file lists as
        // TRIANGLES are counted as left out: a strip or fan repeats an index on purpose to stitch
        // runs together, and those joins are not triangles the file meant.
        let whole = tris.len();
        tris.retain(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]);
        if matches!(mode, Mode::Triangles) {
            self.degenerate += whole - tris.len();
        }
        if tris.is_empty() {
            return Ok(None);
        }
        // Only the vertices used.
        let mut map: HashMap<u32, u32> = HashMap::new();
        let mut used = Vec::new();
        let mut used_normals = normals.as_ref().map(|_| Vec::new());
        for t in &mut tris {
            for i in t.iter_mut() {
                let next = used.len() as u32;
                *i = *map.entry(*i).or_insert_with(|| {
                    let idx = *i as usize;
                    used.push(positions.get(idx).copied().unwrap_or(Vec3::ZERO));
                    if let (Some(src), Some(dst)) = (normals.as_ref(), used_normals.as_mut()) {
                        dst.push(src.get(idx).copied().unwrap_or(Vec3::ZERO));
                    }
                    next
                });
            }
        }
        self.vertices = self.vertices.saturating_add(used.len());
        self.triangles = self.triangles.saturating_add(tris.len());
        if self.vertices > MAX_VERTICES || self.triangles > MAX_TRIANGLES {
            return Err(format!("more than {MAX_TRIANGLES} triangles or {MAX_VERTICES} vertices in all"));
        }
        Ok(Some(PrimitiveMesh { positions: used, tris, normals: used_normals }))
    }

    /// An accessor's values (`dims` per element) as numbers; normalized integers as fractions.
    /// When `limit` is `Some(n)`, validates the full accessor bounds but decodes at most `n` elements.
    fn accessor(&mut self, acc: &gltf::Accessor<'_>, dims: Dimensions, limit: Option<usize>) -> std::result::Result<Vec<f64>, String> {
        if acc.dimensions() != dims {
            return Err(format!("accessor {} has {:?} values, not {dims:?}", acc.index(), acc.dimensions()));
        }
        let width = dims.multiplicity();
        let ty = acc.data_type();
        let size = ty.size();
        let elem = width * size;
        let max_count = match dims {
            Dimensions::Scalar => 3 * MAX_TRIANGLES,
            _ => MAX_VERTICES,
        };
        let count = acc.count();
        if count > max_count {
            return Err(format!("accessor {} is malformed", acc.index()));
        }
        let read_count = limit.map_or(count, |n| count.min(n));
        let total_scalars = read_count.checked_mul(width).ok_or("accessor too large")?;
        let normalized = acc.normalized();
        let sparse = acc.sparse();

        if let Some(sparse) = &sparse {
            let scount = sparse.count();
            if scount == 0 || scount > count {
                return Err(format!("accessor {} sparse count {scount} is out of range (1..={count})", acc.index()));
            }
            if sparse.indices().view().stride().is_some() || sparse.values().view().stride().is_some() {
                return Err(format!("accessor {} sparse bufferView must not set byteStride", acc.index()));
            }
        }

        let mut out = Vec::new();
        if let Some(view) = acc.view() {
            let stride = view.stride().unwrap_or(elem);
            if stride < elem {
                return Err(format!("accessor {} is malformed", acc.index()));
            }
            // Every element must lie in the view, and the view in its buffer.
            let span = if count == 0 { 0 } else { (count - 1).checked_mul(stride).and_then(|s| s.checked_add(elem)).ok_or("accessor too large")? };
            let end = acc.offset().checked_add(span).ok_or("accessor too large")?;
            if end > view.length() {
                return Err(format!("accessor {} runs past its buffer view", acc.index()));
            }
            let view_end = view.offset().checked_add(view.length()).ok_or("buffer view too large")?;
            let data = self.buffers.get(&view.buffer())?;
            if view_end > data.len() || view_end > view.buffer().length() {
                return Err(format!("buffer view {} runs past its buffer (the file may be truncated)", view.index()));
            }
            let base = view.offset().checked_add(acc.offset()).ok_or("accessor too large")?;
            out.try_reserve_exact(total_scalars).map_err(|_| "not enough memory for accessor")?;
            for e in 0..read_count {
                for c in 0..width {
                    let at = base + e * stride + c * size;
                    let b = data.get(at..at + size).ok_or("accessor out of range")?;
                    out.push(decode_component(ty, normalized, b, acc.index())?);
                }
            }
        } else if sparse.is_some() {
            if acc.offset() != 0 {
                return Err(format!("accessor {} sets byteOffset without a bufferView", acc.index()));
            }
            let zero_bytes = total_scalars.checked_mul(std::mem::size_of::<f64>()).ok_or("accessor too large")?;
            if zero_bytes > MAX_SPARSE_ZERO_BYTES.saturating_sub(self.sparse_zero_bytes)
                || zero_bytes > MAX_BUFFER_BYTES.saturating_sub(self.buffers.total)
            {
                return Err("sparse zero-initialized accessors exceed the memory limit".into());
            }
            self.sparse_zero_bytes = self.sparse_zero_bytes.saturating_add(zero_bytes);
            self.buffers.total = self.buffers.total.saturating_add(zero_bytes);
            out.try_reserve_exact(total_scalars).map_err(|_| "not enough memory for accessor")?;
            out.resize(total_scalars, 0.0);
        } else {
            return Err("an accessor without data".into());
        }

        if let Some(sparse) = sparse {
            let scount = sparse.count();
            let indices = sparse.indices();
            let values = sparse.values();
            let idx_view = indices.view();
            let val_view = values.view();
            let idx_ty = indices.index_type();
            let idx_size = match &idx_ty {
                gltf::accessor::sparse::IndexType::U8 => 1,
                gltf::accessor::sparse::IndexType::U16 => 2,
                gltf::accessor::sparse::IndexType::U32 => 4,
            };
            let idx_span = scount.checked_mul(idx_size).ok_or("sparse indices too large")?;
            let idx_end = indices.offset().checked_add(idx_span).ok_or("sparse indices too large")?;
            if idx_end > idx_view.length() {
                return Err(format!("accessor {} sparse indices run past their buffer view", acc.index()));
            }
            let idx_view_end = idx_view.offset().checked_add(idx_view.length()).ok_or("buffer view too large")?;

            let val_span = scount.checked_mul(elem).ok_or("sparse values too large")?;
            let val_end = values.offset().checked_add(val_span).ok_or("sparse values too large")?;
            if val_end > val_view.length() {
                return Err(format!("accessor {} sparse values run past their buffer view", acc.index()));
            }
            let val_view_end = val_view.offset().checked_add(val_view.length()).ok_or("buffer view too large")?;

            self.buffers.ensure(&idx_view.buffer())?;
            self.buffers.ensure(&val_view.buffer())?;
            let idx_buf = self.buffers.get_loaded(&idx_view.buffer())?;
            let val_buf = self.buffers.get_loaded(&val_view.buffer())?;
            if idx_view_end > idx_buf.len() || idx_view_end > idx_view.buffer().length() {
                return Err(format!("buffer view {} runs past its buffer (the file may be truncated)", idx_view.index()));
            }
            if val_view_end > val_buf.len() || val_view_end > val_view.buffer().length() {
                return Err(format!("buffer view {} runs past its buffer (the file may be truncated)", val_view.index()));
            }

            let idx_base = idx_view.offset().checked_add(indices.offset()).ok_or("sparse indices too large")?;
            let val_base = val_view.offset().checked_add(values.offset()).ok_or("sparse values too large")?;
            let mut prev: Option<usize> = None;
            for s in 0..scount {
                let iat = idx_base + s * idx_size;
                let ib = idx_buf.get(iat..iat + idx_size).ok_or("sparse index out of range")?;
                let idx = match (&idx_ty, ib) {
                    (gltf::accessor::sparse::IndexType::U8, &[b0]) => usize::from(b0),
                    (gltf::accessor::sparse::IndexType::U16, &[b0, b1]) => usize::from(u16::from_le_bytes([b0, b1])),
                    (gltf::accessor::sparse::IndexType::U32, &[b0, b1, b2, b3]) => usize::try_from(u32::from_le_bytes([b0, b1, b2, b3]))
                        .map_err(|_| format!("accessor {} sparse index out of range", acc.index()))?,
                    _ => return Err("sparse index out of range".into()),
                };
                if idx >= count {
                    return Err(format!("accessor {} sparse index {idx} is out of range (0..{count})", acc.index()));
                }
                if prev.is_some_and(|p| idx <= p) {
                    return Err(format!("accessor {} sparse indices must be strictly increasing", acc.index()));
                }
                prev = Some(idx);
                if idx >= read_count {
                    continue;
                }
                for c in 0..width {
                    let vat = val_base + s * elem + c * size;
                    let vb = val_buf.get(vat..vat + size).ok_or("sparse value out of range")?;
                    let v = decode_component(ty, normalized, vb, acc.index())?;
                    if let Some(cell) = out.get_mut(idx * width + c) {
                        *cell = v;
                    }
                }
            }
        }

        Ok(out)
    }
}

/// Decode a single scalar component from its little-endian byte slice.
fn decode_component(ty: DataType, normalized: bool, b: &[u8], acc_index: usize) -> std::result::Result<f64, String> {
    let v = match (ty, b) {
        (DataType::F32, &[b0, b1, b2, b3]) => f64::from(f32::from_le_bytes([b0, b1, b2, b3])),
        (DataType::U32, &[b0, b1, b2, b3]) => f64::from(u32::from_le_bytes([b0, b1, b2, b3])),
        (DataType::U16, &[b0, b1]) => {
            let v = f64::from(u16::from_le_bytes([b0, b1]));
            if normalized { v / 65535.0 } else { v }
        }
        (DataType::I16, &[b0, b1]) => {
            let v = f64::from(i16::from_le_bytes([b0, b1]));
            if normalized { (v / 32767.0).max(-1.0) } else { v }
        }
        (DataType::U8, &[b0]) => {
            let v = f64::from(b0);
            if normalized { v / 255.0 } else { v }
        }
        (DataType::I8, &[b0]) => {
            let v = f64::from(b0 as i8);
            if normalized { (v / 127.0).max(-1.0) } else { v }
        }
        _ => return Err("accessor out of range".into()),
    };
    if !v.is_finite() {
        return Err(format!("accessor {acc_index} holds a number that isn't finite"));
    }
    Ok(v)
}

/// A linear base colour channel as an 8-bit sRGB code; one that isn't a number reads as 0.8.
fn srgb(c: f32) -> u8 {
    solidcraft_color::srgb::encode8(if c.is_finite() { f64::from(c) } else { 0.8 })
}

/// A material's look: base colour, alpha when blended, metallic/roughness when opaque.
fn look_of(m: &gltf::Material<'_>) -> Look {
    let pbr = m.pbr_metallic_roughness();
    let [r, g, b, a] = pbr.base_color_factor();
    let color = [r, g, b].map(srgb);
    let opacity = match m.alpha_mode() {
        gltf::material::AlphaMode::Blend if a.is_finite() => f64::from(a).clamp(0.0, 1.0),
        _ => 1.0,
    };
    let name = m.name().map(clean_name).filter(|n| !n.is_empty()).unwrap_or_else(|| "glTF material".into());
    let finite = |v: f32, d: f64| if v.is_finite() { f64::from(v).clamp(0.0, 1.0) } else { d };
    let pbr = (opacity >= 1.0)
        .then(|| {
            solidcraft_doc::pbr_appearance::PbrParameters::new(finite(pbr.metallic_factor(), 1.0), finite(pbr.roughness_factor(), 1.0), 1.5).ok()
        })
        .flatten();
    Look { name, color, opacity, pbr, emissive: None, origin: None }
}

/// A GLB container of `json` and an optional binary chunk (each padded to four bytes).
pub fn glb_container(json: &[u8], bin: &[u8]) -> Vec<u8> {
    let pad = |n: usize| (4 - n % 4) % 4;
    let json_len = json.len() + pad(json.len());
    let bin_len = bin.len() + pad(bin.len());
    let total = 12 + 8 + json_len + if bin.is_empty() { 0 } else { 8 + bin_len };
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_len as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(json);
    out.extend(std::iter::repeat_n(b' ', pad(json.len())));
    if !bin.is_empty() {
        out.extend_from_slice(&(bin_len as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(bin);
        out.extend(std::iter::repeat_n(0u8, pad(bin.len())));
    }
    out
}

#[cfg(test)]
#[path = "gltf_in_tests.rs"]
pub(crate) mod tests;
