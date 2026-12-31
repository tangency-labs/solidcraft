//! A pattern of the bodies of whole components offers to pattern those components instead: a
//! component pattern places each again (one shared part, moved), where a body pattern copies
//! every body's geometry, which for a large assembly takes far longer and far more memory.
//! Mirror offers the same (#34438): mirrored bodies are not another placement of the component.

use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind, pick_depth};
use crate::selection::{BODIES, OCCURRENCES};
use crate::tool_form::Field;
use solidcraft_engine::{Sel, Session};
use std::collections::{BTreeMap, HashMap, HashSet};

/// What [`whole_placements`] said for one selection of one design.
/// Keyed on the session revision (which activating a component also moves: a pick's depth
/// follows the active component) and on the design itself, kept so that its address is not
/// reused by another.
#[derive(Clone, Debug)]
pub(crate) struct WholeCache {
    objects: Vec<Sel>,
    doc: std::sync::Arc<solidcraft_engine::doc::Document>,
    pub(crate) revision: u64,
    pub(crate) placements: Vec<Vec<u64>>,
}

/// The placements (occurrence paths, at the depth a component pick takes) whose bodies `objects`
/// are, all of them and nothing else: empty unless every object is a body of such a placement
/// and each of those placements is picked whole.
pub(crate) fn whole_placements(s: &Session, objects: &[Sel]) -> Vec<Vec<u64>> {
    let mut picked: HashSet<&str> = HashSet::with_capacity(objects.len());
    for o in objects {
        match o {
            Sel::Body { name } => {
                picked.insert(name.as_str());
            }
            _ => return Vec::new(),
        }
    }
    if picked.is_empty() || s.doc.occurrences.is_empty() {
        return Vec::new();
    }
    // Every body's placement at once: looking each up walks every body of the design.
    let model = s.model.state();
    let frames = s.placed_document().body_frames_with_source(&model);
    let paths: HashMap<&str, &[u64]> = frames.iter().map(|(world, _, _, path, _)| (world.as_str(), path.as_slice())).collect();
    let mut groups: BTreeMap<Vec<u64>, usize> = BTreeMap::new();
    for name in &picked {
        let Some(path) = paths.get(name) else { return Vec::new() };
        let depth = pick_depth(s, path);
        let path: Vec<u64> = path.iter().take(depth).copied().collect();
        if path.is_empty() {
            return Vec::new();
        }
        *groups.entry(path).or_default() += 1;
    }
    for (path, count) in &groups {
        let Ok(bodies) = s.occurrence_bodies_shared(path, true) else { return Vec::new() };
        if bodies.len() != *count || !bodies.iter().all(|b| picked.contains(b.as_str())) {
            return Vec::new();
        }
    }
    groups.into_keys().collect()
}

/// The placements the dialog's body objects are, worked out again only when they or the design
/// change.
fn cached_whole(d: &mut Dialog, s: &Session) -> Vec<Vec<u64>> {
    let objects = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
    if let Some(c) = &d.whole_components
        && c.revision == s.revision
        && std::sync::Arc::ptr_eq(&c.doc, &s.doc)
        && c.objects == objects
    {
        return c.placements.clone();
    }
    let placements = whole_placements(s, objects);
    d.whole_components = Some(WholeCache { objects: objects.to_vec(), doc: s.doc.clone(), revision: s.revision, placements: placements.clone() });
    placements
}

/// Under a pattern's or Mirror's Object Type: when its bodies are whole components, say so and
/// offer to pattern or mirror the components.
pub(crate) fn offer_row(d: &mut Dialog, host: &mut impl ToolBody, s: &Session) {
    if d.inputs.first().is_none_or(|i| i.accept != BODIES || i.items.is_empty()) {
        return;
    }
    let placements = cached_whole(d, s);
    if placements.is_empty() {
        return;
    }
    let mirror = matches!(d.kind, Kind::Mirror);
    let note = match (mirror, placements.len()) {
        (false, 1) => tr!("pattern.whole_component").to_string(),
        (false, n) => tr!("pattern.whole_components", count = &n.to_string()),
        (true, 1) => tr!("mirror.whole_component").to_string(),
        (true, n) => tr!("mirror.whole_components", count = &n.to_string()),
    };
    let button = if mirror { tr!("mirror.use_components") } else { tr!("pattern.use_components") };
    let mut use_components = false;
    host.show([Field::hint("component_note", &note), Field::action("use_components", button, true, &mut use_components)]);
    if use_components && let Some(inp) = d.inputs.first_mut() {
        let bodies = std::mem::replace(&mut inp.items, placements.into_iter().map(|path| Sel::Occurrence { path }).collect());
        inp.accept = OCCURRENCES;
        inp.label = "Components";
        // Switching back to Bodies restores the bodies.
        d.other_objects[0] = bodies;
        d.active = 0;
        d.error = None;
    }
}

/// Objects of a pattern picked as Bodies, as the placements they are when switched to
/// Components: each body as the placement a component pick there takes (a body of the design
/// itself, in no placement, is left out).
pub(crate) fn as_placements(s: &Session, objects: &[Sel]) -> Vec<Sel> {
    let model = s.model.state();
    let frames = s.placed_document().body_frames_with_source(&model);
    let paths: HashMap<&str, &[u64]> = frames.iter().map(|(world, _, _, path, _)| (world.as_str(), path.as_slice())).collect();
    let mut out: Vec<Sel> = Vec::new();
    for o in objects {
        let path = match o {
            Sel::Occurrence { path } => Some(path.clone()),
            Sel::Body { name } => paths.get(name.as_str()).map(|path| path.iter().take(pick_depth(s, path)).copied().collect()),
            _ => None,
        };
        if let Some(path) = path.filter(|p| !p.is_empty()) {
            let sel = Sel::Occurrence { path };
            if !out.contains(&sel) {
                out.push(sel);
            }
        }
    }
    out
}

/// The pattern components follow when feature `id` is picked for it (#39271): a hole stands for the one
/// pattern that copies it. Any other feature is itself, and the command says why it can't be followed.
pub(crate) fn pattern_to_follow(doc: &solidcraft_engine::doc::Document, id: u64) -> u64 {
    use solidcraft_engine::doc::{FeatureId, FeatureKind, can_follow_pattern};
    if doc.feature(id).is_none_or(|f| can_follow_pattern(doc, f).is_ok()) {
        return id;
    }
    let copies = |f: &&solidcraft_engine::doc::Feature| {
        matches!(&f.kind, FeatureKind::Pattern { features, .. } if features.contains(&FeatureId(id))) && can_follow_pattern(doc, f).is_ok()
    };
    let mut patterns = doc.features.iter().filter(copies);
    match (patterns.next(), patterns.next()) {
        (Some(only), None) => only.id,
        _ => id,
    }
}

/// A new pattern or Mirror opened on components selected in the Browser takes those components: its
/// Object Type starts as Components with them (#27872, #8400). Their bodies are kept for Bodies, so that
/// switching to it gives what the dialog used to open with. A selection that also holds bodies,
/// faces, edges or features opens as before, and so does an edit, which takes no components.
pub(crate) fn start_with_components(d: &mut Dialog, s: &Session, preselection: &[Sel]) {
    if !matches!(d.kind, Kind::PatternRect { .. } | Kind::PatternCirc { .. } | Kind::PathPattern { .. } | Kind::Mirror) || d.editing.is_some() {
        return;
    }
    let mixed = |x: &Sel| matches!(x, Sel::Body { .. } | Sel::Face { .. } | Sel::Edge { .. } | Sel::Vertex { .. } | Sel::Feature { .. });
    if preselection.iter().any(mixed) {
        return;
    }
    let mut placements: Vec<Sel> = Vec::new();
    let mut bodies: Vec<Sel> = Vec::new();
    for sel in preselection {
        let Sel::Occurrence { path } = sel else { continue };
        if path.is_empty() || placements.contains(sel) {
            continue;
        }
        placements.push(sel.clone());
        for name in s.occurrence_bodies(path, true).unwrap_or_default() {
            let body = Sel::Body { name };
            if !bodies.contains(&body) {
                bodies.push(body);
            }
        }
    }
    let Some(inp) = d.inputs.first_mut().filter(|i| i.accept == BODIES && i.items.is_empty()) else { return };
    if placements.is_empty() {
        return;
    }
    inp.accept = OCCURRENCES;
    inp.label = "Components";
    inp.items = placements;
    d.other_objects[0] = bodies;
}

/// What the pattern window asks for while its Type is Follow Pattern, for [`crate::tools::REGISTRATIONS`]: the
/// parts, the pattern that made their holes and the Type itself. Count and spacing are that pattern's.
pub(crate) fn follow_pattern_definition() -> Result<solidcraft_ui_intent::form::registration::Registration, String> {
    use solidcraft_ui_intent::NodeId;
    use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
    use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};

    let id = |path: &str| NodeId::new(path).map_err(|e| format!("{path}: {e}"));
    let pick = |label: &'static str| GeometryPick {
        label,
        prompt: "",
        help: "",
        active: false,
        filled: false,
        available: true,
        clearable: false,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    };
    let (parts, holes) = (pick("Components"), pick("ui.pattern_follow_input"));
    let (mut parts_out, mut holes_out, mut kind) = (PickOutcome::default(), PickOutcome::default(), 0);
    let fields = [
        Field::choice("pat_type", "Type", &mut kind, &["ui.pattern_type_follow"]),
        Field::accessory("pick_0", Accessory::GeometryPick(&parts, &mut parts_out)),
        Field::accessory("pick_1", Accessory::GeometryPick(&holes, &mut holes_out)),
    ];
    let named = |parameter| Input { parameter: Some(parameter), route: Route::System { reason: "the Browser and the History rename it" } };
    let no_body = |parameter| Input { parameter: Some(parameter), route: Route::System { reason: "placing components again makes no body" } };
    let inputs = [
        Input { parameter: None, route: Route::Panel(id("tool/pat_type")?) },
        Input {
            parameter: None,
            route: Route::PickGroup {
                field: id("tool/pick_0")?,
                role: id("components")?,
                parameters: &["components", "components[]", "occurrences[][]"],
            },
        },
        Input { parameter: Some("pattern"), route: Route::Pick(id("tool/pick_1")?) },
        named("name"),
        no_body("body_name"),
        no_body("body_names"),
        no_body("body_names[]"),
        no_body("participants"),
        no_body("participants[]"),
    ];
    let mode = Mode::bind(id("follow")?, &id("tool")?, &fields, &inputs, None)?;
    Ok(Registration::Interactive { command: "solid.pattern.follow", boundary: id("tool")?, modes: vec![mode], inventory: None })
}
