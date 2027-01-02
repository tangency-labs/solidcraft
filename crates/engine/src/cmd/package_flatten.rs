//! Package without history (#23179): a copy of a packaged design (every link already broken,
//! `component_extract::unlinked`) with its history flattened away, for sending the shape and not
//! how it was made.
//!
//! Each body of the design becomes one base feature in the component that owns it: an Import
//! feature holding its exact B-rep (native records when the body passes the checks, else STEP,
//! else, when STEP changes it, records that say what is wrong with it), or a Mesh Import feature
//! holding its mesh at the mesh exports' tolerance. Features, sketches, parameters,
//! configurations, standard-part recipes,
//! drawings and timeline folders go. Components, their placements and names, the bodies' names,
//! looks, materials and the assembly tree stay; joints stay with their face references moved to
//! the base features' faces, unless they hold a mesh body. Everything left out is named in the
//! reply, never dropped silently, but for the names of deleted features and earlier names of bodies:
//! those are not in the copy, and the reply does not repeat them. The design passed in is not changed.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_doc::motion::ContactSide;
use solidcraft_doc::{Document, FeatureKind, ModelBody};

use super::remove_history::{FrozenPayload, freeze_exact, moved, unchanged};
use crate::params::bad;
use crate::{Result, Session};

const CMD: &str = "file.package";
/// The most bodies one flattened copy takes: each is a base feature and a frozen B-rep or mesh.
const MAX_BODIES: usize = 20_000;

/// How a body is kept in the flattened copy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BodyKind {
    /// Its exact B-rep: measurable, usable for CAM and further modelling.
    #[default]
    Brep,
    /// One mesh at the mesh exports' tolerance: the lightest, with nothing exact to reverse.
    Mesh,
}

/// What [`flattened`] keeps each body as.
#[derive(Clone, Debug, Default)]
pub(crate) struct FlattenOptions {
    /// Every body not named in `bodies`.
    pub default: BodyKind,
    /// Per body, by name: overrides `default`. A name the design has no body for is refused.
    pub bodies: BTreeMap<String, BodyKind>,
    /// The mesh tolerance, as the mesh exports take it (`quality` or `chord`).
    pub quality: solidcraft_io::MeshQuality,
    /// Keep the assembly's joints and motion. None: kept unless a body is kept as a mesh.
    pub joints: Option<bool>,
}

/// The flattened copy and what became of the design's bodies.
pub(crate) struct Flattened {
    /// The copy: one base feature per body, no other history.
    pub session: Session,
    /// The bodies kept as exact B-rep, by name.
    pub breps: Vec<String>,
    /// The bodies kept as meshes, by name.
    pub meshes: Vec<String>,
    /// What the copy leaves out, one sentence each.
    pub left_out: Vec<String>,
}

/// A body's base feature in the copy, before it is added.
struct Base {
    name: String,
    component: u64,
    kind: FeatureKind,
    /// Its faces' old persistent names, each to the base feature's face it became (B-rep only).
    faces: Vec<(String, Option<usize>)>,
}

/// The base feature of body `b` kept as a mesh: a mesh body's own mesh, or the body exported as
/// one at `quality` (what the export could not keep goes to `left_out`).
fn mesh_base(s: &Session, b: &ModelBody, quality: solidcraft_io::MeshQuality, left_out: &mut Vec<String>) -> Result<FeatureKind> {
    let mesh = if b.body.is_mesh() {
        b.mesh()
    } else {
        let (mesh, notes) = solidcraft_io::export_mesh_noted(&b.body, quality).map_err(|e| bad(CMD, format!("{}: {e}", b.name)))?;
        left_out.extend(notes.into_iter().map(|n| format!("{}: {n}", b.name)));
        std::sync::Arc::new(mesh)
    };
    Ok(FeatureKind::MeshImport { file: b.name.clone(), meshes: vec![super::file::mesh_data(&s.doc, b, &mesh)] })
}

/// `s` (a packaged design: links broken) with its history flattened away; see the module notes.
pub(crate) fn flattened(s: &Session, opts: &FlattenOptions) -> Result<Flattened> {
    if !s.doc.links.is_empty() {
        return Err(bad(CMD, "the design still has links: break them (package it) before flattening"));
    }
    if s.doc.marker.is_some_and(|m| m < s.doc.features.len()) {
        return Err(bad(CMD, "the history marker is rolled back: move it to the end first"));
    }
    if let Some(r) = s.model.results.iter().find(|r| r.error.is_some()) {
        let why = r.error.clone().unwrap_or_default();
        return Err(bad(CMD, format!("{} fails ({why}): fix it first, so every body is what the design shows", r.name)));
    }
    let state = s.model.state();
    let bodies: Vec<&ModelBody> = state.bodies.iter().filter(|b| !b.envelope && b.source_name.is_none()).collect();
    if bodies.len() > MAX_BODIES {
        return Err(bad(CMD, format!("{} bodies is more than the {MAX_BODIES} a flattened copy takes", bodies.len())));
    }
    let names: BTreeSet<&str> = bodies.iter().map(|b| b.name.as_str()).collect();
    if let Some(unknown) = opts.bodies.keys().find(|n| !names.contains(n.as_str())) {
        return Err(bad(CMD, format!("no body `{unknown}`")));
    }
    let kind_of = |b: &ModelBody| if b.body.is_mesh() { BodyKind::Mesh } else { opts.bodies.get(&b.name).copied().unwrap_or(opts.default) };
    let any_mesh = bodies.iter().any(|b| kind_of(b) == BodyKind::Mesh);
    let keep_joints = opts.joints.unwrap_or(!any_mesh);

    let mut left_out = Vec::new();
    let mut bases = Vec::with_capacity(bodies.len());
    let (mut breps, mut meshes) = (Vec::new(), Vec::new());
    for b in &bodies {
        let component = s.doc.model_body_component(b);
        let base = match kind_of(b) {
            BodyKind::Brep => {
                let frozen = freeze_exact(s, b)?;
                let (step, records) = match frozen.payload {
                    FrozenPayload::Records(r) => (std::sync::Arc::from(""), Some(r)),
                    FrozenPayload::Step(st) => (st, None),
                };
                breps.push(b.name.clone());
                let faces = frozen.names.iter().cloned().zip(frozen.faces.iter().copied()).collect();
                Base {
                    name: b.name.clone(),
                    component,
                    kind: FeatureKind::Import { file: b.name.clone(), step, components: Vec::new(), skip: Vec::new(), records, body_index: None },
                    faces,
                }
            }
            BodyKind::Mesh => {
                meshes.push(b.name.clone());
                Base { name: b.name.clone(), component, kind: mesh_base(s, b, opts.quality, &mut left_out)?, faces: Vec::new() }
            }
        };
        bases.push(base);
    }

    let mut doc = flat_document(&s.doc, &names, &mut left_out);
    // Old face names to the base features' faces; a name two bodies share moves nowhere.
    let mut map: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut mesh_faces: BTreeSet<String> = BTreeSet::new();
    let taken = |doc: &Document, n: &str| doc.features.iter().any(|f| f.name == n);
    for (base, b) in bases.into_iter().zip(&bodies) {
        let name = if taken(&doc, &base.name) { solidcraft_doc::copy_name(&base.name, |c| taken(&doc, c)) } else { base.name.clone() };
        let id = doc.add_feature(base.kind, Some(&name))?;
        if let Some(f) = doc.feature_mut(id) {
            f.component = base.component;
            f.body_names = vec![base.name.clone()];
        }
        if base.faces.is_empty() {
            mesh_faces.extend(solidcraft_doc::naming::face_names(b).iter().filter(|n| !n.is_empty()).cloned());
        }
        for (old, face) in base.faces {
            if old.is_empty() {
                continue;
            }
            let new = face.map(|i| format!("F{id}:face:{i}"));
            map.entry(old).and_modify(|previous| *previous = None).or_insert(new);
        }
    }
    let map: BTreeMap<String, Option<String>> = map.into_iter().filter(|(_, new)| new.is_some()).collect();
    let (none, none_bodies) = (BTreeMap::new(), BTreeMap::new());
    let rename = |text: &str| -> Option<String> {
        if map.is_empty() || !text.contains(':') || text.len() > 64 * 1024 {
            return None;
        }
        if solidcraft_doc::remap_topology(text, &none, &none_bodies) != text {
            return None;
        }
        solidcraft_doc::remap_topology_faces(text, &none, &none_bodies, &map).ok().filter(|new| new != text)
    };
    for face in &mut doc.appearances.faces {
        if let Some(new) = face.name.as_deref().and_then(rename) {
            face.name = Some(new);
        }
    }
    for target in doc.print_faces.values_mut() {
        moved(target, &rename)?;
    }
    if keep_joints {
        // A joint on a mesh body's face has no exact face to hold to.
        let on_mesh = |j: &solidcraft_doc::joints::Joint| {
            let text = serde_json::to_string(j).unwrap_or_default();
            mesh_faces.iter().any(|n| text.contains(n.as_str()))
        };
        let dropped: Vec<String> = doc.assembly.joints.iter().filter(|j| on_mesh(j)).map(|j| j.name.clone()).collect();
        if !dropped.is_empty() {
            let ids: BTreeSet<u64> = doc.assembly.joints.iter().filter(|j| on_mesh(j)).map(|j| j.id).collect();
            doc.assembly.joints.retain(|j| !ids.contains(&j.id));
            left_out.push(format!("joints on a body kept as a mesh: {}", dropped.join(", ")));
        }
        moved(&mut doc.assembly, &rename)?;
    } else if !doc.assembly.joints.is_empty() || !doc.assembly.links.is_empty() {
        let n = doc.assembly.joints.len();
        doc.assembly = Default::default();
        left_out.push(format!("the assembly's {n} joints and their motion"));
    }

    let mut out = Session::opened_validating(doc, None, s.validation());
    out.path = s.path.clone();
    let failing: Vec<String> = out.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{} ({e})", r.name))).take(5).collect();
    if !failing.is_empty() {
        return Err(bad(CMD, format!("the flattened bodies do not build: {}", failing.join("; "))));
    }
    // Every B-rep body comes back as it was; a mesh is a mesh of it.
    let built = out.model.state();
    for b in &bodies {
        let Some(now) = built.body(&b.name) else {
            return Err(bad(CMD, format!("{} is not built in the flattened copy", b.name)));
        };
        if kind_of(b) == BodyKind::Brep && !unchanged(b, now)? {
            return Err(bad(CMD, format!("{}'s B-rep does not come back the same in the flattened copy", b.name)));
        }
    }
    Ok(Flattened { session: out, breps, meshes, left_out })
}

/// `doc` without its history: no features, sketches, parameters, configurations, links,
/// standard-part or gear recipes, drawings or timeline folders. What else it held that only the history
/// meant is named in `left_out`. `bodies`: the bodies the copy keeps.
fn flat_document(doc: &Document, bodies: &BTreeSet<&str>, left_out: &mut Vec<String>) -> Document {
    let mut flat = doc.clone();
    for body in bodies {
        flat.keep_material_in_force(body);
    }
    flat.features.clear();
    flat.marker = None;
    flat.params.clear();
    flat.text_params.clear();
    flat.user_parameter_groups = Default::default();
    flat.param_comments.clear();
    flat.favorites.clear();
    flat.configs = Default::default();
    flat.parts.clear();
    flat.gears.clear();
    flat.links.clear();
    flat.linked_bodies_left_out = false;
    flat.timeline_groups.clear();
    flat.plane_extents.clear();
    flat.browser_groups.clear();
    // Names only the history knew: of deleted steps, and of bodies as they were called before. Nothing
    // in the copy refers to them, and sent along they tell what the design was made from (#39588).
    flat.deleted_feature_names.clear();
    flat.reserved_body_names.clear();
    flat.first_box_picks.clear();
    flat.joins_saved_as_one.clear();
    flat.kept_faces.clear();
    let keep = |b: &String| bodies.contains(b.as_str());
    // A numbered name (`Body3`) of a body that is gone is free again, for the next body made in the
    // copy: nothing kept may wait for it by that name.
    let gone = |b: &str| solidcraft_doc::is_counted_body_name(b) && !bodies.contains(b);
    flat.body_components.retain(|b, _| keep(b));
    flat.body_offsets.retain(|b, _| keep(b));
    flat.materials.retain(|b, _| keep(b));
    flat.file_materials.retain(|b, _| keep(b));
    flat.plastic.assigned.retain(|b, _| keep(b));
    flat.plugin_screens.retain(|_, face| keep(&face.body));
    flat.print_faces.retain(|b, _| keep(b));
    flat.collision_shapes.retain(|b, _| keep(b));
    flat.body_visual_styles.retain(|b, _| keep(b));
    flat.edgeless_bodies.retain(keep);
    flat.triangle_edge_bodies.retain(keep);
    flat.massless_bodies.retain(keep);
    flat.body_masses.retain(|b, _| keep(b));
    flat.appearances.bodies.retain(|b, _| keep(b));
    flat.appearances.faces.retain(|f| keep(&f.body));
    flat.identification.bodies.retain(|b, _| keep(b));
    // The root's and the components' stay: the assembly goes along.
    let colored = std::mem::take(&mut flat.identification.features).len();
    if colored > 0 {
        left_out.push(format!("the identification colours of {colored} feature{}", if colored == 1 { "" } else { "s" }));
    }
    flat.browser_order.retain(|key, _| key.ends_with("/bodies") || key.ends_with("/components"));
    for (_, order) in flat.browser_order.iter_mut().filter(|(key, _)| key.ends_with("/bodies")) {
        order.retain(|e| e.as_item().is_some_and(|b| bodies.contains(b)));
    }
    flat.browser_order.retain(|_, order| !order.is_empty());
    for selection in &mut flat.named_selections {
        selection.items.retain(|item| {
            let key = match item.get("type").and_then(serde_json::Value::as_str) {
                Some("body") => "name",
                Some("face" | "edge") => "body",
                _ => return true,
            };
            !item.get(key).and_then(serde_json::Value::as_str).is_some_and(gone)
        });
    }
    let side_gone = |side: &ContactSide| match side {
        ContactSide::Body(b) => gone(b),
        ContactSide::GoneBody(_) => true,
        ContactSide::Occurrence(_) => false,
    };
    flat.assembly.intended_contacts.retain(|c| !side_gone(&c.a) && !side_gone(&c.b));
    // The file a scan was read from is a path on the sender's computer.
    for cloud in &mut flat.point_clouds {
        cloud.source.clear();
    }
    let v = &mut flat.visibility;
    v.hidden_sketches.clear();
    v.hidden_sketch_copies.clear();
    v.shown_sketches.clear();
    v.hidden_profiles.clear();
    v.shown_dimensions.clear();
    v.hidden_bodies.retain(keep);
    v.locked_bodies.retain(keep);
    if !doc.drawings.is_empty() {
        let names: Vec<&str> = doc.drawings.iter().map(|d| d.name.as_str()).collect();
        left_out.push(format!("the drawings ({}): they are views of the history", names.join(", ")));
        flat.drawings.clear();
    }
    if !doc.canvases.is_empty() {
        left_out.push(format!("{} canvases (reference images)", doc.canvases.len()));
        flat.canvases.clear();
    }
    if !doc.welds.is_empty() {
        left_out.push(format!("{} weld symbols", doc.welds.len()));
        flat.welds.clear();
        flat.weld_sequence.clear();
    }
    if !doc.measurements.is_empty() {
        left_out.push(format!("{} kept measurements: their faces and edges are named by the history", doc.measurements.len()));
        flat.measurements.clear();
    }
    if !doc.design_notes.entries.is_empty() {
        left_out.push("the Assistant's saved notes: they are about the history".into());
    }
    flat.design_notes = Default::default();
    if !doc.plugin_data.is_empty() {
        let plugins: BTreeSet<&str> = doc.plugin_data.keys().filter_map(|k| k.split('/').next()).collect();
        left_out.push(format!("plugin data ({})", plugins.into_iter().collect::<Vec<_>>().join(", ")));
        flat.plugin_data.clear();
    }
    if !doc.markup_images.is_empty() {
        left_out.push(format!("{} review markup pictures", doc.markup_images.len()));
        flat.markup_images.clear();
    }
    // What a newer SolidCraft saved and this one can't read may be anything, history too. Without it
    // the copy is a design of this version's format.
    if let Some(file) = flat.newer_file.take() {
        if !file.not_understood.is_empty() || !file.parts.is_empty() {
            left_out.push("what a newer SolidCraft saved in the design and this version can't read".into());
        }
        flat.format = solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT);
        flat.format_pending = solidcraft_doc::format::pending_names();
    }
    flat
}
