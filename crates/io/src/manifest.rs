//! Sidecar JSON manifest for STEP and CAD exports (#23622): component hierarchy, names,
//! part numbers, materials, and arbitrary component/design `metadata` (`vendor.*` namespaced
//! keys and free properties).

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use serde_json::{Map, Value};
use solidcraft_doc::{Component, Document, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, Metadata, ModelState, Occurrence, WorldNames};

use crate::{Format, IoError, Result};

/// Format identifier written into every sidecar manifest.
pub const MANIFEST_FORMAT: &str = "solidcraft-manifest/1";

/// Sidecar path `<stem>.manifest.json` alongside `export_path`.
pub fn sidecar_path(export_path: &str) -> String {
    let path = std::path::Path::new(export_path);
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "export".to_string());
    path.with_file_name(format!("{stem}.manifest.json")).to_string_lossy().to_string()
}

/// Complete JSON manifest written alongside an exported CAD file when `manifest: true`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExportManifest {
    pub format: &'static str,
    pub export: ManifestExport,
    pub design: ManifestDesign,
    pub bodies: Vec<ManifestBody>,
    pub components: Vec<ManifestComponent>,
    pub hierarchy: ManifestNode,
}

/// Summary of the exported CAD file this manifest accompanies.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManifestExport {
    pub file: String,
    pub format: String,
}

/// Design-level properties and `metadata` (`vendor.*` and other namespaced keys).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManifestDesign {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub metadata: Map<String, Value>,
}

/// One exported B-rep body with its owning component and resolved material.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManifestBody {
    pub name: String,
    pub component_id: u64,
    pub material: String,
}

/// Component definition metadata, part number, materials, and owned bodies.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManifestComponent {
    pub id: u64,
    pub name: String,
    pub parent: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bom_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bom_quantity: Option<String>,
    #[serde(rename = "virtual", skip_serializing_if = "std::ops::Not::not")]
    pub is_virtual: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<ManifestBody>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub metadata: Map<String, Value>,
}

/// Node in the exported assembly hierarchy (root design at `component_id: 0`, occurrences below).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ManifestNode {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence_id: Option<u64>,
    pub component_id: u64,
    pub name: String,
    pub component_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bom_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bom_quantity: Option<String>,
    #[serde(rename = "virtual", skip_serializing_if = "std::ops::Not::not")]
    pub is_virtual: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<[[f64; 4]; 4]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bodies: Vec<ManifestBody>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub metadata: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ManifestNode>,
}

fn push_unique(out: &mut Vec<String>, value: String) {
    if !out.iter().any(|existing| existing == &value) {
        out.push(value);
    }
}

fn resolved_materials(meta: &Metadata, bodies: &[ManifestBody]) -> Vec<String> {
    if let Some(static_material) = meta.material() {
        return vec![static_material.to_string()];
    }
    let mut names = Vec::new();
    for b in bodies {
        push_unique(&mut names, b.material.clone());
    }
    names
}

fn exported_body_list(doc: &Document, state: &ModelState, exported_bodies: &[String]) -> Vec<ManifestBody> {
    let owners = doc.model_body_components(state);
    state
        .bodies
        .iter()
        .zip(owners)
        .filter(|(b, _)| !b.body.is_mesh() && (exported_bodies.is_empty() || exported_bodies.iter().any(|n| n == &b.name)))
        .map(|(b, component_id)| ManifestBody { name: b.name.clone(), component_id, material: doc.body_material(b.definition_name()) })
        .collect()
}

fn component_entry(c: &Component, owned_bodies: &[ManifestBody]) -> ManifestComponent {
    let m = &c.metadata;
    ManifestComponent {
        id: c.id,
        name: c.name.clone(),
        parent: c.parent,
        part_number: m.part_number().map(str::to_string),
        revision: m.revision().map(str::to_string),
        description: m.description().map(str::to_string),
        material: m.material().map(str::to_string),
        finish: m.finish().map(str::to_string),
        materials: resolved_materials(m, owned_bodies),
        bom_type: Some(m.bom_type().as_str().to_string()),
        bom_quantity: m.bom_quantity().map(str::to_string),
        is_virtual: m.is_virtual(),
        bodies: owned_bodies.to_vec(),
        properties: c.properties.clone(),
        metadata: m.0.clone(),
    }
}

/// The bodies of a file that writes them as placed, found by placement: a component placed many
/// times has as many copies of its bodies, so each placement looks up its own by name.
struct PlacedBodies<'a> {
    names: WorldNames<'a>,
    /// The names of each component's bodies in the model, before placing.
    definitions: HashMap<u64, Vec<&'a str>>,
    /// The written bodies by component and placed name.
    written: HashMap<(u64, String), ManifestBody>,
}

impl PlacedBodies<'_> {
    fn at(&self, component: u64, path: &[u64]) -> Vec<ManifestBody> {
        let definitions = self.definitions.get(&component).map(Vec::as_slice).unwrap_or(&[]);
        definitions.iter().filter_map(|d| self.written.get(&(component, self.names.name(d, component, path)))).cloned().collect()
    }
}

struct HierarchyBuilder<'a> {
    doc: &'a Document,
    by_id: HashMap<u64, &'a Component>,
    children_of: HashMap<u64, Vec<&'a Occurrence>>,
    bodies_by_comp: HashMap<u64, Vec<ManifestBody>>,
    visits: usize,
    /// The occurrences from the root down to the node being built, for its pose and its bodies.
    path: Vec<u64>,
    /// For a file of placed bodies: how a placement names its bodies. `None` when the file holds
    /// each component once.
    placed: Option<PlacedBodies<'a>>,
    /// Only some bodies are written: a placement that holds none of them is left out.
    selected: bool,
    /// The components placed in the hierarchy.
    seen: HashSet<u64>,
}

impl<'a> HierarchyBuilder<'a> {
    fn build_node(&mut self, occurrence: Option<&'a Occurrence>, component_id: u64, depth: usize) -> Result<ManifestNode> {
        self.visits += 1;
        if depth > MAX_PLACEMENT_DEPTH || self.visits > MAX_PLACEMENTS {
            return Err(IoError::Invalid(format!(
                "the assembly is deeper than {MAX_PLACEMENT_DEPTH} levels or has more than {MAX_PLACEMENTS} placements"
            )));
        }
        let bodies = match &self.placed {
            Some(placed) => placed.at(component_id, &self.path),
            None => self.bodies_by_comp.get(&component_id).cloned().unwrap_or_default(),
        };
        let (component_name, meta, properties, is_part) = if component_id == 0 {
            (self.doc.name.clone(), &self.doc.metadata, BTreeMap::new(), false)
        } else if let Some(c) = self.by_id.get(&component_id) {
            (c.name.clone(), &c.metadata, c.properties.clone(), true)
        } else {
            return Err(IoError::Invalid(format!("occurrence references missing component `{component_id}`")));
        };
        let node_name = occurrence.map_or_else(|| component_name.clone(), |o| o.name.clone());
        let bom_type = match occurrence {
            Some(o) => Some(o.bom_type.unwrap_or_else(|| meta.bom_type()).as_str().to_string()),
            None if is_part => Some(meta.bom_type().as_str().to_string()),
            None => None,
        };
        let child_occs = self.children_of.get(&component_id).cloned().unwrap_or_default();
        let mut children = Vec::with_capacity(child_occs.len());
        for occ in child_occs {
            self.path.push(occ.id);
            let child = self.build_node(Some(occ), occ.component, depth + 1);
            self.path.pop();
            let child = child?;
            if !self.selected || !child.bodies.is_empty() || !child.children.is_empty() {
                self.seen.insert(child.component_id);
                children.push(child);
            }
        }
        // Where the CAD writers place it: a flexible linked subassembly's pose along this path,
        // else the occurrence's own transform (`Document::posed_local`).
        let transform = occurrence.map(|o| self.doc.posed_local(&self.path, o));
        Ok(ManifestNode {
            occurrence_id: occurrence.map(|o| o.id),
            component_id,
            name: node_name,
            component_name,
            part_number: meta.part_number().map(str::to_string),
            revision: meta.revision().map(str::to_string),
            description: meta.description().map(str::to_string),
            material: meta.material().map(str::to_string),
            finish: meta.finish().map(str::to_string),
            materials: resolved_materials(meta, &bodies),
            bom_type,
            bom_quantity: is_part.then(|| meta.bom_quantity().map(str::to_string)).flatten(),
            is_virtual: is_part && meta.is_virtual(),
            transform,
            bodies,
            properties,
            metadata: meta.0.clone(),
            children,
        })
    }
}

/// Build the structured export manifest for `doc` and `state`.
pub fn build_manifest(
    doc: &Document,
    state: &ModelState,
    model: Option<&ModelState>,
    exported_bodies: &[String],
    export_path: &str,
    format: Format,
) -> Result<ExportManifest> {
    let bodies = exported_body_list(doc, state, exported_bodies);
    let mut bodies_by_comp: HashMap<u64, Vec<ManifestBody>> = HashMap::new();
    for b in &bodies {
        bodies_by_comp.entry(b.component_id).or_default().push(b.clone());
    }
    let root_bodies = bodies_by_comp.get(&0).map(Vec::as_slice).unwrap_or(&[]);
    let dm = &doc.metadata;
    let design = ManifestDesign {
        name: doc.name.clone(),
        part_number: dm.part_number().map(str::to_string),
        revision: dm.revision().map(str::to_string),
        description: dm.description().map(str::to_string),
        author: dm.author().map(str::to_string),
        organization: dm.organization().map(str::to_string),
        license: dm.license().map(str::to_string),
        material: dm.material().map(str::to_string),
        finish: dm.finish().map(str::to_string),
        materials: resolved_materials(dm, root_bodies),
        metadata: dm.0.clone(),
    };
    let include_all_components = exported_bodies.is_empty();
    let by_id: HashMap<u64, &Component> = doc.components.iter().map(|c| (c.id, c)).collect();
    let mut children_of: HashMap<u64, Vec<&Occurrence>> = HashMap::new();
    for o in doc.active_occurrences() {
        children_of.entry(o.parent).or_default().push(o);
    }
    let placed = model.map(|m| {
        let mut definitions: HashMap<u64, Vec<&str>> = HashMap::new();
        for (b, owner) in m.bodies.iter().zip(doc.model_body_components(m)) {
            definitions.entry(owner).or_default().push(b.name.as_str());
        }
        let written = bodies.iter().map(|b| ((b.component_id, b.name.clone()), b.clone())).collect();
        PlacedBodies { names: WorldNames::new(doc, m), definitions, written }
    });
    let mut builder = HierarchyBuilder {
        doc,
        by_id,
        children_of,
        bodies_by_comp: bodies_by_comp.clone(),
        visits: 0,
        path: Vec::new(),
        placed,
        selected: !include_all_components,
        seen: HashSet::new(),
    };
    let hierarchy = builder.build_node(None, 0, 0)?;
    // A selected export keeps the components its hierarchy places and every component above them,
    // so each `parent` resolves.
    let mut kept: HashSet<u64> = HashSet::new();
    if !include_all_components {
        let parent_of: HashMap<u64, u64> = doc.components.iter().map(|c| (c.id, c.parent)).collect();
        for &placed in &builder.seen {
            let mut at = placed;
            while at != 0 && kept.insert(at) {
                at = parent_of.get(&at).copied().unwrap_or(0);
            }
        }
    }
    let components: Vec<ManifestComponent> = doc
        .components
        .iter()
        .filter(|c| include_all_components || kept.contains(&c.id))
        .map(|c| component_entry(c, bodies_by_comp.get(&c.id).map(Vec::as_slice).unwrap_or(&[])))
        .collect();
    let file = std::path::Path::new(export_path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| export_path.to_string());
    Ok(ExportManifest {
        format: MANIFEST_FORMAT,
        export: ManifestExport { file, format: format!("{format:?}") },
        design,
        bodies,
        components,
        hierarchy,
    })
}

/// Serialize the export manifest to pretty-printed UTF-8 JSON bytes.
pub fn encode_manifest(
    doc: &Document,
    state: &ModelState,
    model: Option<&ModelState>,
    exported_bodies: &[String],
    export_path: &str,
    format: Format,
) -> Result<Vec<u8>> {
    let manifest = build_manifest(doc, state, model, exported_bodies, export_path, format)?;
    let mut out = serde_json::to_vec_pretty(&manifest).map_err(|e| IoError::Invalid(format!("manifest encoding failed: {e}")))?;
    out.push(b'\n');
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use solidcraft_doc::metadata::Owner;

    #[test]
    fn sidecar_path_replaces_extension_with_manifest_json() {
        assert_eq!(sidecar_path("part.step"), "part.manifest.json");
        assert_eq!(sidecar_path("out/my.assembly.stp"), std::path::Path::new("out").join("my.assembly.manifest.json").to_string_lossy());
        assert_eq!(sidecar_path("out/part"), std::path::Path::new("out").join("part.manifest.json").to_string_lossy());
    }

    #[test]
    fn manifest_captures_hierarchy_part_numbers_materials_and_vendor_metadata() {
        let mut doc = Document::new("Gantry");
        doc.metadata.set(Owner::Design, "part_number", json!("ASM-900")).unwrap();
        doc.metadata.set(Owner::Design, "author", json!("Ada")).unwrap();
        doc.metadata.set(Owner::Design, "vendor.solver.setup", json!({"gravity": -9.81})).unwrap();

        let rail = Component {
            id: 1,
            name: "LinearRail".into(),
            parent: 0,
            metadata: {
                let mut m = Metadata::default();
                m.set(Owner::Component, "part_number", json!("HSR15A-400")).unwrap();
                m.set(Owner::Component, "material", json!("SUJ2 Bearing Steel")).unwrap();
                m.set(Owner::Component, "finish", json!("Ground")).unwrap();
                m.set(Owner::Component, "vendor.thk", json!({"dynamic_c_n": 10900, "static_c0_n": 15700, "preload": "Z1"})).unwrap();
                m
            },
            properties: BTreeMap::from([("supplier".into(), "THK".into())]),
            ..Component::default()
        };
        let carriage = Component {
            id: 2,
            name: "Carriage".into(),
            parent: 1,
            metadata: {
                let mut m = Metadata::default();
                m.set(Owner::Component, "part_number", json!("HSR15CR")).unwrap();
                m.set(Owner::Component, "vendor.thk.block", json!({"friction": 0.003})).unwrap();
                m
            },
            ..Component::default()
        };
        doc.components = vec![rail, carriage];
        doc.occurrences = vec![
            Occurrence {
                id: 10,
                component: 1,
                parent: 0,
                name: "LinearRail:1".into(),
                transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
                base_transform: None,
                grounded: true,
                bom_type: None,
                expressed_moves: Vec::new(),
            },
            Occurrence {
                id: 11,
                component: 2,
                parent: 1,
                name: "Carriage:1".into(),
                transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
                base_transform: None,
                grounded: false,
                bom_type: None,
                expressed_moves: Vec::new(),
            },
        ];

        let state = ModelState::default();
        let bytes = encode_manifest(&doc, &state, None, &[], "out/gantry.step", Format::Step).unwrap();
        let parsed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(parsed["format"], MANIFEST_FORMAT);
        assert_eq!(parsed["export"]["file"], "gantry.step");
        assert_eq!(parsed["export"]["format"], "Step");
        assert_eq!(parsed["design"]["part_number"], "ASM-900");
        assert_eq!(parsed["design"]["metadata"]["vendor.solver.setup"]["gravity"], -9.81);
        assert_eq!(parsed["components"].as_array().map(Vec::len), Some(2));
        assert_eq!(parsed["components"][0]["part_number"], "HSR15A-400");
        assert_eq!(parsed["components"][0]["material"], "SUJ2 Bearing Steel");
        assert_eq!(parsed["components"][0]["materials"], json!(["SUJ2 Bearing Steel"]));
        assert_eq!(parsed["components"][0]["properties"]["supplier"], "THK");
        assert_eq!(parsed["components"][0]["metadata"]["vendor.thk"]["preload"], "Z1");
        assert_eq!(parsed["hierarchy"]["component_id"], 0);
        assert_eq!(parsed["hierarchy"]["children"][0]["name"], "LinearRail:1");
        assert_eq!(parsed["hierarchy"]["children"][0]["component_name"], "LinearRail");
        assert_eq!(parsed["hierarchy"]["children"][0]["children"][0]["name"], "Carriage:1");
        assert_eq!(parsed["hierarchy"]["children"][0]["children"][0]["metadata"]["vendor.thk.block"]["friction"], 0.003);
    }

    #[test]
    fn manifest_cycle_in_occurrences_fails_cleanly_without_overflow() {
        let mut doc = Document::new("Cycle");
        doc.components = vec![Component { id: 1, name: "Loop".into(), parent: 0, ..Component::default() }];
        doc.occurrences = vec![
            Occurrence {
                id: 10,
                component: 1,
                parent: 0,
                name: "Loop:1".into(),
                transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
                base_transform: None,
                grounded: false,
                bom_type: None,
                expressed_moves: Vec::new(),
            },
            Occurrence {
                id: 11,
                component: 1,
                parent: 1,
                name: "Loop:2".into(),
                transform: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
                base_transform: None,
                grounded: false,
                bom_type: None,
                expressed_moves: Vec::new(),
            },
        ];
        let err = build_manifest(&doc, &ModelState::default(), None, &[], "cycle.step", Format::Step).unwrap_err();
        assert!(err.to_string().contains("deeper than"), "{err}");
    }

    /// A flexible linked subassembly driven with `joint.drive` keeps its occurrences' stored
    /// transforms and changes `assembly.poses`; the STEP writer places each inner occurrence with
    /// `Document::posed_local` along its path, so the manifest must report that pose too.
    #[test]
    fn manifest_reports_the_pose_of_an_occurrence_inside_a_flexible_subassembly() {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let mut posed = identity;
        posed[3][0] = 25.0;
        let mut doc = Document::new("Flexible");
        doc.components = vec![
            Component { id: 1, name: "Arm".into(), parent: 0, ..Component::default() },
            Component { id: 2, name: "Link".into(), parent: 1, ..Component::default() },
        ];
        let occurrence = |id: u64, component: u64, parent: u64, name: &str| Occurrence {
            id,
            component,
            parent,
            name: name.into(),
            transform: identity,
            base_transform: None,
            grounded: false,
            bom_type: None,
            expressed_moves: Vec::new(),
        };
        doc.occurrences = vec![occurrence(10, 1, 0, "Arm:1"), occurrence(11, 2, 1, "Link:1")];
        doc.assembly.poses = vec![solidcraft_doc::joints::PlacedPose { occurrence: 10, through: Vec::new(), inner: 11, transform: posed }];
        let manifest = build_manifest(&doc, &ModelState::default(), None, &[], "arm.step", Format::Step).unwrap();
        let link = &manifest.hierarchy.children[0].children[0];
        assert_eq!(link.occurrence_id, Some(11));
        assert_eq!(link.transform, Some(posed), "the pose along Arm:1, not the stored transform");
        assert_eq!(manifest.hierarchy.children[0].transform, Some(identity));
    }
}
