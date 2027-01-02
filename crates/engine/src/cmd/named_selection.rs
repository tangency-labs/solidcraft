//! Named selections (#18716): a selection kept in the design under a name, so many items (the
//! parts of an imported board, the tiles of a floor) can be selected again in one click and then
//! hidden, coloured or moved together. Kept in the design like named views: saved, and each
//! change is an undo step; applying one only changes the selection.

use serde_json::{Value, json};

use super::CommandSpec;
use crate::cut_face::NOT_KEPT;
use crate::params::{bad, vec3};
use crate::schema::named_selection::{
    SelectionApplied, SelectionApplyParams, SelectionDeleteParams, SelectionDeleted, SelectionEntry, SelectionListParams, SelectionListResult,
    SelectionRenameParams, SelectionRenamed, SelectionSaveParams, SelectionSaved, SelectionUpdateParams, SelectionUpdated,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Sel, Session};

const SAVE_CONTRACT: TypedContract<SelectionSaveParams> = TypedContract::new();
const APPLY_CONTRACT: TypedContract<SelectionApplyParams> = TypedContract::new();
const UPDATE_CONTRACT: TypedContract<SelectionUpdateParams> = TypedContract::new();
const RENAME_CONTRACT: TypedContract<SelectionRenameParams> = TypedContract::new();
const DELETE_CONTRACT: TypedContract<SelectionDeleteParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<SelectionListParams> = TypedContract::new();

/// The most named selections a design keeps, and the most items one holds.
const MAX_SELECTIONS: usize = 1000;
const MAX_ITEMS: usize = 10_000;
/// The longest name, in characters, once surrounding spaces are cut.
const MAX_NAME_CHARS: usize = 128;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("named_selection.save", "Save Named Selection", crate::checked!("named_selection.save", save))
        .icon("select")
        .contract(&SAVE_CONTRACT)
        .output(output_schema_for::<SelectionSaved>)
        .params("name?; items?: [as select.set takes them] (default: the current selection) → {selection, count}. Features take one as `edges` or `faces`: {\"selection\": name}"),
    CommandSpec::new("named_selection.apply", "Select Named Selection", crate::checked!("named_selection.apply", apply))
        .icon("select")
        .noundo()
        .contract(&APPLY_CONTRACT)
        .output(output_schema_for::<SelectionApplied>)
        .params("selection: name → {selected, skipped}: its items become the selection; items that no longer exist are skipped"),
    CommandSpec::new("named_selection.update", "Update Named Selection", crate::checked!("named_selection.update", update))
        .icon("select")
        .contract(&UPDATE_CONTRACT)
        .output(output_schema_for::<SelectionUpdated>)
        .params(
            "selection: name; items?: [as select.set takes them] (default: the current selection); add?: bool (default false: they replace the items; true: they join them) → {selection, count, rebuilt?, warnings?, failing?}: the features that take their edges or faces from it are rebuilt with it, in the same undo step",
        ),
    CommandSpec::new("named_selection.rename", "Rename Named Selection", crate::checked!("named_selection.rename", rename))
        .icon("rename")
        .contract(&RENAME_CONTRACT)
        .output(output_schema_for::<SelectionRenamed>)
        .params("selection: name, name"),
    CommandSpec::new("named_selection.delete", "Delete Named Selection", crate::checked!("named_selection.delete", delete))
        .icon("delete")
        .contract(&DELETE_CONTRACT)
        .output(output_schema_for::<SelectionDeleted>)
        .params("selection: name (its items stay in the design) → {deleted, unlinked?: the features that took their edges or faces from it, which keep them as normal picks}"),
    CommandSpec::new("named_selection.list", "List Named Selections", crate::checked!("named_selection.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<SelectionListResult>)
        .doc_only()
        .params(
            "no parameters → selections: [{name, items: [as select.set takes them], generated?, used_by?: [{feature, name}]}], the design's named selections in the order they were made. Read-only",
        ),
];

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The items a save or update keeps: those given, or the current selection's model items
/// (placements, bodies, faces, edges and features; sketch geometry and drawing items are left
/// out, as they only mean something while their sketch or drawing is open).
fn items_of(s: &Session, p: &Value, cmd: &str) -> Result<Vec<Value>> {
    let items: Vec<Value> = match p.get("items") {
        Some(Value::Array(items)) => items.clone(),
        Some(_) => return Err(bad(cmd, "`items` must be a list")),
        None => s
            .selection
            .iter()
            .filter(|x| matches!(x, Sel::Occurrence { .. } | Sel::Body { .. } | Sel::Face { .. } | Sel::Edge { .. } | Sel::Feature { .. }))
            .filter_map(|x| serde_json::to_value(x).ok())
            .collect(),
    };
    if items.is_empty() {
        let cut = p.get("items").is_none() && s.selection.iter().any(|x| x.cut().is_some());
        return Err(bad(cmd, if cut { NOT_KEPT } else { "nothing to keep: select something first, or give `items`" }));
    }
    if items.len() > MAX_ITEMS {
        return Err(bad(cmd, format!("a named selection holds at most {MAX_ITEMS} items")));
    }
    for (k, it) in items.iter().enumerate() {
        held_by_a_file(it).map_err(|why| bad(cmd, format!("item {}: {why}", k + 1)))?;
    }
    let items = items.into_iter().map(|it| completed(s, it, cmd)).collect::<Result<Vec<_>>>()?;
    for (k, it) in items.iter().enumerate() {
        selectable(s, it).map_err(|why| bad(cmd, format!("item {}: {why}", k + 1)))?;
    }
    // An item given twice is kept once, as `select.set` selects it once (#41338).
    let mut listed = std::collections::HashSet::new();
    let items = items.into_iter().filter(|it| listed.insert(selected_as(s, it))).collect();
    Ok(with_references(s, items))
}

/// What `select.set` makes of an item, as text to compare items by; the item itself where it makes
/// nothing of it (one marked `gone`, whose body's name another body may have now).
fn selected_as(s: &Session, item: &Value) -> String {
    if item.get("gone").and_then(Value::as_bool) == Some(true) {
        return item.to_string();
    }
    let mut probe = item.clone();
    if let Some(o) = probe.as_object_mut() {
        o.remove("made_by");
    }
    super::edit::selection_item(s, probe).ok().and_then(|sel| serde_json::to_string(&sel).ok()).unwrap_or_else(|| item.to_string())
}

/// An item is kept only when `select.set` would take it now, so applying the selection later does
/// not skip it for what was wrong when it was saved: a type that is no item, a body that is not
/// there, a placement that is not there, a drawing object that is not in the drawing open. An
/// item an earlier apply marked `gone` is kept as it is.
fn selectable(s: &Session, item: &Value) -> std::result::Result<(), String> {
    if item.get("gone").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let mut probe = item.clone();
    if let Some(o) = probe.as_object_mut() {
        o.remove("made_by");
        o.remove("gone");
    }
    match super::edit::selection_item(s, probe).map_err(|e| e.to_string())? {
        Sel::Occurrence { path } => s.occurrence_bodies(&path, true).map(|_| ()).map_err(|e| e.to_string()),
        // Only an object of the drawing open is one `select.set` takes.
        Sel::Drawing { drawing, object } if s.selectable_in_drawing(drawing, object) => Ok(()),
        Sel::Drawing { .. } => Err("an object of a drawing that is not open, or one that drawing does not have".to_string()),
        Sel::CutFace { .. } | Sel::CutEdge { .. } | Sel::CutVertex { .. } => Err(NOT_KEPT.to_string()),
        other => match other.body_name() {
            Some(name) if s.world_state().map_err(|e| e.to_string())?.body(name).is_none() => Err(format!("no body `{name}`")),
            _ => Ok(()),
        },
    }
}

/// How deep an item's values may nest: a selection item nests 3 deep, and a design file holds
/// 64 levels in all.
const MAX_ITEM_DEPTH: usize = 16;

/// An item is kept as it is given, so it must be one a design file can hold: numbers within
/// the file's range and values not nested too deep. Kept, an item past either made a design
/// that could not be saved.
fn held_by_a_file(item: &Value) -> std::result::Result<(), String> {
    let mut stack = vec![(item, 1usize)];
    while let Some((value, depth)) = stack.pop() {
        if depth > MAX_ITEM_DEPTH {
            return Err(format!("its values are nested more than {MAX_ITEM_DEPTH} deep"));
        }
        match value {
            Value::Number(n) if n.is_f64() => {
                let x = n.as_f64().unwrap_or(f64::INFINITY);
                if !x.is_finite() || x.abs() > solidcraft_doc::format::MAX_REAL {
                    return Err(format!("the number {x} is past what a design file holds ({:e} in size)", solidcraft_doc::format::MAX_REAL));
                }
            }
            Value::Array(values) => stack.extend(values.iter().map(|v| (v, depth + 1))),
            Value::Object(map) => stack.extend(map.values().map(|v| (v, depth + 1))),
            _ => {}
        }
    }
    Ok(())
}

/// A face or edge given by only its index or only a point, completed as `select.set` would pick
/// it, so it can be named below; anything else as given.
fn completed(s: &Session, it: Value, cmd: &str) -> Result<Value> {
    let partial = matches!(it.get("type").and_then(Value::as_str), Some("face" | "edge")) && (it.get("index").is_none() || it.get("point").is_none());
    if !partial {
        return Ok(it);
    }
    let sel = super::edit::selection_item(s, it).map_err(|e| bad(cmd, e.to_string()))?;
    serde_json::to_value(sel).map_err(|e| bad(cmd, e.to_string()))
}

/// Each body, face and edge kept with the feature that made its body (`made_by`), so applying
/// does not select another body given the name after this one was deleted; each face and edge
/// of a solid also keeps its persistent name (what made it, see `naming`), so applying finds the
/// same face after an edit renumbers the body's faces rather than whichever face now has the
/// saved index.
fn with_references(s: &Session, items: Vec<Value>) -> Vec<Value> {
    let Ok(state) = s.world_state() else { return items };
    items
        .into_iter()
        .map(|mut it| {
            let kind = it.get("type").and_then(Value::as_str).unwrap_or_default();
            let body_key = match kind {
                "body" => "name",
                "face" | "edge" => "body",
                _ => return it,
            };
            let Some(b) = it.get(body_key).and_then(Value::as_str).and_then(|b| state.body(b)) else { return it };
            let index = it.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok());
            let name = match (kind, index, it.get("point")) {
                (_, _, None) => None,
                _ if b.body.is_mesh() || it.get("name").is_some() => None,
                ("face", Some(i), Some(p)) => vec3(p).and_then(|p| b.picked_face_name(i, p)),
                ("edge", Some(i), Some(p)) => vec3(p).and_then(|p| b.picked_edge_name(i, p)),
                _ => None,
            };
            if let Some(o) = it.as_object_mut() {
                o.insert("made_by".into(), Value::from(b.feature));
                if let Some(name) = name {
                    o.insert("name".into(), Value::String(name));
                }
            }
            it
        })
        .collect()
}

/// The item to select for a saved one (`None`: it is gone). A body, face or edge whose body name
/// now belongs to a body another feature made is gone, as is one marked `gone` (another body was
/// renamed to its name after it went, see `Document::rename_body_keys`). A named face or edge is found again by
/// its name near its saved point; one of a solid with no name has nothing to be found by, and is
/// gone too. A face or edge of a mesh body, and anything else, is selected as saved.
fn found(state: &solidcraft_doc::ModelState, mut it: Value) -> Option<Value> {
    let kind = it.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    let body_key = match kind.as_str() {
        "body" => "name",
        "face" | "edge" => "body",
        _ => return Some(it),
    };
    if it.get("gone").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let made_by = it.as_object_mut().and_then(|o| o.remove("made_by"));
    let body_name = it.get(body_key).and_then(Value::as_str)?.to_string();
    let b = state.body(&body_name)?;
    if made_by.is_some_and(|f| f.as_u64() != Some(b.feature)) {
        return None;
    }
    if kind == "body" {
        return Some(it);
    }
    let Some(name) = it.get("name").and_then(Value::as_str) else {
        return b.body.is_mesh().then_some(it);
    };
    let near: solidcraft_kernel::api::record::Vec3 = serde_json::from_value(it.get("point")?.clone()).ok()?;
    if kind == "face" {
        // A point that picks this face again: once the face has moved off the saved point, its
        // nearest point is on an edge, which the face beside it shares.
        let (index, point) = solidcraft_doc::naming::face_pick_on_body(state, &body_name, name, near)?;
        Some(json!({"type": "face", "body": body_name, "index": index, "point": point}))
    } else {
        let point = solidcraft_doc::naming::find_edge(b, name, near).ok()?;
        Some(json!({"type": "edge", "body": body_name, "point": point}))
    }
}

/// Whether a saved item names a timeline feature (a feature, or a construction plane, point or
/// axis picked with its feature id) that is no longer in the design.
fn feature_is_gone(s: &Session, it: &Value) -> bool {
    let id = match it.get("type").and_then(Value::as_str) {
        Some("feature") => it.get("id"),
        Some("plane" | "construction_point" | "axis") => it.get("feature"),
        _ => None,
    };
    id.and_then(Value::as_u64).is_some_and(|id| s.doc.feature(id).is_none())
}

impl Session {
    /// Selections that can name STEP faces. A mixed selection is never exported in part.
    pub fn named_face_selections(&self) -> impl Iterator<Item = &solidcraft_doc::NamedSelection> {
        self.doc
            .named_selections
            .iter()
            .filter(|group| !group.items.is_empty() && group.items.iter().all(|item| item.get("type").and_then(Value::as_str) == Some("face")))
    }

    /// Selections of edges only, which a feature can take its edges from.
    pub fn named_edge_selections(&self) -> impl Iterator<Item = &solidcraft_doc::NamedSelection> {
        self.doc
            .named_selections
            .iter()
            .filter(|group| !group.items.is_empty() && group.items.iter().all(|item| item.get("type").and_then(Value::as_str) == Some("edge")))
    }

    /// The edges and faces of the named selection `name` that are in the model now, as picks,
    /// without changing the live selection.
    pub fn named_selection_picks(&self, name: &str) -> Vec<Sel> {
        let (Some(held), Ok(state)) = (self.doc.named_selections.iter().find(|x| x.name == name), self.world_state()) else { return Vec::new() };
        let picks = held.items.iter().filter_map(|item| super::edit::selection_item(self, found(&state, item.clone())?).ok());
        picks.filter(|sel| matches!(sel, Sel::Edge { .. } | Sel::Face { .. })).collect()
    }

    /// Why the feature a window makes, or edits (`edited`), can't take its edges or faces from the
    /// named selection `name`, such as an item that a later feature makes. `None` when it can, or
    /// when the items are only gone.
    pub fn named_selection_refusal(&self, name: &str, what: solidcraft_doc::LinkablePicks, edited: Option<u64>) -> Option<String> {
        super::linked_picks::refusal(self, name, what, edited)
    }
}

/// Resolve the same references as Apply, without changing the live selection. Read the
/// current persistent name after resolution: a rebuild may have renumbered the faces.
pub(super) fn step_face_names(
    s: &Session,
    bodies: &[String],
    asked: &crate::schema::file::NamedSelectionsParam,
    names: &mut solidcraft_io::StepFaceNames,
) -> Result<()> {
    resolve_face_names(s, "file.export_step", bodies, asked, names).map(|_| ())
}

fn apply_face_selection_group(
    state: &solidcraft_doc::ModelState,
    cmd: &str,
    bodies: &[String],
    group: &solidcraft_doc::NamedSelection,
    names: &mut solidcraft_io::FaceNames,
) -> Result<bool> {
    let mut touched = false;
    for item in &group.items {
        let missing = || bad(cmd, format!("a face in named selection `{}` is missing or is not a solid face. Update the selection", group.name));
        let body = item.get("body").and_then(Value::as_str).ok_or_else(missing)?;
        if !bodies.is_empty() && !bodies.iter().any(|b| b == body) {
            continue;
        }
        let placed = state.body(body).filter(|b| !b.body.is_mesh()).ok_or_else(missing)?;
        let face = found(state, item.clone()).ok_or_else(missing)?;
        let index = face.get("index").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or_else(missing)?;
        let refs = solidcraft_doc::naming::face_names(placed);
        let reference = refs.get(index).ok_or_else(missing)?;
        let by_face = names.entry(body.to_owned()).or_default();
        if let Some(other) = by_face.insert(reference.clone(), group.name.clone())
            && other != group.name
        {
            let kind = if cmd == "file.export_step" { "STEP" } else { "export" };
            return Err(bad(cmd, format!("face {reference} on {body} has two {kind} names, `{other}` and `{}`. Choose one name", group.name)));
        }
        touched = true;
    }
    Ok(touched)
}

/// Resolve saved face-only selections onto `bodies` (all bodies when empty), inserting
/// `(body -> persistent_face_ref -> selection_name)` into `names` and returning the ordered
/// selection names that contributed at least one face.
pub(super) fn resolve_face_names(
    s: &Session,
    cmd: &str,
    bodies: &[String],
    asked: &crate::schema::file::NamedSelectionsParam,
    names: &mut solidcraft_io::FaceNames,
) -> Result<Vec<String>> {
    let state = s.world_state()?;
    match asked {
        crate::schema::file::NamedSelectionsParam::Flag(false) => Ok(Vec::new()),
        crate::schema::file::NamedSelectionsParam::Flag(true) => {
            let mut ordered = Vec::new();
            for group in s.named_face_selections() {
                if apply_face_selection_group(&state, cmd, bodies, group, names)? {
                    ordered.push(group.name.clone());
                }
            }
            if ordered.is_empty() {
                return Err(bad(cmd, "no named selection of faces on the bodies to export"));
            }
            Ok(ordered)
        }
        crate::schema::file::NamedSelectionsParam::Names(list) => {
            if list.0.is_empty() {
                return Err(bad(cmd, "`named_selections` must be true, false or a non-empty list of selection names"));
            }
            let mut ordered = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for raw_name in &list.0 {
                let sel_name = raw_name.trim();
                if !seen.insert(sel_name) {
                    continue;
                }
                let group =
                    s.doc.named_selections.iter().find(|g| g.name == sel_name).ok_or_else(|| bad(cmd, format!("no named selection `{sel_name}`")))?;
                if group.items.is_empty() || !group.items.iter().all(|it| it.get("type").and_then(Value::as_str) == Some("face")) {
                    return Err(bad(
                        cmd,
                        format!("named selection `{}` holds items that are not faces; face group export takes face-only selections", group.name),
                    ));
                }
                if !apply_face_selection_group(&state, cmd, bodies, group, names)? {
                    return Err(bad(cmd, format!("named selection `{}` has no faces on the bodies to export", group.name)));
                }
                ordered.push(group.name.clone());
            }
            Ok(ordered)
        }
    }
}

/// Enrich [`solidcraft_io::WrittenSolidGroup`] entries with exact integrated B-rep surface areas
/// (scaled into squared output length units, or `None` when any contributing body is a mesh body).
pub(super) fn solid_group_reports(
    state: &solidcraft_doc::ModelState,
    groups: Vec<solidcraft_io::WrittenSolidGroup>,
    mm_per_unit: f64,
) -> Vec<crate::schema::file::SolidGroupReport> {
    let area_scale = mm_per_unit * mm_per_unit;
    groups
        .into_iter()
        .map(|g| {
            let mut exact_mm2 = (!g.source_faces.is_empty()).then_some(0.0_f64);
            for (body_name, face_idx) in &g.source_faces {
                let face_area = state.body(body_name).filter(|b| !b.body.is_mesh()).and_then(|b| b.body.face_area(*face_idx).ok().flatten());
                match (exact_mm2, face_area) {
                    (Some(acc), Some(a)) => exact_mm2 = Some(acc + a),
                    _ => {
                        exact_mm2 = None;
                        break;
                    }
                }
            }
            let exact_area = exact_mm2.map(|a| if mm_per_unit == 1.0 { a } else { a / area_scale });
            crate::schema::file::SolidGroupReport {
                name: g.name,
                label: g.label,
                unnamed: g.unnamed,
                faces: g.faces,
                triangles: g.triangle_count,
                mesh_area: g.mesh_area,
                exact_area,
            }
        })
        .collect()
}

/// What the items are, in words: "3 components, 2 bodies, 1 face".
fn summary(s: &Session, items: &[Value]) -> String {
    // components, bodies, faces, edges, sketches, features, other
    let mut n = [0usize; 7];
    for it in items {
        let k = match it.get("type").and_then(Value::as_str) {
            Some("occurrence") => 0,
            Some("body") => 1,
            Some("face") => 2,
            Some("edge") => 3,
            Some("feature")
                if it
                    .get("id")
                    .and_then(Value::as_u64)
                    .and_then(|id| s.doc.feature(id))
                    .is_some_and(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })) =>
            {
                4
            }
            Some("feature") => 5,
            _ => 6,
        };
        n[k] += 1;
    }
    let words = [
        ("component", "components"),
        ("body", "bodies"),
        ("face", "faces"),
        ("edge", "edges"),
        ("sketch", "sketches"),
        ("feature", "features"),
        ("item", "items"),
    ];
    n.iter()
        .zip(words)
        .filter(|(c, _)| **c > 0)
        .map(|(c, (one, many))| format!("{c} {}", if *c == 1 { one } else { many }))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The default name for the `k`th selection holding `what`.
fn default_name(k: usize, what: &str) -> String {
    format!("Selection{k} – {what}")
}

/// The number in a name in the default form ("Selection3 – 4 faces").
fn default_number(name: &str) -> Option<usize> {
    let (head, _) = name.split_once(" – ")?;
    head.strip_prefix("Selection")?.parse().ok()
}

fn index_of(s: &Session, name: &str, cmd: &str) -> Result<usize> {
    s.doc.named_selections.iter().position(|x| x.name == name).ok_or_else(|| bad(cmd, format!("no named selection `{name}`")))
}

fn save(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "named_selection.save";
    let items = items_of(s, p, cmd)?;
    if s.doc.named_selections.len() >= MAX_SELECTIONS {
        return Err(bad(cmd, "too many named selections"));
    }
    let taken = |n: &str| s.doc.named_selections.iter().any(|x| x.name == n);
    let (name, generated) = match p.get("name").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) if n.chars().count() > MAX_NAME_CHARS => return Err(bad(cmd, "`name` is too long")),
        Some(n) if taken(n) => return Err(bad(cmd, format!("another named selection is called `{n}`"))),
        Some(n) => (n.to_string(), false),
        None => {
            let what = summary(s, &items);
            ((s.doc.named_selections.len() + 1..).map(|k| default_name(k, &what)).find(|n| !taken(n)).unwrap_or_default(), true)
        }
    };
    let count = items.len();
    s.doc_mut().named_selections.push(solidcraft_doc::NamedSelection { name: name.clone(), items, generated });
    reply(cmd, SelectionSaved { selection: name, count, param_warnings: Vec::new() })
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "named_selection.apply";
    let name = p.get("selection").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`selection` must be a name"))?;
    let items = s.doc.named_selections.get(index_of(s, name, cmd)?).map(|x| x.items.clone()).unwrap_or_default();
    s.clear_selection();
    // One item at a time, so an item that is gone (a deleted body or placement, a face an edit
    // removed) is skipped and the rest are still selected.
    let state = s.world_state()?;
    let mut skipped = 0;
    for it in items {
        let picked = (if feature_is_gone(s, &it) { None } else { found(&state, it) })
            .map(|it| super::edit::select_set(s, &json!({"items": [it], "add": true})));
        if !matches!(picked, Some(Ok(_))) {
            skipped += 1;
        }
    }
    s.refresh_display();
    reply(cmd, SelectionApplied { selection: name.to_string(), selected: s.selection.len(), skipped, param_warnings: Vec::new() })
}

/// Name selection `i` `name`, for the features that take their picks from it too.
fn set_name(s: &mut Session, i: usize, name: &str) {
    let doc = s.doc_mut();
    let Some(x) = doc.named_selections.get_mut(i) else { return };
    let old = std::mem::replace(&mut x.name, name.to_string());
    for f in doc.features.iter_mut().filter(|f| f.pick_selection.as_ref() == Some(&old)) {
        f.pick_selection = Some(name.to_string());
    }
}

fn update(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "named_selection.update";
    let name = p.get("selection").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`selection` must be a name"))?.to_string();
    let i = index_of(s, &name, cmd)?;
    let mut items = items_of(s, p, cmd)?;
    if p.get("add").and_then(Value::as_bool) == Some(true) {
        // Those it has stay as they were picked: an edge its chamfer has cut away is on no body now.
        let held = s.doc.named_selections.get(i).map(|x| x.items.clone()).unwrap_or_default();
        let same = |a: &Value, b: &Value| {
            let named = |it: &Value| Some((it.get("type")?.clone(), it.get("body")?.clone(), it.get("name")?.clone()));
            named(a).map_or_else(|| selected_as(s, a) == selected_as(s, b), |a| named(b) == Some(a))
        };
        items.retain(|it| !held.iter().any(|old| old.get("gone").and_then(Value::as_bool) != Some(true) && same(old, it)));
        items.splice(0..0, held);
        if items.len() > MAX_ITEMS {
            return Err(bad(cmd, format!("a named selection holds at most {MAX_ITEMS} items")));
        }
    }
    let count = items.len();
    // A name SolidCraft made says what the selection holds, so it follows the update (keeping
    // its number) unless another selection already has the new name. A name the user typed
    // stays, even one in the same shape ("Selection7 – 2 faces").
    let generated = s.doc.named_selections.get(i).is_some_and(|x| x.generated);
    let renamed = default_number(&name)
        .filter(|_| generated)
        .map(|k| default_name(k, &summary(s, &items)))
        .filter(|n| !s.doc.named_selections.iter().enumerate().any(|(j, x)| j != i && x.name == *n));
    if let Some(x) = s.doc_mut().named_selections.get_mut(i) {
        x.items = items;
    }
    let name = match renamed {
        Some(new) => {
            set_name(s, i, &new);
            new
        }
        None => name,
    };
    let super::linked_picks::Followed { rebuilt, warnings, failing } = super::linked_picks::follow(s, &name, cmd)?;
    reply(cmd, SelectionUpdated { selection: name, count, rebuilt, warnings, failing, param_warnings: Vec::new() })
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "named_selection.rename";
    let old = p.get("selection").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`selection` must be a name"))?;
    let i = index_of(s, old, cmd)?;
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.chars().count() <= MAX_NAME_CHARS)
        .ok_or_else(|| bad(cmd, "`name` must be 1…128 characters"))?
        .to_string();
    if s.doc.named_selections.iter().enumerate().any(|(j, x)| j != i && x.name == name) {
        return Err(bad(cmd, format!("another named selection is called `{name}`")));
    }
    set_name(s, i, &name);
    if let Some(x) = s.doc_mut().named_selections.get_mut(i) {
        x.generated = false;
    }
    reply(cmd, SelectionRenamed { selection: name, param_warnings: Vec::new() })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "named_selection.delete";
    let name = p.get("selection").and_then(Value::as_str).ok_or_else(|| bad(cmd, "`selection` must be a name"))?;
    let i = index_of(s, name, cmd)?;
    let unlinked = super::linked_picks::users(s, name);
    super::linked_picks::unlink(s, &unlinked.iter().map(|u| u.feature).collect::<Vec<_>>());
    let gone = s.doc_mut().named_selections.remove(i);
    reply(cmd, SelectionDeleted { deleted: gone.name, unlinked, param_warnings: Vec::new() })
}

fn list(s: &mut Session, _p: &Value) -> Result<Value> {
    let entry = |x: &solidcraft_doc::NamedSelection| SelectionEntry {
        name: x.name.clone(),
        items: x.items.clone(),
        generated: x.generated,
        used_by: super::linked_picks::users(s, &x.name),
    };
    reply("named_selection.list", SelectionListResult { selections: s.doc.named_selections.iter().map(entry).collect(), param_warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    /// #41338: an item given twice was kept twice and counted as two. It is kept once, in the
    /// order given, however it is written; two bodies, or a body and its face, stay two items.
    #[test]
    fn an_item_given_twice_is_kept_once() {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 30)] {
            s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name}))
                .unwrap();
        }
        let body = |name: &str| json!({"type": "body", "name": name});
        let face = json!({"type": "face", "body": "A", "index": 0});
        for (items, kept) in [
            (json!([body("A"), body("A")]), vec!["body"]),
            (json!([body("B"), body("A"), body("B")]), vec!["body", "body"]),
            (json!([face, body("A"), face]), vec!["face", "body"]),
        ] {
            let saved = s.execute("named_selection.save", &json!({"items": items})).unwrap();
            assert_eq!(saved["count"], kept.len(), "{items}: {saved}");
            let stored = s.doc.named_selections.last().unwrap().items.clone();
            assert_eq!(stored.iter().map(|it| it["type"].as_str().unwrap()).collect::<Vec<_>>(), kept, "{items}");
            assert_eq!(stored[0]["type"], items[0]["type"], "{items}: the first stays first");
            let applied = s.execute("named_selection.apply", &json!({"selection": saved["selection"]})).unwrap();
            assert_eq!((&applied["selected"], &applied["skipped"]), (&json!(kept.len()), &json!(0)), "{items}: {applied}");
        }
        let updated = s.execute("named_selection.update", &json!({"selection": s.doc.named_selections[0].name, "items": [body("B"), body("B")]}));
        assert_eq!(updated.unwrap()["count"], 1);
    }
}
