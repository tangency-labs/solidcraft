//! Delete for everything that can be selected, in one undo step: sketch entities (while
//! sketching), timeline features and sketches (with the features that depend on them),
//! construction planes and axes, bodies (a Remove feature from here on in the timeline), occurrences and
//! components, canvases, point clouds, joints and named joint origins; or, with a drawing open, its views and
//! annotations. `dry_run` reports what would go and what would fail without changing anything, so the UI
//! can ask first.

use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::drawing::RecordKind;
use solidcraft_doc::{FeatureKind, ids};

use super::{CommandSpec, sketch_store};
use crate::params::{bad, bool_};
use crate::schema::delete::{DeletedOccurrence, SelectionDeleteParams, SelectionDeleteResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session};

const DELETE_CONTRACT: TypedContract<SelectionDeleteParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("selection.delete", "Delete", crate::checked!("selection.delete", delete))
    .open_part().selection_edit()
    .icon("delete")
    .contract(&DELETE_CONTRACT)
    .output(output_schema_for::<SelectionDeleteResult>)
    .params(
        "items?: [selection items including {type: joint_origin, name}]; components?, occurrences?, canvases?, point_clouds?, joints?: [ids or names] (an occurrence goes alone while its component has others; a component's last occurrence takes the component with it, with its subcomponents, occurrences and features, as component.delete does);preserve_projection_link?: bool (default false, passed to sketch.delete including dry_run); dry_run?: bool; to_marker?: bool (default false; with the history rolled back, check only the features before the marker) → deleted, emptied_ink_sketches (if any), deleted_occurrences (if any: [{occurrence, name}], those asked for and those their component took), deleted_joints, deleted_joint_origins (if any, by name), would_fail, unchecked (if any: the features after the marker, not checked), would_fail_joints (if any: names of joints and mates that solved and now cannot, a lost face or origin), lost_canvases (if any: names of canvases that take their size and place from a sketch that went), skipped (one undo step). With a drawing open, items are its views, annotations (feature control frames, datum features and weld annotations too), tables, placed symbols and placed images ({type: drawing, drawing, object}); each view takes its annotations and placed symbols with it; a view with views projected or cut from it is refused, naming them, unless they are in items or contents: delete takes them too → views, dimensions, balloons, notes, tables, centre_marks, centre_lines, centre_circles, tags, placed_symbols, sketches, fills, images?, feature_frames?, datum_features?, weld_annotations?: [the ids that went], deleted: the names of the views that went with those asked for",
    )];

/// Run another command's body inside this one (so the whole delete is one undo step).
fn sub(s: &mut Session, id: &str, p: Value) -> Result<Value> {
    let spec = super::find_command(id).ok_or_else(|| EngineError::UnknownCommand(id.to_string()))?;
    let r = spec.run_nested(s, &p)?;
    s.refresh();
    Ok(r)
}

/// The sketch patterns `sketch.delete` says it released (#39672).
fn released_patterns(reply: &Value) -> Vec<String> {
    crate::params::string_list_or_default(reply, "released_patterns")
}

/// `component.delete` of each of `components` inside this command, as [`sub`] would run it for
/// each, but with the model evaluated once, after the last: each evaluation can rebuild most of a
/// large design, and the components' removals read the model only for what they remove, which
/// [`super::component::delete_components`] reads once for all of them. A parent deleted first
/// takes its subcomponents with it.
fn delete_components(s: &mut Session, components: &[u64]) -> Result<()> {
    let spec = super::find_command("component.delete").ok_or_else(|| EngineError::UnknownCommand("component.delete".into()))?;
    for c in components {
        s.check_command(spec, &json!({ "component": c }))?;
    }
    super::component::delete_components(s, components, spec.id)?;
    s.refresh();
    Ok(())
}

/// The ids and names list `k` of `p` gives, as they were given: a number is read as an id first,
/// a text as a name first. What is neither is left out, as [`keys`] leaves it out.
fn asked(p: &Value, k: &str) -> Vec<Value> {
    let list = p.get(k).and_then(Value::as_array).into_iter().flatten();
    list.take(10_000).filter(|v| v.is_string() || v.is_u64()).cloned().collect()
}

fn keys(p: &Value, k: &str) -> Vec<String> {
    match p.get(k) {
        Some(Value::Array(a)) => {
            a.iter().take(10_000).filter_map(|v| v.as_str().map(str::to_string).or_else(|| v.as_u64().map(|n| n.to_string()))).collect()
        }
        _ => Vec::new(),
    }
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    if bool_(p, "dry_run").unwrap_or(false) {
        let mut t = s.scratch();
        // What the check computes is kept where this session keeps it (a check run ahead, off a
        // front end's window thread), so the delete itself finds it there (#9917).
        t.model.keep(s.model.kept());
        let mut would = apply(&mut t, p)?;
        // Nothing was released: a front end tells of a release beside an Undo for it.
        if let Some(reply) = would.as_object_mut() {
            reply.remove("released_patterns");
        }
        return Ok(would);
    }
    // A delete that is refused part-way puts the design back, and with it the selection: an item
    // that went before the refusal (a joint origin, an occurrence) is there again, still selected.
    let selection = s.selection.clone();
    match apply(s, p) {
        Ok(r) => {
            s.clear_selection();
            Ok(r)
        }
        Err(e) => {
            s.selection = selection;
            Err(e)
        }
    }
}

/// Leaves out of the sketch `entities` a Delete sends each point that ends one of its curves and
/// that a curve left out of them also uses: an end the two share. A box round two of three joined
/// lines takes it with them, and deleting it would take the third line, which nobody picked
/// (#31717). It stays, with that curve; a point picked alone still takes its curves.
fn keep_shared_ends(sk: &solidcraft_sketch::Sketch, entities: &mut Vec<String>) {
    let picked: std::collections::BTreeSet<usize> = entities.iter().filter_map(|id| sk.curve_index(id)).collect();
    let ends_picked = |q: usize| picked.iter().any(|&c| sk.curves.get(c).is_some_and(|c| c.kind.uses(q)));
    let used_elsewhere = |q: usize| sk.curves.iter().enumerate().any(|(c, curve)| !picked.contains(&c) && curve.kind.uses(q));
    entities.retain(|id| sk.curve_index(id).is_some() || sk.point_index(id).is_none_or(|q| !(ends_picked(q) && used_elsewhere(q))));
}

/// Deletes the views, annotations, tables, placed symbols and placed images `items` name in the
/// drawing open, as one change through the record's removal
/// ([`solidcraft_doc::drawing::Drawing::remove_objects`]), with no model evaluated. A view takes its
/// sketches and their fills with it; the reply lists them too.
fn delete_in_drawing(s: &mut Session, p: &Value, items: &[Sel]) -> Result<Value> {
    let cmd = "selection.delete";
    let model = || bad(cmd, "a drawing's objects are deleted apart from the model's: select one or the other");
    // An empty list asks for nothing, as the app's Delete sends with only drawing objects selected.
    let asks = |v: &Value| !v.is_null() && v.as_array().is_none_or(|list| !list.is_empty());
    if ["components", "occurrences", "canvases", "point_clouds", "joints"].iter().any(|key| p.get(*key).is_some_and(asks)) {
        return Err(model());
    }
    if s.sheet_sketching()
        && !items.is_empty()
        && items
            .iter()
            .all(|item| matches!(item, Sel::SketchCurve { .. } | Sel::SketchPoint { .. } | Sel::SketchConstraint { .. } | Sel::SketchPattern { .. }))
    {
        let sketch = s.active_sheet_sketch.as_ref().map(|entry| entry.sketch);
        let mut entities = items
            .iter()
            .map(|item| match item {
                Sel::SketchCurve { id, sketch: target } if target.is_none() || *target == sketch => Ok(id.clone()),
                // A point named in another sketch (`<sketch id>:<point id>`) is refused as a curve is.
                Sel::SketchPoint { id } if Sel::point_sketch(id).is_none_or(|(named, _)| Some(named) == sketch) => Ok(id.clone()),
                Sel::SketchConstraint { id } | Sel::SketchPattern { id } => Ok(id.clone()),
                _ => Err(bad(cmd, "sketch geometry must belong to the active sheet sketch")),
            })
            .collect::<Result<Vec<_>>>()?;
        if let Ok(sk) = sketch_store::read_for_command(s, &json!({}), cmd) {
            keep_shared_ends(&sk, &mut entities);
        }
        let spec = super::find_command("sketch.delete").ok_or_else(|| EngineError::UnknownCommand("sketch.delete".into()))?;
        let gone = spec.run_nested_continuing(s, &json!({"entities":entities}))?;
        return serde_json::to_value(SelectionDeleteResult {
            deleted: Vec::new(),
            emptied_ink_sketches: Vec::new(),
            released_patterns: released_patterns(&gone),
            deleted_occurrences: Vec::new(),
            deleted_joints: Vec::new(),
            deleted_joint_origins: Vec::new(),
            bodies: Vec::new(),
            would_fail: Vec::new(),
            unchecked: Vec::new(),
            would_fail_joints: Vec::new(),
            lost_canvases: Vec::new(),
            skipped: Vec::new(),
            views: None,
            dimensions: None,
            balloons: None,
            notes: None,
            tables: None,
            centre_marks: None,
            centre_lines: None,
            centre_circles: None,
            tags: None,
            placed_symbols: None,
            feature_frames: None,
            datum_features: None,
            weld_annotations: None,
            sketches: None,
            fills: None,
            images: None,
            warnings: Vec::new(),
            param_warnings: Vec::new(),
        })
        .map_err(|error| bad(cmd, error.to_string()));
    }
    let with_projected = super::drawing_sheet::contents_delete(cmd, p, "a view goes with the views projected or cut from it")?;
    let open = s.drawing(cmd)?.clone();
    let (mut views, mut dimensions, mut balloons, mut notes, mut centre_marks, mut centre_lines, mut centre_circles, mut tags, mut placed) =
        (BTreeSet::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut images, mut frames, mut datums, mut welds) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut tables = Vec::new();
    for item in items {
        let Sel::Drawing { drawing, object } = item else { return Err(model()) };
        if *drawing != open.id {
            return Err(bad(cmd, format!("{} isn't the drawing open", ids::encode(*drawing))));
        }
        match open.record_kind(*object) {
            Some(RecordKind::View) => {
                views.insert(*object);
            }
            Some(RecordKind::Dimension) => dimensions.push(*object),
            Some(RecordKind::Balloon) => balloons.push(*object),
            Some(RecordKind::Note) => {
                if let Some(note) = open.notes.by_id(*object) {
                    super::drawing_note::refuse_format(note, cmd)?;
                }
                notes.push(*object);
            }
            Some(RecordKind::CentreMark) => centre_marks.push(*object),
            Some(RecordKind::CentreLine) => centre_lines.push(*object),
            Some(RecordKind::CentreCircle) => centre_circles.push(*object),
            Some(RecordKind::RevisionTag) => tags.push(*object),
            Some(RecordKind::PlacedSymbol) => placed.push(*object),
            Some(RecordKind::SheetImage) => images.push(*object),
            Some(RecordKind::FeatureFrame) => frames.push(*object),
            Some(RecordKind::DatumFeature) => datums.push(*object),
            Some(RecordKind::WeldAnnotation) => welds.push(*object),
            Some(RecordKind::Table) => tables.push(*object),
            // A sheet sketch and its fills aren't selected: they go by editing the sketch.
            Some(RecordKind::Sketch | RecordKind::Fill) | None => {
                return Err(bad(cmd, format!("the drawing open has no selectable object {}", ids::encode(*object))));
            }
        }
    }
    if views.is_empty()
        && dimensions.is_empty()
        && balloons.is_empty()
        && notes.is_empty()
        && centre_marks.is_empty()
        && centre_lines.is_empty()
        && centre_circles.is_empty()
        && tags.is_empty()
        && placed.is_empty()
        && images.is_empty()
        && frames.is_empty()
        && datums.is_empty()
        && welds.is_empty()
        && tables.is_empty()
    {
        return Err(bad(cmd, "nothing to delete"));
    }
    let all = open.with_projected(&views);
    // The views that go with what was asked for, by what they are called: what a front end lists
    // before it deletes, as it lists the features a model delete takes with it.
    let also: Vec<String> =
        all.difference(&views).filter_map(|view| open.view(*view)).map(|record| super::drawing::view_label(&open, record)).collect();
    // Each by what it is called, then its id for a caller that passes it back: never the id alone.
    let projected: Vec<String> = all
        .difference(&views)
        .map(|view| match open.view(*view) {
            Some(record) => format!("{} ({})", super::drawing::view_label(&open, record), ids::encode(*view)),
            None => ids::encode(*view),
        })
        .collect();
    if !projected.is_empty() && !with_projected {
        let names = projected.join(", ");
        return Err(bad(
            cmd,
            format!("views {names} are projected or cut from what is selected: give `\"contents\": \"delete\"` to delete them too"),
        ));
    }
    let mut gone = open.with_contents(all.into_iter().collect());
    gone.dimensions.extend(dimensions);
    gone.dimensions.sort_unstable();
    gone.dimensions.dedup();
    gone.balloons.extend(balloons);
    gone.balloons.sort_unstable();
    gone.balloons.dedup();
    gone.notes.extend(notes);
    gone.notes.sort_unstable();
    gone.notes.dedup();
    gone.centre_marks.extend(centre_marks);
    gone.centre_marks.sort_unstable();
    gone.centre_marks.dedup();
    gone.centre_lines.extend(centre_lines);
    gone.centre_lines.sort_unstable();
    gone.centre_lines.dedup();
    gone.centre_circles.extend(centre_circles);
    gone.centre_circles.sort_unstable();
    gone.centre_circles.dedup();
    // A tag sits on its sheet, never in a view, so none goes with a view: only those asked for.
    gone.tags.extend(tags);
    gone.tags.sort_unstable();
    gone.tags.dedup();
    gone.placed_symbols.extend(placed);
    gone.placed_symbols.sort_unstable();
    gone.placed_symbols.dedup();
    gone.images.extend(images);
    gone.images.sort_unstable();
    gone.images.dedup();
    // A frame or datum on a deleted dimension goes with it.
    let on_gone = |c: &solidcraft_doc::drawing::gdt::Controls| c.dimension().is_some_and(|d| gone.dimensions.binary_search(&d).is_ok());
    frames.extend(open.feature_frames.iter().filter(|f| on_gone(&f.controls)).map(|f| f.id));
    datums.extend(open.datum_features.iter().filter(|x| on_gone(&x.controls)).map(|x| x.id));
    gone.feature_frames.extend(frames);
    gone.feature_frames.sort_unstable();
    gone.feature_frames.dedup();
    gone.datum_features.extend(datums);
    gone.datum_features.sort_unstable();
    gone.datum_features.dedup();
    gone.weld_annotations.extend(welds);
    gone.weld_annotations.sort_unstable();
    gone.weld_annotations.dedup();
    gone.tables.extend(tables);
    gone.tables.sort_unstable();
    gone.tables.dedup();
    if s.active_sheet_sketch.as_ref().is_some_and(|entry| entry.goes_with(open.id, &gone)) {
        return Err(bad(cmd, "finish or cancel the sketch being edited before deleting its view"));
    }
    s.edit_drawing(cmd, |d| {
        d.remove_objects(&gone);
        Ok(())
    })?;
    let listed = |objects: &[u64]| objects.iter().map(|id| ids::encode(*id)).collect::<Vec<_>>();
    let reply = SelectionDeleteResult {
        deleted: also,
        emptied_ink_sketches: Vec::new(),
        released_patterns: Vec::new(),
        deleted_occurrences: Vec::new(),
        deleted_joints: Vec::new(),
        deleted_joint_origins: Vec::new(),
        bodies: Vec::new(),
        would_fail: Vec::new(),
        unchecked: Vec::new(),
        would_fail_joints: Vec::new(),
        lost_canvases: Vec::new(),
        skipped: Vec::new(),
        views: Some(listed(&gone.views)),
        dimensions: Some(listed(&gone.dimensions)),
        balloons: Some(listed(&gone.balloons)),
        notes: Some(listed(&gone.notes)),
        tables: Some(listed(&gone.tables)),
        centre_marks: Some(listed(&gone.centre_marks)),
        centre_lines: Some(listed(&gone.centre_lines)),
        centre_circles: Some(listed(&gone.centre_circles)),
        tags: Some(listed(&gone.tags)),
        placed_symbols: Some(listed(&gone.placed_symbols)),
        feature_frames: (!gone.feature_frames.is_empty()).then(|| listed(&gone.feature_frames)),
        datum_features: (!gone.datum_features.is_empty()).then(|| listed(&gone.datum_features)),
        weld_annotations: (!gone.weld_annotations.is_empty()).then(|| listed(&gone.weld_annotations)),
        sketches: Some(listed(&gone.sketches)),
        fills: Some(listed(&gone.fills)),
        images: (!gone.images.is_empty()).then(|| listed(&gone.images)),
        warnings: Vec::new(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The delete `p` asks for is of the open drawing's objects (its undo step is the drawing's): it
/// names one of them, or a sheet sketch is being edited. Any other is the model's, drawing open or
/// not.
pub(crate) fn in_drawing(s: &Session, p: &Value) -> bool {
    let named = p
        .get("items")
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().any(|item| item.get("type").and_then(Value::as_str) == Some("drawing")));
    named || s.sheet_sketching()
}

/// How many of the selected edges a refusal looks up the faces of: a box select can hold
/// thousands, and a front end shows the first reason.
const MAX_NAMED_EDGES: usize = 16;

/// Why edge `index` of `body`, picked at `point`, isn't deleted, naming the faces beside it to
/// pick instead (#36037): a hole's wall for the hole's rim, else the two faces by their kind.
/// `None` when the pick is no longer on that edge or a face beside it has no useful name.
fn edge_refusal(s: &Session, body: &str, index: usize, point: Vec3) -> Option<String> {
    let world = s.world_state().ok()?;
    let body = &world.body(body)?.body;
    if !solidcraft_kernel::points::stored_edge(body, index, [point.x, point.y, point.z]).ok()? {
        return None;
    }
    let topology = body.topology();
    let faces = topology.edge_faces(index);
    // A whole circle between two faces, one of them the inside of a cylinder. The foot of a boss
    // is such a circle too, on the cylinder's outside.
    let whole_circle = topology.edge_vertices(index).is_some_and(|[a, b]| a == b) && solidcraft_kernel::edge_circle(body, index).is_some();
    if whole_circle && faces.len() == 2 && faces.iter().any(|&f| solidcraft_kernel::cylinder_between_rims(body, f).is_some_and(|c| c.internal)) {
        return Some(
            "an edge can't be deleted on its own: select the hole's wall, the cylindrical face inside the hole, and delete that instead".into(),
        );
    }
    let names = faces.iter().map(|&f| face_in_words(body, f)).collect::<Option<Vec<_>>>()?;
    let pick = match names.as_slice() {
        [one] => format!("the {one} it is on"),
        [a, b] if a == b => format!("either {a} beside it"),
        [a, b] => format!("the {a} or the {b} beside it"),
        _ => return None,
    };
    Some(format!("an edge can't be deleted on its own: select {pick}, and delete that instead"))
}

/// Face `face` of `body` as a user finds it in the view: its kind, and the axis a flat one faces
/// along. `None` for a surface with no everyday name.
fn face_in_words(body: &solidcraft_kernel::Body, face: usize) -> Option<String> {
    use solidcraft_kernel::{FaceSurface, FaceSurfaceKind};
    const AXES: [(&str, [f64; 3]); 6] = [
        ("+X", [1.0, 0.0, 0.0]),
        ("-X", [-1.0, 0.0, 0.0]),
        ("+Y", [0.0, 1.0, 0.0]),
        ("-Y", [0.0, -1.0, 0.0]),
        ("+Z", [0.0, 0.0, 1.0]),
        ("-Z", [0.0, 0.0, -1.0]),
    ];
    let FaceSurfaceKind::Analytic(surface) = solidcraft_kernel::face_surface_kind(body, face) else { return None };
    Some(match surface {
        FaceSurface::Plane { normal, .. } => {
            let n = normal.vec();
            match AXES.iter().find(|(_, axis)| solidcraft_kernel::points::same_direction([n.x, n.y, n.z], *axis)) {
                Some((name, _)) => format!("flat face facing {name}"),
                None => "sloping flat face".into(),
            }
        }
        FaceSurface::Cylinder { .. } => "cylindrical face".into(),
        FaceSurface::Cone { .. } => "conical face".into(),
        FaceSurface::Sphere { .. } => "spherical face".into(),
        FaceSurface::Torus { .. } => "torus face".into(),
    })
}

/// The chosen copies a component pattern places that stay, each with why: their originals stay, so
/// the pattern would put them straight back, with the joints on them gone and the reply saying they
/// went. A copy goes along with its original, its pattern or a component that holds it.
fn copies_that_stay(s: &Session, p: &Value, cmd: &str, placements: &[(u64, u64)], features: &[u64]) -> Result<Vec<(u64, String)>> {
    if placements.is_empty() {
        return Ok(Vec::new());
    }
    let seeds = s.doc.pattern_occurrence_seeds();
    let mut components = BTreeSet::new();
    for k in keys(p, "components") {
        components.extend(s.doc.resolve_component(&k).map_err(|error| bad(cmd, error.to_string()))?);
    }
    // A component goes with its last placement, so choosing them all takes it too.
    let chosen: BTreeSet<u64> = placements.iter().map(|&(id, _)| id).collect();
    for &(_, component) in placements {
        if s.doc.occurrences.iter().filter(|o| o.component == component).all(|o| chosen.contains(&o.id)) {
            components.insert(component);
        }
    }
    let mut stay = Vec::new();
    for &(id, _) in placements {
        // What the pattern places it from, nearest first: a copy's seed can be a copy itself.
        let chain: Vec<u64> =
            std::iter::successors(Some(id), |at| seeds.get(at).copied().filter(|seed| seed != at)).skip(1).take(seeds.len()).collect();
        let Some(&original) = chain.last() else { continue };
        let pattern_goes = s
            .doc
            .features
            .iter()
            .any(|f| features.contains(&f.id) && matches!(&f.kind, FeatureKind::Pattern { occurrences, .. } if occurrences.contains(&id)));
        let path = s.doc.occurrence_path(id).unwrap_or_default();
        let held_goes = s.doc.occurrences.iter().any(|o| path.contains(&o.id) && components.contains(&o.component));
        if pattern_goes || held_goes || placements.iter().any(|(other, _)| chain.contains(other)) {
            continue;
        }
        let name = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_default();
        let why = format!(
            "{} is a copy a pattern places: edit the pattern (its count or skip list), or delete it together with {}",
            name(id),
            name(original)
        );
        stay.push((id, why));
    }
    Ok(stay)
}

/// The delete itself, on `s`: the session, or for `dry_run` a scratch copy of it, which is why
/// it is apart from `delete`. When nothing could be deleted, the error is the first reason
/// something was skipped.
fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "selection.delete";
    if p.get("preserve_projection_link").is_some_and(|value| !value.is_boolean()) {
        return Err(bad(cmd, "`preserve_projection_link` must be a boolean"));
    }
    let items: Vec<Sel> = if p.get("all_bodies").and_then(Value::as_bool).unwrap_or(false) {
        // A whole-body selection is a scope: resolve it once, here, into the bodies it covers,
        // however many (the 10000-item cap is for lists a caller sends). A locked body stays, as
        // it does when the selection names it (the app leaves it out).
        // The scope itself, not whatever the session has selected now.
        // A body goes from every placement of its part, so one locked on any of them stays.
        let locked: std::collections::HashSet<String> = s.own_body_names(s.visibility.locked_bodies.clone()).into_iter().collect();
        let mut items: Vec<Sel> =
            s.own_body_names(s.shown_body_names()?).into_iter().filter(|name| !locked.contains(name)).map(|name| Sel::Body { name }).collect();
        // Any items named beside the scope go too.
        if let Some(Value::Array(a)) = p.get("items") {
            for v in a.iter().take(10_000) {
                let x = serde_json::from_value::<Sel>(v.clone()).map_err(|e| bad(cmd, format!("bad item {v}: {e}")))?.in_edited_sketch(s);
                if !items.contains(&x) {
                    items.push(x);
                }
            }
        }
        items
    } else {
        match p.get("items") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) if a.len() <= 10_000 => a
                .iter()
                .map(|v| serde_json::from_value::<Sel>(v.clone()).map(|x| x.in_edited_sketch(s)).map_err(|e| bad(cmd, format!("bad item {v}: {e}"))))
                .collect::<Result<_>>()?,
            Some(_) => return Err(bad(cmd, "`items` must be a list of selection items")),
        }
    };
    if items.iter().any(|x| matches!(x, Sel::Drawing { .. })) || s.sheet_sketching() {
        return delete_in_drawing(s, p, &items);
    }
    if let Some(value) = p.get("joints").filter(|v| !v.is_null()) {
        let Some(joints) = value.as_array() else {
            return Err(bad(cmd, "`joints` must be a list of ids or names"));
        };
        if joints.len() > 10_000 || joints.iter().any(|j| !j.is_string() && j.as_u64().is_none()) {
            return Err(bad(cmd, "`joints` must contain at most 10000 ids or names"));
        }
    }
    // Sketch edits rebuild the later history once, at Finish Sketch. Keep Delete on
    // that same path; structural and mixed selections still warn over the full history.
    let sketch_only = s.active_sketch.is_some()
        && !items.is_empty()
        && items.iter().all(|item| {
            matches!(
                item,
                Sel::SketchCurve { .. }
                    | Sel::SketchPoint { .. }
                    | Sel::SketchMidpoint { .. }
                    | Sel::SketchConstraint { .. }
                    | Sel::SketchPattern { .. }
            ) || matches!(item, Sel::Profile { sketch, .. } if s.active_sketch == Some(*sketch))
        })
        && ["joints", "occurrences", "components", "canvases", "point_clouds"].iter().all(|key| keys(p, key).is_empty());
    // The canvases and point clouds asked for, found before anything goes: a canvas of a component
    // deleted here goes with it, and a name several share is refused, whatever else goes first.
    let mut images: Vec<(Value, Option<ids::ObjectId>)> = Vec::new();
    for k in asked(p, "canvases") {
        let at = super::sketch_canvas::index_of(s, &k, cmd)?;
        images.push((k, at.and_then(|i| s.doc.canvases.get(i)).map(|c| c.id)));
    }
    let mut clouds: Vec<Value> = Vec::new();
    for k in asked(p, "point_clouds") {
        let at = super::point_cloud::index_of(s, &k, cmd)?;
        let cloud = at.and_then(|i| s.doc.point_clouds.get(i)).map_or(k, |c| json!(c.id));
        // A cloud given twice goes once: after the first delete its id fits no cloud, and would
        // then be read as the name of another.
        if !clouds.contains(&cloud) {
            clouds.push(cloud);
        }
    }
    let before = s.model.clone();
    let before_doc = s.doc.clone();
    let joints_failing = super::failing_joint_ids(s);
    let mut joints = p
        .get("joints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|value| super::joints::joint_id(s, Some(value), cmd))
        .collect::<Result<Vec<_>>>()?;
    joints.sort_unstable();
    joints.dedup();
    if let Some(why) =
        joints.iter().find_map(|joint| super::component_link::linked_joint_refusal(s, *joint, super::component_link::LinkedJointAsk::Delete))
    {
        return Err(bad(cmd, why));
    }
    let features_before: Vec<(u64, String)> = s.doc.features.iter().map(|f| (f.id, f.name.clone())).collect();
    let occurrences_before: Vec<(u64, String)> = s.doc.occurrences.iter().map(|o| (o.id, o.name.clone())).collect();
    let mut skipped: Vec<String> = Vec::new();
    let mut skip = |why: String| {
        if !skipped.contains(&why) {
            skipped.push(why);
        }
    };
    let mut entities = Vec::new();
    let mut ink = BTreeMap::<u64, Vec<String>>::new();
    let mut features: Vec<u64> = Vec::new();
    let mut bodies: Vec<String> = Vec::new();
    let mut faces: Vec<(String, Vec<Vec3>)> = Vec::new();
    let mut selected_occurrences = Vec::new();
    let mut origins = BTreeSet::new();
    // A click on a mesh picks one of its faces, but a mesh face can't be deleted on its own:
    // the person meant the mesh, so the face stands for its body (#18464).
    let mesh_names: BTreeSet<String> = s.model.state().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect();
    // A name alone is found as every command finds a construction feature by name: the active
    // component's own first, and a name several share is refused with their ids (#28953).
    let picked = |name: &str, feature: Option<u64>, what: &str| match feature {
        Some(id) => Ok(s.doc.feature(id)),
        None => super::construct::construction_feature(s, name, what, cmd),
    };
    // A body picked on another placement of its part (`Lid (K:2)`) is the part's own.
    let copies = s.own_bodies_of_copies(items.iter().filter_map(|x| match x {
        Sel::Body { name } | Sel::Face { body: name, .. } | Sel::Edge { body: name, .. } | Sel::Vertex { body: name, .. } => Some(name.as_str()),
        _ => None,
    }));
    let own_name = |name: &str| -> String { copies.get(name).cloned().unwrap_or_else(|| name.to_string()) };
    // An edge or vertex of a body that goes, or loses a face, in this delete needs no other pick.
    let going: BTreeSet<String> = items
        .iter()
        .filter_map(|x| match x {
            Sel::Body { name } | Sel::Face { body: name, .. } => Some(own_name(name)),
            _ => None,
        })
        .collect();
    let mut edges_refused = 0;
    for x in &items {
        match x {
            Sel::Face { body, .. } if mesh_names.contains(&own_name(body)) => bodies.push(own_name(body)),
            Sel::Occurrence { path } => {
                selected_occurrences.push(s.occurrence_placement(path)?.occurrence.to_string());
            }
            Sel::SketchCurve { id, .. } | Sel::SketchPoint { id } | Sel::SketchConstraint { id } | Sel::SketchPattern { id } => {
                entities.push(id.clone())
            }
            Sel::Feature { id } => {
                if s.doc.feature(*id).is_none() {
                    return Err(bad(cmd, format!("no feature {id}")));
                }
                features.push(*id);
            }
            // The picked feature by its id when the pick carries one: another can share its name
            // (#28984). An id that is gone deletes nothing, never a feature named like it.
            Sel::Plane { name, feature } => match picked(name, *feature, "plane")? {
                Some(f) if matches!(f.kind, FeatureKind::ConstructionPlane { .. }) => features.push(f.id),
                _ => skip("the origin planes can't be deleted".into()),
            },
            Sel::Axis { name, feature } => match picked(name, *feature, "axis")? {
                Some(f) if matches!(f.kind, FeatureKind::ConstructionAxis { .. }) => features.push(f.id),
                _ => skip("the origin axes can't be deleted".into()),
            },
            Sel::SketchMidpoint { .. } => skip("a midpoint belongs to its sketch edge".into()),
            Sel::PlacedSketchPoint { .. } => skip("a point on another copy of a part is deleted in its sketch".into()),
            Sel::ConstructionPoint { name, feature } => match picked(name, *feature, "construction point")? {
                Some(f) if matches!(f.kind, FeatureKind::ConstructionPoint { .. }) => features.push(f.id),
                _ => skip(format!("no construction point named \"{name}\"")),
            },
            Sel::JointOrigin { name } => {
                origins.insert(name.as_str());
            }
            Sel::Body { name } => bodies.push(own_name(name)),
            Sel::Face { body, point, .. } => match faces.iter_mut().find(|(b, _)| b == body) {
                Some((_, ps)) => ps.push(*point),
                None => faces.push((body.clone(), vec![*point])),
            },
            Sel::Edge { body, .. } | Sel::Vertex { body, .. } if going.contains(&own_name(body)) => {
                skip("edges and vertices are deleted with their body or face".into());
            }
            Sel::Edge { body, index, point } => {
                edges_refused += 1;
                let named = if edges_refused <= MAX_NAMED_EDGES { edge_refusal(s, body, *index, *point) } else { None };
                skip(
                    named.unwrap_or_else(|| {
                        "an edge can't be deleted on its own: select a face beside it, or its body, and delete that instead".into()
                    }),
                );
            }
            Sel::Vertex { .. } => skip("a vertex can't be deleted on its own: select a face beside it, or its body, and delete that instead".into()),
            Sel::PointCloudPoint { .. } => skip("points belong to their point cloud".into()),
            Sel::CutFace { .. } | Sel::CutEdge { .. } | Sel::CutVertex { .. } => {
                skip("a cut face belongs to the Section Analysis, not to its body: hide or delete the section instead".into());
            }
            // In the sketch being edited, a profile stands for the curves around it, but not those it
            // shares with another region (#7107, #29415);
            // its holes are shapes of their own and stay. A letter's outline stands for its
            // whole text, so no counters are left behind.
            Sel::Profile { sketch, index } if s.active_sketch == Some(*sketch) => {
                let st = s.model.state();
                let (Some(ss), Ok(sk)) = (st.sketch(*sketch), sketch_store::read(&s.doc, *sketch)) else {
                    skip("nothing around that profile can be deleted".into());
                    continue;
                };
                // A curve that also bounds another region stays with that region (#29415).
                let shared = |id: &String| ss.profiles.iter().enumerate().any(|(i, other)| i != *index && other.outer_curves.contains(id));
                let outer = ss
                    .profiles
                    .get(*index)
                    .map(|pr| solidcraft_sketch::distinct_curves(&pr.outer_curves).into_iter().filter(|id| !shared(id)).collect::<Vec<_>>())
                    .unwrap_or_default();
                let before = entities.len();
                for c in outer.iter().filter_map(|id| sk.curves.iter().find(|c| &c.id == id)) {
                    let text = c.link.as_ref().filter(|l| sk.link(l).is_some_and(|l| l.kind == solidcraft_sketch::LinkKind::Text));
                    let id = text.unwrap_or(&c.id);
                    if !entities.contains(id) {
                        entities.push(id.clone());
                    }
                }
                if entities.len() == before {
                    skip("nothing around that profile can be deleted".into());
                }
            }
            // Says the way out (#31346, the second half of #29415).
            Sel::Profile { .. } => skip("a profile goes with its sketch: edit the sketch to delete a region, or select the body's faces".into()),
            Sel::ExternalSketchCurve { sketch, id }
                if before.state().sketch(*sketch).is_some_and(|s| s.sketch.wires.iter().any(|w| w.id == *id && w.ink_diameter.is_some())) =>
            {
                ink.entry(*sketch).or_default().push(id.clone());
            }
            // Names the sketch to open (#24824), once however much of it is picked.
            Sel::ExternalSketchCurve { sketch, .. } | Sel::ExternalSketchPoint { sketch, .. } => match s.doc.feature(*sketch) {
                Some(f) => skip(format!("the geometry is in sketch `{}`: edit `{}` to delete it", f.name, f.name)),
                None => skip("edit the source sketch to delete its geometry".into()),
            },
            Sel::Drawing { .. } => skip("a drawing's objects are deleted with the drawing open".into()),
        }
    }
    features.dedup();
    // A body on two placements goes once, and a name that is no body is said, not left out.
    let mut seen = BTreeSet::new();
    {
        let st = s.model.state();
        let known: BTreeSet<&str> = st.bodies.iter().map(|b| b.name.as_str()).collect();
        bodies.retain(|name| {
            if !known.contains(name.as_str()) {
                skip(format!("no body `{name}`"));
                return false;
            }
            seen.insert(name.clone())
        });
    }
    // The placements to delete, each found before anything goes: one that goes with an earlier
    // one's pattern below is then skipped, not taken for an unknown one.
    selected_occurrences.extend(keys(p, "occurrences"));
    selected_occurrences.sort();
    selected_occurrences.dedup();
    let mut placements: Vec<(u64, u64)> = Vec::with_capacity(selected_occurrences.len());
    for k in &selected_occurrences {
        let Some(o) = s.doc.occurrences.iter().find(|o| o.id.to_string() == *k || o.name == *k) else {
            return Err(bad(cmd, format!("no occurrence `{k}`")));
        };
        placements.push((o.id, o.component));
    }
    // Taken out before anything goes, so that the joints on them stay too.
    for (stays, why) in copies_that_stay(s, p, cmd, &placements, &features)? {
        placements.retain(|&(id, _)| id != stays);
        skip(why);
    }
    // The names the placements show their bodies under, for the display state that goes with them.
    let placed_before = if placements.is_empty() && bodies.is_empty() { Default::default() } else { s.placed_body_names() };
    let mut done = false;
    if !origins.is_empty() {
        // Check each nested command as for components, then remove the names in one pass.
        let spec = super::find_command("joint.delete").ok_or_else(|| EngineError::UnknownCommand("joint.delete".into()))?;
        for name in &origins {
            s.check_command(spec, &json!({"origin": name}))?;
        }
        super::joints::delete_origins(s, &origins, spec.id)?;
        done = true;
    }
    for id in &joints {
        sub(s, "joint.delete", json!({"joint": id}))?;
        done = true;
    }
    if let Some(sk) = sketch_store::active(s).and_then(|id| sketch_store::read(&s.doc, id).ok()) {
        keep_shared_ends(sk, &mut entities);
    }
    let mut released = Vec::new();
    if !entities.is_empty() {
        if s.active_sketch.is_none() {
            skip("sketch entities are deleted while editing their sketch".into());
        } else {
            let gone = sub(
                s,
                "sketch.delete",
                json!({ "entities": entities, "preserve_projection_link": p.get("preserve_projection_link").cloned().unwrap_or(json!(false)) }),
            )?;
            released = released_patterns(&gone);
            done = true;
        }
    }
    let mut emptied_ink_sketches = Vec::new();
    for (sketch, entities) in ink.into_iter().filter(|(sketch, _)| !features.contains(sketch)) {
        super::sketch_3d::ink::delete_strokes(s, sketch, &entities)?;
        if s.doc.feature(sketch).is_none() {
            emptied_ink_sketches.push(sketch);
        }
        s.refresh();
        done = true;
    }
    // Faces of a body that is going anyway are left to it; the rest become Delete Face features.
    let mut warnings = Vec::new();
    for (body, points) in faces.iter().filter(|(b, _)| !bodies.contains(&own_name(b))) {
        // Selection points are in the viewport's frame. A nested feature expects local picks.
        let params = json!({ "faces": points, "body": body });
        let params = crate::frames::prepare_world_picks(s, "face.delete", &params)?.unwrap_or(params);
        let _local = crate::frames::local_geometry();
        let made = sub(s, "face.delete", params)?;
        if let Some(id) = made.get("feature").and_then(Value::as_u64) {
            warnings.extend(s.model.state().grown_faces(id).map(solidcraft_doc::GrownFaces::notice));
        }
        done = true;
    }
    if !features.is_empty() {
        sub(s, "timeline.delete", json!({ "features": features, "to_marker": p.get("to_marker") }))?;
        // The sketch itself went, and with it the copies its pattern released.
        if s.active_sketch.is_none() {
            released.clear();
        }
        done = true;
    }
    // Bodies still there (not made by a feature deleted above) get a Remove feature.
    let st = s.model.state();
    bodies.retain(|b| st.body(b).is_some());
    // A Remove takes at most 10000 names; a whole-body delete of more is several, in one step.
    for chunk in bodies.chunks(crate::params::MAX_STRING_LIST) {
        sub(s, "solid.remove", json!({ "bodies": chunk }))?;
        done = true;
    }
    // The feet of a deleted placement leave the weld of its weld-on part, once all are gone.
    let welded = if placements.is_empty() && keys(p, "components").is_empty() { Vec::new() } else { super::weld_on::keep::welded(s) };
    // An occurrence goes alone while its component has others; the last one takes the component.
    let mut components: Vec<u64> = Vec::new();
    for (id, component) in placements {
        // A copy of a pattern that went with an earlier placement, or with a deleted feature.
        if s.doc.occurrences.iter().all(|o| o.id != id) {
            continue;
        }
        // A placement a linked design makes is that design's to remove: Update Links would
        // bring it back.
        if let Some(why) = super::component_link::kept_occurrence_refusal(s, id) {
            return Err(bad(cmd, why));
        }
        // A pattern copying its component from it loses that component first, as when the
        // component is deleted: the copies that go with it are not other placements.
        let placement = BTreeSet::from([id]);
        let (_, copy_joints) = s.doc_mut().remove_pattern_seeds(&placement)?;
        s.visibility.hidden_joints.retain(|h| !copy_joints.contains(h));
        joints.extend(copy_joints);
        // A copy at rest past its pattern's count is no placement the component could stay for. One
        // chosen itself, by its id, goes alone.
        let resting = &s.doc.configs.resting_copies;
        let others = s.doc.occurrences.iter().filter(|x| x.id != id && x.component == component && !resting.contains(&x.id)).count();
        if others > 0 || resting.contains(&id) {
            // The joints on it and the other assembly records naming it go with it: left behind,
            // a joint stays in the Browser joined to nothing (#7749).
            let gone = s.doc_mut().remove_occurrences(&placement);
            s.visibility.hidden_joints.retain(|h| !gone.contains(h));
            joints.extend(gone);
            s.clear_pending_move(id);
            done = true;
        } else {
            components.push(component);
        }
    }
    for k in keys(p, "components") {
        let id = s.doc.resolve_component(&k).map_err(|error| bad(cmd, error.to_string()))?.ok_or_else(|| bad(cmd, format!("no component `{k}`")))?;
        if id == 0 {
            return Err(bad(cmd, "the design itself can't be deleted"));
        }
        components.push(id);
    }
    components.dedup();
    if !components.is_empty() {
        // The joints on a component go with it, as with an instance deleted alone: the reply names them.
        let joints_before: Vec<u64> = s.doc.assembly.joints.iter().map(|j| j.id).collect();
        delete_components(s, &components)?;
        let left: BTreeSet<u64> = s.doc.assembly.joints.iter().map(|j| j.id).collect();
        joints.extend(joints_before.into_iter().filter(|id| !left.contains(id)));
        done = true;
    }
    super::weld_on::keep::refit(s, welded)?;
    for (k, id) in images {
        let canvas = id.and_then(|id| s.doc.canvases.iter().find(|c| c.id == id));
        if id.is_some() && canvas.is_none() {
            done = true;
            continue;
        }
        // A locked canvas stays (#12310), as a locked body does.
        if let Some(c) = canvas.filter(|c| c.locked) {
            skip(super::sketch_canvas::locked_reason(c));
            continue;
        }
        sub(s, "canvas.delete", json!({ "canvas": id.map_or(k, |id| json!(id)) }))?;
        done = true;
    }
    for k in clouds {
        sub(s, "pointcloud.delete", json!({ "cloud": k }))?;
        done = true;
    }
    if !done {
        return Err(bad(cmd, skipped.first().cloned().unwrap_or_else(|| "nothing to delete".into())));
    }
    s.refresh();
    let deleted: Vec<String> = features_before.iter().filter(|(id, _)| s.doc.feature(*id).is_none()).map(|(_, n)| n.clone()).collect();
    // Every occurrence that went, alone or with its component, as `deleted` names the features.
    let left: BTreeSet<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
    let deleted_occurrences: Vec<DeletedOccurrence> = occurrences_before
        .into_iter()
        .filter(|(id, _)| !left.contains(id))
        .map(|(occurrence, name)| DeletedOccurrence { occurrence, name })
        .collect();
    // A removed body, in every placement of its part, and the bodies of a deleted placement take
    // their hide, lock and see-through with them, so a body that later has the name starts as any
    // new one does.
    let removed: BTreeSet<String> = bodies.iter().cloned().collect();
    let placed_after = if placed_before.is_empty() { Default::default() } else { s.placed_body_names() };
    let mut taken = removed.clone();
    let mut unplaced: BTreeSet<String> = BTreeSet::new();
    let mut moved: BTreeMap<String, String> = BTreeMap::new();
    for ((source, path), name) in placed_before {
        if path.iter().any(|o| !left.contains(o)) {
            taken.insert(name.clone());
            unplaced.insert(name);
        } else if removed.contains(&source) {
            taken.insert(name);
        } else if let Some(new) = placed_after.get(&(source, path)).filter(|new| **new != name) {
            moved.insert(name, new.clone());
        }
    }
    s.forget_removed_bodies(taken, &moved);
    // Saved contacts, clash reviews and selections use the same names. A body a Remove took out may come
    // back with its history, so only those of a deleted placement are marked gone.
    let saved = !s.doc.assembly.intended_contacts.is_empty() || !s.doc.assembly.clash_review.is_empty() || !s.doc.named_selections.is_empty();
    if saved && !(unplaced.is_empty() && moved.is_empty()) {
        s.doc_mut().follow_placed_bodies(&unplaced, &moved);
    }
    // Features after a rolled-back marker count too (#3471), except during a
    // sketch-only edit: Finish Sketch reports those failures (#24256).
    let (broken, unchecked) = if sketch_only {
        (super::edit::newly_broken(&before, &s.model, &|_| false), Vec::new())
    } else {
        super::edit::newly_broken_as_asked(p, &before_doc, &before, &s.doc, &s.model)
    };
    let would_fail: Vec<String> = broken.into_iter().map(|(name, _)| name).collect();
    let would_fail_joints: Vec<String> = super::newly_failing_joints(s, &joints_failing).into_iter().map(|j| j.name).collect();
    // Every named origin that went, as `deleted_joints` has the joints: an occurrence takes the
    // origins on it with it.
    let origins_left: BTreeSet<&str> = s.doc.assembly.origins.iter().map(|o| o.name.as_str()).collect();
    let deleted_joint_origins: Vec<String> =
        before_doc.assembly.origins.iter().filter(|o| !origins_left.contains(o.name.as_str())).map(|o| o.name.clone()).collect();
    let reply = SelectionDeleteResult {
        deleted,
        emptied_ink_sketches,
        released_patterns: released,
        deleted_occurrences,
        deleted_joints: joints,
        deleted_joint_origins,
        bodies,
        would_fail,
        unchecked,
        would_fail_joints,
        lost_canvases: before_doc.canvases_losing_sketch(&s.doc),
        skipped,
        views: None,
        dimensions: None,
        balloons: None,
        notes: None,
        tables: None,
        centre_marks: None,
        centre_lines: None,
        centre_circles: None,
        tags: None,
        placed_symbols: None,
        feature_frames: None,
        datum_features: None,
        weld_annotations: None,
        sketches: None,
        fills: None,
        images: None,
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// A block of the design's own and a cube in a part, in a drawing: the block's front view at 1:2,
/// its right view lined up with it, and the right view's top view placed apart, with a dimension
/// on the block's top front edge and a balloon on the cube, both in the front view. The session,
/// the three views, the dimension, the balloon and the drawing.
/// Outside the test module, so drawing_image_tests.rs can build it while the module stays private.
#[cfg(test)]
pub(super) fn sheet_objects() -> (crate::Session, [u64; 3], u64, u64, u64) {
    use serde_json::{Value, json};
    use solidcraft_doc::ids;

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 20, "body_name": "Block"}));
    let made = run(&mut s, "component.create", json!({"name": "Part"}));
    let occurrence = made["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "operation": "new", "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (mut s, views) = crate::cmd::drawing_view::tests::three_views_of(s);
    let front = ids::encode(views[0]);
    let id = |reply: Value| ids::decode(reply["record"]["id"].as_str().unwrap()).unwrap();
    let dimension = id(run(&mut s, "drawing.dimension.add", json!({"view": front, "kind": {"length": {"edge": [50, 0, 20]}}})));
    let balloon =
        id(run(&mut s, "drawing.balloon.add", json!({"view": front, "edge": {"point": [205, 0, 0], "path": [occurrence]}, "at": [60, 40]})));
    let drawing = s.open_drawing.unwrap();
    (s, views, dimension, balloon, drawing)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cad_values::Vec2;
    use serde_json::{Value, json};
    use solidcraft_doc::drawing::cutting_line::{ArrowSide, CuttingLine, SectionKind};
    use solidcraft_doc::drawing::view::{View, ViewKind, ViewPlace};
    use solidcraft_doc::drawing_view::{ViewDirection, ViewOverrides};
    use solidcraft_doc::ids;
    use solidcraft_geom::drawing_view::NamedView;

    use super::sheet_objects;
    use crate::{Sel, Session};

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn bodies(s: &Session) -> usize {
        s.model.state().bodies.len()
    }

    /// A sketch with a rectangle extruded into a body, a second box, and an offset plane.
    fn part() -> (Session, u64) {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0]}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10}));
        (s, sk)
    }

    #[test]
    fn a_pattern_copy_is_not_deleted_on_its_own() {
        let mut s = Session::default();
        let seed = run(&mut s, "component.create", json!({"name": "Pin"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30}));
        let count = |s: &Session| s.doc.occurrences.len();
        let copy = s.doc.occurrences.iter().find(|o| o.id != seed).unwrap().id;
        let before = s.doc.clone();
        for dry_run in [true, false] {
            let why = s.execute("selection.delete", &json!({"occurrences": [copy], "dry_run": dry_run})).unwrap_err().to_string();
            assert!(why.contains("is a copy a pattern places") && why.contains("together with Pin:1"), "{why}");
            assert_eq!(s.doc, before);
        }
        // With its original it goes, and so does every copy with the whole component.
        run(&mut s, "selection.delete", json!({"occurrences": [copy, seed]}));
        assert_eq!(count(&s), 1);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "selection.delete", json!({"occurrences": [copy], "components": ["Pin"]}));
        assert_eq!(count(&s), 0);
        // In a two-way pattern the far copy is placed from another copy: it too goes with the original.
        let mut s = Session::default();
        let seed = run(&mut s, "component.create", json!({"name": "Pin"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let two_ways = json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30, "dir2": [0, 1, 0], "count2": 2, "spacing2": 30});
        run(&mut s, "solid.pattern.rectangular", two_ways);
        let at = |s: &Session, id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.transform[3]).unwrap();
        let far = s.doc.occurrences.iter().map(|o| o.id).find(|&id| (at(&s, id)[0], at(&s, id)[1]) == (30.0, 30.0)).unwrap();
        let why = s.execute("selection.delete", &json!({"occurrences": [far]})).unwrap_err().to_string();
        assert!(why.contains("together with Pin:1"), "{why}");
        run(&mut s, "selection.delete", json!({"occurrences": [seed, far]}));
        assert!(s.doc.occurrences.iter().all(|o| o.id != seed && o.id != far), "{:?}", s.doc.occurrences);
        // A copy goes with the last placement of the component that holds its pattern.
        let mut s = Session::default();
        let holder = run(&mut s, "component.create", json!({"name": "Holder"}));
        let (holder, held) = (holder["component"].as_u64().unwrap(), holder["occurrence"].as_u64().unwrap());
        run(&mut s, "component.activate", json!({"component": holder}));
        let seed = run(&mut s, "component.create", json!({"name": "Pin"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        run(&mut s, "component.activate", json!({"component": holder}));
        run(&mut s, "solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let copy = s.doc.occurrences.iter().map(|o| o.id).find(|&id| id != held && id != seed).unwrap();
        run(&mut s, "selection.delete", json!({"occurrences": [held, copy]}));
        assert!(s.doc.occurrences.is_empty(), "{:?}", s.doc.occurrences);
        // Placed twice, the component stays, and so does the copy in it; the placement still goes.
        run(&mut s, "edit.undo", json!({}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": held, "translate": [0, 40, 0]}))["occurrence"].as_u64().unwrap();
        for chosen in [held, second] {
            let reply = run(&mut s, "selection.delete", json!({"occurrences": [chosen, copy], "dry_run": true}));
            assert_eq!(reply["deleted_occurrences"].as_array().map(Vec::len), Some(1), "{reply}");
            assert!(reply["skipped"][0].as_str().unwrap().contains("together with Pin:1"), "{reply}");
        }
        // What can be deleted goes beside a copy that stays.
        let mut s = Session::default();
        for (name, at) in [("Pin", 0), ("Nut", 50)] {
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, at, 0]}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "solid.pattern.rectangular", json!({"components": [name], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
        }
        let names = |s: &Session| s.doc.occurrences.iter().map(|o| o.name.clone()).collect::<Vec<_>>();
        let reply = run(&mut s, "selection.delete", json!({"occurrences": ["Pin:2", "Nut:1"]}));
        assert_eq!(names(&s), ["Pin:1", "Pin:2", "Nut:2"], "{reply}");
        assert!(reply["skipped"][0].as_str().unwrap().starts_with("Pin:2 is a copy"), "{reply}");
    }

    #[test]
    fn a_sketch_goes_with_its_dependents_after_a_dry_run() {
        let (mut s, sk) = part();
        let n = s.doc.features.len();
        let dry = run(&mut s, "selection.delete", json!({"items": [{"type": "feature", "id": sk}], "dry_run": true}));
        assert_eq!(s.doc.features.len(), n, "a dry run changes nothing");
        assert!(dry["deleted"].as_array().unwrap().len() >= 2, "the extrude goes with its sketch: {dry}");
        run(&mut s, "selection.delete", json!({"items": [{"type": "feature", "id": sk}]}));
        assert_eq!(bodies(&s), 1);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.features.len(), n);
        assert_eq!(bodies(&s), 2);
    }

    /// With the history rolled back, the checks before a delete look past the marker too (#3471):
    /// deleting the plate (or its extrude) there breaks the hole cut after the marker, and the
    /// confirmation must say so instead of the hole's error mark turning up only at the end.
    #[test]
    fn the_checks_before_a_delete_in_a_rolled_back_history_see_the_features_after_the_marker() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"base": [20, 10, -1], "radius": 2, "height": 10, "operation": "cut", "name": "Hole"}));
        let body = s.model.state().bodies[0].name.clone();
        let plate = s.doc.find_feature("Plate").unwrap().id;
        for marker in [None, Some(2)] {
            run(&mut s, "timeline.roll_to", marker.map_or(json!({}), |m| json!({"position": m})));
            let doc = s.doc.clone();
            let dry = run(&mut s, "selection.delete", json!({"items": [{"type": "body", "name": body}], "dry_run": true}));
            // At the end the plate's Remove goes after the hole; rolled back, before it.
            let breaks = if marker.is_some() { json!(["Hole"]) } else { json!([]) };
            assert_eq!(dry["would_fail"], breaks, "marker {marker:?}: {dry}");
            let deps = run(&mut s, "timeline.dependents", json!({"feature": plate}));
            assert_eq!(deps["would_fail"], json!(["Hole"]), "marker {marker:?}: {deps}");
            assert_eq!(*s.doc, *doc, "the checks change nothing");
            assert!(s.model.result(s.doc.find_feature("Hole").unwrap().id).is_some_and(|r| r.skipped == marker.is_some() && r.error.is_none()));
        }
        // Deleting anyway (rolled back) still reports what it broke.
        let done = run(&mut s, "selection.delete", json!({"items": [{"type": "body", "name": body}]}));
        assert_eq!(done["would_fail"], json!(["Hole"]), "{done}");
    }

    /// #6958: with `to_marker` a delete in a rolled-back history, its dry run and
    /// `timeline.dependents` build nothing after the marker: they name what they left unchecked, and
    /// still say what fails before it. Rolling on shows the failure left for later.
    #[test]
    fn a_delete_checked_to_the_marker_builds_nothing_after_it() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "operation": "new", "name": "Spare"}));
        for (name, x) in [("First", 10), ("Second", 20), ("Third", 30), ("Idle", 35)] {
            run(&mut s, "solid.cylinder", json!({"base": [x, 10, -1], "radius": 2, "height": 10, "operation": "cut", "name": name}));
        }
        run(&mut s, "timeline.suppress", json!({"feature": "Idle", "suppressed": true}));
        let id = |s: &Session, name: &str| s.doc.find_feature(name).unwrap().id;
        let (plate, spare) = (id(&s, "Plate"), id(&s, "Spare"));
        let items = json!([{"type": "feature", "id": plate}, {"type": "feature", "id": spare}]);
        // First is before the marker, Second and Third after it.
        run(&mut s, "timeline.roll_to", json!({"position": 4}));
        *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::default();
        let cached = |s: &Session| s.model.cache.lock().map(|c| c.len()).unwrap_or(0);
        let doc = s.doc.clone();
        let deps = run(&mut s, "timeline.dependents", json!({"features": [plate, spare], "to_marker": true}));
        assert_eq!((&deps["would_fail"], &deps["unchecked"]), (&json!(["First"]), &json!(["Second", "Third"])), "{deps}");
        assert_eq!(deps["deleted_with_it"], json!([]), "the two asked about are not named: {deps}");
        let dry = run(&mut s, "selection.delete", json!({"items": items, "dry_run": true, "to_marker": true}));
        assert_eq!((&dry["would_fail"], &dry["unchecked"]), (&json!(["First"]), &json!(["Second", "Third"])), "{dry}");
        assert_eq!(*s.doc, *doc, "the checks change nothing");
        let to_marker = cached(&s);
        // Without it the whole history is checked, as before, and nothing is left unchecked.
        let whole = run(&mut s, "timeline.dependents", json!({"features": [plate, spare]}));
        assert_eq!(whole["would_fail"], json!(["First", "Second", "Third"]), "{whole}");
        assert!(whole.get("unchecked").is_none(), "{whole}");
        assert!(cached(&s) > to_marker, "the later features were built only now");
        for (command, params, fails) in [
            ("timeline.delete", json!({"features": [plate, spare], "to_marker": true}), "failing"),
            ("selection.delete", json!({"items": items, "to_marker": true}), "would_fail"),
        ] {
            let done = run(&mut s, command, params);
            assert_eq!(done["unchecked"], json!(["Second", "Third"]), "{command}: {done}");
            assert_eq!(done[fails].as_array().map(Vec::len), Some(1), "{command}: {done}");
            run(&mut s, "timeline.roll_to", json!({}));
            assert!(s.model.result(id(&s, "Third")).is_some_and(|r| r.error.is_some()), "{command}: shown once the marker moves on");
            run(&mut s, "timeline.roll_to", json!({"position": 2}));
            run(&mut s, "edit.undo", json!({}));
            while s.doc.feature(plate).is_none() {
                run(&mut s, "edit.undo", json!({}));
            }
            run(&mut s, "timeline.roll_to", json!({"position": 4}));
        }
        // At the end of the history there is nothing to leave out.
        run(&mut s, "timeline.roll_to", json!({}));
        let end = run(&mut s, "timeline.dependents", json!({"features": [plate, spare], "to_marker": true}));
        assert_eq!(end["would_fail"], json!(["First", "Second", "Third"]), "{end}");
        assert!(end.get("unchecked").is_none(), "{end}");
    }

    /// Deleting a dimension of a sketch with a rolled-back history after it (#7253): the sketch
    /// keeps its geometry, so the check before the delete does not build the features after the
    /// marker again (that took minutes on a long history). A deleted line still breaks them, and
    /// the check still says so.
    #[test]
    fn deleting_a_dimension_in_a_rolled_back_history_builds_nothing_after_the_marker() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [30, 20], [10, 20]], "closed": true}));
        let lines: Vec<String> = s.model.state().sketch(sk).unwrap().sketch.curves.iter().map(|c| c.id.clone()).collect();
        let param = run(&mut s, "sketch.dimension", json!({"entities": [lines[0], lines[1]], "type": "angle"}))["param"].as_str().map(str::to_string);
        let angle = s.model.state().sketch(sk).unwrap().sketch.constraints.iter().find(|c| param.is_some() && c.param == param).unwrap().id.clone();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate"}));
        let later = 6;
        for i in 0..later {
            run(&mut s, "solid.cylinder", json!({"base": [12 + 3 * i, 8, -1], "radius": 1, "height": 10, "operation": "cut"}));
        }
        run(&mut s, "timeline.roll_to", json!({"position": 1}));
        run(&mut s, "sketch.edit", json!({"sketch": sk}));
        let cached = |s: &Session| s.model.cache.lock().map(|c| c.len()).unwrap_or(0);
        let before = cached(&s);
        let doc = s.doc.clone();
        let items = json!([{"type": "sketch_constraint", "id": angle}]);
        let dry = run(&mut s, "selection.delete", json!({"items": items, "dry_run": true}));
        assert_eq!((&dry["deleted"], &dry["would_fail"]), (&json!([]), &json!([])), "{dry}");
        assert_eq!(*s.doc, *doc, "the check changes nothing");
        // The sketch itself is solved again; Plate and the cuts are not built.
        let built = cached(&s).saturating_sub(before);
        assert!(built < later, "{built} results built for the check");
        let line = json!([{"type": "sketch_curve", "id": lines[1]}]);
        let dry = run(&mut s, "selection.delete", json!({"items": line, "dry_run": true}));
        assert_eq!(dry["would_fail"], json!([]), "later failures wait for Finish Sketch: {dry}");
        run(&mut s, "selection.delete", json!({"items": items}));
        assert!(s.model.state().sketch(sk).unwrap().sketch.constraints.iter().all(|c| c.id != angle));
    }

    /// A geometry-changing delete checks only the open sketch. Finishing the edit
    /// restores the history and exposes the broken extrusion then, not on Delete.
    #[test]
    fn a_sketch_delete_defers_later_failures_until_finish() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        let outline = run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [30, 20], [10, 20]], "closed": true}))["curves"][0]
            .as_str()
            .unwrap()
            .to_string();
        let hole = run(&mut s, "sketch.circle.center", json!({"center": [30, 15], "radius": 2}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        // The plate is picked: left to the default, it would take the hole's circle alone once the
        // outline is gone, as an extrude made then does (#33362).
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate", "profiles": [{"point": [5, 2]}]}));
        for i in 0..6 {
            run(&mut s, "solid.cylinder", json!({"base": [12 + 3 * i, 8, -1], "radius": 1, "height": 10, "operation": "cut"}));
        }
        run(&mut s, "sketch.edit", json!({"sketch": sk}));
        *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let doc = s.doc.clone();
        let dry = run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_curve", "id": hole}], "dry_run": true}));
        assert_eq!(dry["would_fail"], json!([]), "{dry}");
        let dry = run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_curve", "id": outline}], "dry_run": true}));
        assert_eq!(dry["would_fail"], json!([]), "later failures wait for Finish Sketch: {dry}");
        let profile = s.model.state().sketch(sk).unwrap().profiles.iter().position(|p| p.outer_curves.contains(&outline)).unwrap();
        let dry = run(&mut s, "selection.delete", json!({"items": [{"type": "profile", "sketch": sk, "index": profile}], "dry_run": true}));
        assert_eq!(dry["would_fail"], json!([]), "profile failures also wait for Finish Sketch: {dry}");
        assert_eq!(*s.doc, *doc, "the checks change nothing");
        let deleted = run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_curve", "id": outline}]}));
        assert_eq!(deleted["would_fail"], json!([]));
        run(&mut s, "sketch.finish", json!({}));
        assert!(s.model.results.iter().any(|r| r.name == "Plate" && r.error.is_some()));
    }

    /// Structural delete preparation must not close the sketch before its curves go.
    #[test]
    fn a_sketch_delete_mixed_with_a_feature_keeps_both_deletions() {
        let mut s = Session::default();
        let spare = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        let curve = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}))["curves"][0].as_str().unwrap().to_string();
        let items = json!([{"type": "sketch_curve", "id": curve}, {"type": "feature", "id": spare}]);
        let before = s.doc.clone();
        run(&mut s, "selection.delete", json!({"items": items, "dry_run": true}));
        assert_eq!(*s.doc, *before, "checking leaves both items intact");
        let deleted = run(&mut s, "selection.delete", json!({"items": items}));
        assert_eq!(deleted["skipped"], json!([]), "{deleted}");
        assert!(s.doc.feature(spare).is_none());
        assert!(s.doc.sketch(sk).unwrap().curve_index(&curve).is_none());
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.feature(spare).is_some());
        assert!(s.doc.sketch(sk).unwrap().curve_index(&curve).is_some());
    }

    /// A geometry-changing sketch delete must not evaluate the later extrusion and cuts,
    /// even with a cache too small to keep states. Count kept results, not elapsed time.
    #[test]
    fn a_sketch_delete_builds_no_later_history() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [30, 20], [10, 20]], "closed": true}));
        let hole = run(&mut s, "sketch.circle.center", json!({"center": [30, 15], "radius": 2}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate"}));
        let later = 6;
        for i in 0..later {
            run(&mut s, "solid.cylinder", json!({"base": [12 + 3 * i, 8, -1], "radius": 1, "height": 10, "operation": "cut"}));
        }
        run(&mut s, "timeline.roll_to", json!({"position": 1}));
        run(&mut s, "sketch.edit", json!({"sketch": sk}));
        // A cache too small to keep a state, as on a large design: only what is kept carries over.
        *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let items = json!([{"type": "sketch_curve", "id": hole}]);
        let ahead = s.ahead();
        let kept = ahead.kept();
        let replies = ahead.replies(&[("selection.delete".to_string(), json!({"items": items, "dry_run": true}))]);
        assert!(replies.iter().all(Result::is_ok), "{replies:?}");
        let built = kept.len();
        assert!(built < later, "only the sketch should be built: {built} results");
        s.model.keep(Some(kept.clone()));
        run(&mut s, "selection.delete", json!({"items": items}));
        s.model.keep(None);
        assert_eq!(kept.len(), built, "the delete found everything it builds among what the check kept");
        assert!(s.model.state().sketch(sk).unwrap().sketch.curves.iter().all(|c| c.id != hole));
    }

    /// A geometry-changing sketch delete must not evaluate the later extrusion and cuts,
    /// even with a cache too small to keep states. Count kept results, not elapsed time.
    #[test]
    fn an_active_profile_delete_builds_no_later_history() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [30, 20], [10, 20]], "closed": true}));
        let hole = run(&mut s, "sketch.circle.center", json!({"center": [30, 15], "radius": 2}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 5, "name": "Plate"}));
        let later = 6;
        for i in 0..later {
            run(&mut s, "solid.cylinder", json!({"base": [12 + 3 * i, 8, -1], "radius": 1, "height": 10, "operation": "cut"}));
        }
        run(&mut s, "timeline.roll_to", json!({"position": 1}));
        run(&mut s, "sketch.edit", json!({"sketch": sk}));
        // A cache too small to keep a state, as on a large design: only what is kept carries over.
        *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let profile = s.model.state().sketch(sk).unwrap().profiles.iter().position(|p| p.outer_curves.contains(&hole)).unwrap();
        let items = json!([{"type": "profile", "sketch": sk, "index": profile}]);
        let ahead = s.ahead();
        let kept = ahead.kept();
        let replies = ahead.replies(&[("selection.delete".to_string(), json!({"items": items, "dry_run": true}))]);
        assert!(replies.iter().all(Result::is_ok), "{replies:?}");
        let built = kept.len();
        assert!(built < later, "only the sketch should be built: {built} results");
        s.model.keep(Some(kept.clone()));
        run(&mut s, "selection.delete", json!({"items": items}));
        s.model.keep(None);
        assert_eq!(kept.len(), built, "the delete found everything it builds among what the check kept");
        assert!(s.model.state().sketch(sk).unwrap().sketch.curves.iter().all(|c| c.id != hole));
    }

    /// A body Delete removes, and a placement Delete takes, leave no hide, lock or see-through
    /// behind: the next body with that name starts shown, unlocked and opaque. Undo gives them
    /// back with the body.
    #[test]
    fn a_new_body_does_not_take_a_removed_bodys_or_a_deleted_placements_display_state() {
        // A body removed from the Browser.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "A"}));
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": ["A"]}));
        run(&mut s, "browser.visibility", json!({"items": ["A"], "visible": false}));
        s.visibility.locked_bodies.push("A".into());
        let before = s.visibility.clone();
        run(&mut s, "selection.delete", json!({"items": [{"type": "body", "name": "A"}]}));
        run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [20, 0, 0], "body_name": "A"}));
        assert!(s.body_visible("A") && s.visibility.locked_bodies.is_empty() && s.visibility.opacity.bodies().is_empty(), "{:?}", s.visibility);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility, before, "undo gives the removed body its state back");

        // The last of three placements of a part.
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "K"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Lid"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        for x in [20, 40] {
            run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [x, 0, 0]}));
        }
        let third = s.doc.occurrences.last().map(|o| o.id).unwrap();
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": ["Lid (K:3)"]}));
        run(&mut s, "browser.visibility", json!({"items": ["Lid (K:3)"], "visible": false}));
        s.visibility.locked_bodies.push("Lid (K:3)".into());
        s.visibility.locked_bodies.push("Lid (K:2)".into());
        let before = s.visibility.clone();
        run(&mut s, "selection.delete", json!({"occurrences": [third.to_string()]}));
        assert!(s.visibility.hidden_bodies.is_empty(), "{:?}", s.visibility);
        assert!(s.visibility.opacity.bodies().is_empty(), "{:?}", s.visibility);
        assert_eq!(s.visibility.locked_bodies, ["Lid (K:2)"], "a body still there keeps its lock");
        run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [60, 0, 0]}));
        assert!(s.body_visible("Lid (K:3)"), "{:?}", s.visibility);
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility, before, "undo gives the placement its state back");
    }

    /// Three placements of a part, 10 mm cubes at x = 0, 30 and 60, with the design active.
    fn three_blocks() -> Session {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        for x in [30, 60] {
            run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [x, 0, 0]}));
        }
        s
    }

    /// A new placement takes the number of a deleted one (`Part:3`), but not what the design had
    /// saved for it: an intended contact would hide a real clash of the new part, and a named
    /// selection would select it.
    #[test]
    fn a_new_placement_does_not_take_a_deleted_ones_contacts_and_named_selections() {
        let mut s = three_blocks();
        run(&mut s, "assembly.intended_contact.add", json!({"a": "Block (Part:3)", "b": "Block (Part:2)", "reason": "glued"}));
        let items = json!([{"type": "body", "name": "Block (Part:3)"}, {"type": "face", "body": "Block (Part:3)", "index": 0}]);
        run(&mut s, "named_selection.save", json!({"name": "Third", "items": items}));
        let before = s.doc.clone();
        run(&mut s, "selection.delete", json!({"occurrences": ["Part:3"]}));
        // 5 mm into Part:2: a clash of 5 x 10 x 10 mm.
        run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [35, 0, 0]}));
        assert_eq!(s.doc.occurrences.last().unwrap().name, "Part:3", "the number is used again");

        let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
        assert_eq!(
            (&listed["contacts"][0]["a"]["body"], &listed["contacts"][0]["a"]["found"]),
            (&json!("Block (Part:3)"), &json!(false)),
            "{listed}"
        );
        let found = run(&mut s, "inspect.interference", json!({}));
        assert_eq!(found["count"], 1, "{found}");
        assert!((found["interferences"][0]["volume_mm3"].as_f64().unwrap() - 500.0).abs() < 1e-6, "{found}");
        assert!(!found["interferences"][0]["intent"].as_str().unwrap_or_default().contains("declared"), "a clash of the new part: {found}");
        let applied = run(&mut s, "named_selection.apply", json!({"selection": "Third"}));
        assert_eq!((&applied["selected"], &applied["skipped"]), (&json!(0), &json!(2)), "{applied}");

        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.assembly.intended_contacts, before.assembly.intended_contacts, "undo gives the placement its contact back");
        assert_eq!(s.doc.named_selections, before.named_selections);
    }

    /// A component's first placement shows its bodies under their own names, so when it is deleted
    /// the next placement takes those names over (`Block (Part:2)` becomes `Block`). What was
    /// saved, hidden, locked or see-through stays with the placement it was set on.
    #[test]
    fn what_is_kept_by_name_stays_with_its_placement_when_the_first_one_is_deleted() {
        let mut s = three_blocks();
        for (a, reason) in [("Block", "first"), ("Block (Part:2)", "second")] {
            run(&mut s, "assembly.intended_contact.add", json!({"a": a, "b": "Block (Part:3)", "reason": reason}));
        }
        run(&mut s, "named_selection.save", json!({"name": "First", "items": [{"type": "body", "name": "Block"}]}));
        run(&mut s, "named_selection.save", json!({"name": "Second", "items": [{"type": "body", "name": "Block (Part:2)"}]}));
        run(&mut s, "browser.visibility", json!({"items": ["Block"], "visible": false}));
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": ["Block (Part:2)"]}));
        s.visibility.locked_bodies.push("Block (Part:2)".into());
        let before = s.visibility.clone();
        run(&mut s, "selection.delete", json!({"occurrences": ["Part:1"]}));

        let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
        let sides: Vec<_> = listed["contacts"].as_array().unwrap().iter().map(|c| (c["a"]["found"].clone(), c["reason"].clone())).collect();
        assert_eq!(sides, [(json!(false), json!("first")), (json!(true), json!("second"))], "{listed}");
        assert_eq!(listed["contacts"][1]["a"]["body"], "Block", "{listed}");
        assert_eq!(run(&mut s, "named_selection.apply", json!({"selection": "First"}))["selected"], 0);
        assert_eq!(run(&mut s, "named_selection.apply", json!({"selection": "Second"}))["selected"], 1);
        assert!(s.body_visible("Block"), "the hidden one went: {:?}", s.visibility);
        assert_eq!(s.visibility.locked_bodies, ["Block"], "the lock followed Part:2");
        assert_eq!(s.visibility.opacity.body("Block"), 30, "{:?}", s.visibility);

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.visibility, before, "undo gives each placement its state back");
    }

    /// A body picked on any placement of its part, solid or mesh, is removed from the part, once
    /// however many placements it is picked on. A name that is no body is named in `skipped`, and
    /// a vertex of a body that goes is not said to need its body picked.
    #[test]
    fn a_body_picked_on_another_placement_is_removed_from_its_part() {
        for mesh in [false, true] {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "K"}));
            if mesh {
                crate::tests::insert_mesh_box(&mut s, "Lid");
            } else {
                run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Lid"}));
            }
            run(&mut s, "component.activate", json!({"component": "K"}));
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 40, 0], "body_name": "Base"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [20, 0, 0]}));
            // The name the second placement shows a body under: an imported mesh is in a component
            // of its own inside K.
            let world = s.world_state().unwrap();
            let copy = |own: &str| world.bodies.iter().find(|b| b.definition_name() == own && b.name != own).map(|b| b.name.clone()).unwrap();
            let (lid, base) = (copy("Lid"), copy("Base"));
            let body = |name: &str| json!({"type": "body", "name": name});
            let vertex = json!({"type": "vertex", "body": "Lid", "index": 0, "point": [0, 0, 0]});
            for (picked, gone, left, skipped) in [
                (json!([body(&lid)]), json!(["Lid"]), vec!["Base"], json!([])),
                (json!([body("Base"), body(&lid)]), json!(["Base", "Lid"]), vec![], json!([])),
                (json!([body("Lid"), body(&base), body(&lid)]), json!(["Lid", "Base"]), vec![], json!([])),
                (json!([body(&lid), body("Nope")]), json!(["Lid"]), vec!["Base"], json!(["no body `Nope`"])),
                (json!([body(&lid), vertex]), json!(["Lid"]), vec!["Base"], json!(["edges and vertices are deleted with their body or face"])),
            ] {
                let r = run(&mut s, "selection.delete", json!({"items": picked}));
                let what = format!("mesh {mesh}, {picked}: {r}");
                assert_eq!((&r["bodies"], &r["skipped"]), (&gone, &skipped), "{what}");
                let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
                assert_eq!(names, left, "{what}");
                assert_eq!(s.world_state().unwrap().bodies.len(), 2 * left.len(), "{what}: gone from both placements");
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(bodies(&s), 2, "{what}: one undo step");
            }
            if mesh {
                // A click on a mesh picks one of its faces, which stands for the mesh.
                let face = json!({"type": "face", "body": lid, "index": 0, "point": [20, 0, 0]});
                assert_eq!(run(&mut s, "selection.delete", json!({"items": [face]}))["bodies"], json!(["Lid"]));
                run(&mut s, "edit.undo", json!({}));
            }
            let e = s.execute("selection.delete", &json!({"items": [body("Nope")]})).unwrap_err().to_string();
            assert!(e.contains("no body `Nope`"), "{e}");
            // Deleting every body leaves one that is locked on either placement.
            for locked in ["Lid", lid.as_str()] {
                s.visibility.locked_bodies = vec![locked.to_string()];
                let found = s.locked_on_any_placement(["Lid", lid.as_str(), "Base"]);
                assert_eq!(found, [String::from("Lid"), lid.clone()].into(), "{locked}");
                assert_eq!(run(&mut s, "selection.delete", json!({"all_bodies": true}))["bodies"], json!(["Base"]), "{locked} is locked");
                run(&mut s, "edit.undo", json!({}));
            }
        }
    }

    /// Two placements that show different bodies under one name: the name means neither, so a
    /// delete of it is refused and takes no body.
    #[test]
    fn a_name_two_placements_share_deletes_neither_body() {
        let mut s = Session::default();
        for (component, body) in [("A (B", "C"), ("B", "C (A")] {
            run(&mut s, "component.create", json!({"name": component}));
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": body}));
            run(&mut s, "component.activate", json!({"component": 0}));
        }
        for component in ["A (B", "B"] {
            run(&mut s, "occurrence.copy", json!({"component": component, "translate": [20, 0, 0]}));
        }
        let shown: Vec<String> = s.body_frames().iter().map(|(world, ..)| world.clone()).collect();
        let shared = shown.iter().find(|name| shown.iter().filter(|other| other == name).count() == 2).unwrap_or_else(|| panic!("{shown:?}"));
        let e = s.execute("selection.delete", &json!({"items": [{"type": "body", "name": shared}]})).unwrap_err().to_string();
        assert!(e.contains(&format!("no body `{shared}`")), "{e}");
        assert_eq!(bodies(&s), 2);
    }

    /// A body removed from a part placed several times leaves no hide, lock or see-through behind in
    /// any of the placements, nested ones included, whether Delete runs here or on a copy taken in
    /// as the window does. The part's other body keeps its own, and Undo gives all of it back.
    #[test]
    fn a_new_body_does_not_take_a_removed_bodys_state_in_the_parts_other_placements() {
        for (nested, on_a_copy) in [(false, false), (false, true), (true, false), (true, true)] {
            let what = format!("nested={nested} on_a_copy={on_a_copy}");
            let mut s = Session::default();
            if nested {
                run(&mut s, "component.create", json!({"name": "Sub"}));
                run(&mut s, "component.create", json!({"name": "K", "parent": "Sub"}));
            } else {
                run(&mut s, "component.create", json!({"name": "K"}));
            }
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Lid"}));
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 10, 0], "body_name": "Base"}));
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [20, 0, 0]}));
            if nested {
                run(&mut s, "occurrence.copy", json!({"component": "Sub", "translate": [0, 0, 40]}));
            }
            // Each body's names past the first placement, which shows the body's plain name.
            let others = |s: &Session, body: &str| -> Vec<String> {
                let mut names: Vec<String> =
                    s.placed_body_names().into_iter().filter(|((source, _), name)| source == body && name != body).map(|(_, name)| name).collect();
                names.sort();
                names
            };
            let (lids, bases) = (others(&s, "Lid"), others(&s, "Base"));
            assert_eq!(lids.len(), if nested { 3 } else { 1 }, "{what}: {lids:?}");
            if !nested {
                assert_eq!(lids, ["Lid (K:2)"]);
            }
            let all: Vec<String> = lids.iter().chain(&bases).cloned().collect();
            run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": all}));
            run(&mut s, "browser.visibility", json!({"items": all, "visible": false}));
            s.visibility.locked_bodies = all.clone();
            let before = s.visibility.clone();
            let delete = json!({"items": [{"type": "body", "name": "Lid"}]});
            if on_a_copy {
                let mut copy = s.scratch();
                run(&mut copy, "selection.delete", delete);
                s.accept_computed(copy).unwrap();
            } else {
                run(&mut s, "selection.delete", delete);
            }
            let only_bases = |s: &Session| {
                let mut hidden = s.visibility.hidden_bodies.clone();
                hidden.sort();
                assert_eq!(hidden, bases, "{what}: hidden");
                assert_eq!(s.visibility.locked_bodies, bases, "{what}: locked");
                assert_eq!(s.visibility.opacity.bodies().keys().cloned().collect::<Vec<_>>(), bases, "{what}: see-through");
            };
            only_bases(&s);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.visibility, before, "{what}: undo gives every placement its state back");
            run(&mut s, "edit.redo", json!({}));
            only_bases(&s);
            run(&mut s, "component.activate", json!({"component": "K"}));
            run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [0, 20, 0], "body_name": "Lid"}));
            assert_eq!(others(&s, "Lid"), lids, "{what}: the new body takes the freed names");
            assert!(lids.iter().all(|name| s.body_visible(name)), "{what}: {:?}", s.visibility.hidden_bodies);
        }
    }

    /// Delete as the window runs it, on a copy of the session taken in with `accept_computed`: the
    /// removed body's see-through setting goes too, so a body of that name later starts opaque.
    #[test]
    fn a_removed_bodys_see_through_setting_is_forgotten_when_the_delete_runs_on_a_copy() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "B"}));
        run(&mut s, "browser.opacity", json!({"percent": 30, "bodies": ["A"]}));
        run(&mut s, "browser.opacity", json!({"percent": 60, "bodies": ["B"]}));
        let mut copy = s.scratch();
        run(&mut copy, "selection.delete", json!({"items": [{"type": "body", "name": "A"}]}));
        s.accept_computed(copy).unwrap();
        assert_eq!(s.visibility.opacity.bodies().keys().collect::<Vec<_>>(), ["B"], "{:?}", s.visibility.opacity.bodies());
        run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [40, 0, 0], "body_name": "A"}));
        assert!(s.visibility.opacity.bodies().get("A").is_none());
    }

    #[test]
    fn mixed_selection_is_one_undo_step() {
        let (mut s, _) = part();
        let body = s.model.state().bodies[1].name.clone();
        let depth = s.undo.len();
        let n = s.doc.features.len();
        let r = run(
            &mut s,
            "selection.delete",
            json!({"items": [{"type": "body", "name": body}, {"type": "plane", "name": "Plane1"}, {"type": "plane", "name": "XY"}]}),
        );
        assert_eq!(bodies(&s), 1, "{r}");
        assert!(s.doc.find_feature("Plane1").is_none());
        assert_eq!(r["skipped"][0], "the origin planes can't be deleted");
        assert!(r.get("tables").is_none(), "a model delete has no drawing table list");
        assert_eq!(s.undo.len(), depth + 1);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((bodies(&s), s.doc.features.len()), (2, n));
    }

    #[test]
    fn construction_axis_deletes_with_dry_run_and_undo_but_origin_axes_are_refused() {
        let mut s = Session::default();
        run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [1, 2, 3]}, "name": "CustomAxis"}));
        let axis = s.doc.find_feature("CustomAxis").unwrap().id;
        let depth = s.undo.len();
        let items = json!([{"type": "axis", "name": "CustomAxis"}, {"type": "axis", "name": "X"}]);
        let dry = run(&mut s, "selection.delete", json!({"items": items, "dry_run": true}));
        assert_eq!(dry["deleted"], json!(["CustomAxis"]));
        assert_eq!(dry["skipped"], json!(["the origin axes can't be deleted"]));
        assert!(s.doc.feature(axis).is_some());
        assert_eq!(s.undo.len(), depth);
        let deleted = run(&mut s, "selection.delete", json!({"items": items}));
        assert_eq!(deleted, dry);
        assert!(s.doc.feature(axis).is_none());
        assert_eq!(s.undo.len(), depth + 1);
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.feature(axis).is_some());
        for name in ["X", "Y", "Z"] {
            let error = s.execute("selection.delete", &json!({"items": [{"type": "axis", "name": name}]})).unwrap_err();
            assert!(error.to_string().contains("the origin axes can't be deleted"), "{error}");
            assert!(s.doc.feature(axis).is_some());
        }
    }

    /// A plane given by name only (no feature id) is the active component's own, as every other
    /// command finds a construction plane by name (#28953): two components may each hold a `Mid`.
    #[test]
    fn a_plane_given_by_name_deletes_the_active_components_own() {
        let mut s = Session::default();
        let plane = |s: &mut Session, component: &str, offset: f64| {
            run(s, "component.create", json!({"name": component, "parent": 0}));
            run(s, "construct.plane.offset", json!({"base": "XY", "offset": offset, "name": "Mid"}))["feature"].as_u64().unwrap()
        };
        let left = plane(&mut s, "Left", 5.0);
        let right = plane(&mut s, "Right", 7.0);
        run(&mut s, "selection.delete", json!({"items": [{"type": "plane", "name": "Mid"}]}));
        assert!(s.doc.feature(left).is_some(), "Left's `Mid` stays");
        assert!(s.doc.feature(right).is_none(), "the active component's own `Mid` goes");
    }

    /// The edge of the first body all of whose points satisfy `on`, as a pick.
    fn edge_pick(s: &Session, on: impl Fn(cad_values::Vec3) -> bool) -> Value {
        let world = s.world_state().unwrap();
        let body = &world.bodies[0];
        let mesh = body.mesh();
        let index = mesh.edges.iter().position(|e| e.iter().all(|p| on(*p))).expect("edge");
        let points = &mesh.edges[index];
        json!({"type": "edge", "body": body.name, "index": index, "point": points[points.len() / 2]})
    }

    /// An edge has no Delete of its own, so its refusal says which face to pick instead (#36037):
    /// a hole's wall for its rim, else the faces beside the edge by their kind and the way a flat
    /// one faces.
    #[test]
    fn a_refused_edge_names_the_face_to_delete_instead() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 8}));
        let why = |s: &mut Session, items: Value| s.execute("selection.delete", &json!({"items": items})).unwrap_err().to_string();
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        for z in [0.0, 10.0] {
            let rim = edge_pick(&s, |p| near(p.z, z) && p.x > 15.0 && p.x < 25.0 && p.y > 10.0 && p.y < 20.0);
            let e = why(&mut s, json!([rim]));
            assert!(e.contains("select the hole's wall, the cylindrical face inside the hole, and delete that instead"), "{e}");
        }
        let side = edge_pick(&s, |p| near(p.x, 40.0) && near(p.z, 10.0));
        let e = why(&mut s, json!([side]));
        assert!(e.contains("the flat face facing +X") && e.contains("the flat face facing +Z") && !e.contains("hole"), "{e}");

        // No face is named for a vertex, a pick that is no longer on its edge or an edge that is not there.
        let mut stale = side.clone();
        stale["point"] = json!([20, 15, 5]);
        let mut gone = side.clone();
        gone["index"] = json!(usize::MAX);
        let vertex = json!({"type": "vertex", "body": "Block", "point": [40, 30, 10]});
        for (item, what) in [(stale, "an edge"), (gone, "an edge"), (vertex, "a vertex")] {
            let e = why(&mut s, json!([item]));
            assert!(e.contains(&format!("{what} can't be deleted on its own")) && e.contains("or its body") && !e.contains("facing"), "{e}");
        }

        // With its body picked too, the edge goes with the body: there is nothing else to pick.
        let dry = run(&mut s, "selection.delete", json!({"items": [side, {"type": "body", "name": "Block"}], "dry_run": true}));
        assert_eq!(dry["skipped"], json!(["edges and vertices are deleted with their body or face"]), "{dry}");

        // Doing what the rim's refusal says closes the hole: 40 x 30 x 10.
        let wall = json!({"type": "face", "body": "Block", "index": 0, "point": [24, 15, 5]});
        run(&mut s, "selection.delete", json!({"items": [wall]}));
        let state = s.model.state();
        assert_eq!(state.bodies[0].body.face_count(), 6);
        let volume = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
        assert!((volume - 12000.0).abs() < 1e-6, "{volume}");
    }

    /// The foot of a round boss is a closed circle on a cylinder too, but the cylinder is the
    /// boss's outside: it is not called a hole.
    #[test]
    fn a_refused_edge_at_a_boss_is_not_called_a_hole() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "solid.cylinder", json!({"base": [20, 15, 10], "radius": 4, "height": 6, "operation": "join"}));
        let foot = edge_pick(&s, |p| (p.z - 10.0).abs() < 1e-6 && p.x > 15.0 && p.x < 25.0 && p.y > 10.0 && p.y < 20.0);
        let e = s.execute("selection.delete", &json!({"items": [foot]})).unwrap_err().to_string();
        assert!(e.contains("the cylindrical face") && e.contains("the flat face facing +Z") && !e.contains("hole"), "{e}");
    }

    #[test]
    fn faces_alone_are_refused_and_hostile_input_too() {
        let (mut s, _) = part();
        let b = s.model.state().bodies[0].name.clone();
        let e = s.execute("selection.delete", &json!({"items": [{"type": "face", "body": b, "index": 0, "point": [0, 0, 0]}]})).unwrap_err();
        // A side of the part its neighbours can't close: Delete Face refuses it.
        assert!(e.to_string().contains("Delete Face"), "{e}");
        for p in [
            json!({}),
            json!({"items": "x"}),
            json!({"items": [{"type": "nope"}]}),
            json!({"items": [{"type": "feature", "id": 999}]}),
            json!({"components": ["0"]}),
        ] {
            assert!(s.execute("selection.delete", &p).is_err(), "{p}");
        }
    }

    fn item(drawing: u64, object: u64) -> Value {
        json!({"type": "drawing", "drawing": ids::encode(drawing), "object": ids::encode(object)})
    }

    /// A GD&T frame and a datum feature are drawing objects too: `selection.delete` takes them
    /// together in one undo step, and the rest of the sheet stays.
    #[test]
    fn a_feature_frame_and_a_datum_delete_together_with_one_undo_step() {
        let (mut s, [front, ..], dimension, _, drawing) = sheet_objects();
        let state = s.model.state();
        let mesh = state.body("Block").unwrap().mesh();
        let top = mesh.edges.iter().position(|line| line.len() >= 2 && line.iter().all(|p| p.y.abs() < 1e-9 && (p.z - 20.0).abs() < 1e-9)).unwrap();
        let (view, edge) = (ids::encode(front), json!({"edge": {"body": "Block", "index": top}}));
        let datum = run(&mut s, "drawing.gdt.datum.add", json!({"view": view, "controls": edge.clone(), "at": [0, 30]}))["datum"].clone();
        let frame = json!({"view": view, "controls": edge, "at": [10, 40], "characteristic": "parallelism", "tolerance_mm": 0.05, "datums": [{"letters": "A"}]});
        let frame = run(&mut s, "drawing.gdt.frame.add", frame)["frame"].clone();
        let (frame_id, datum_id) = (ids::decode(frame.as_str().unwrap()).unwrap(), ids::decode(datum.as_str().unwrap()).unwrap());
        let (before, steps) = (s.drawing("test").unwrap().clone(), s.undo.len());
        let deleted = run(&mut s, "selection.delete", json!({"items": [item(drawing, frame_id), item(drawing, datum_id)]}));
        assert_eq!((&deleted["feature_frames"], &deleted["datum_features"]), (&json!([frame]), &json!([datum])));
        assert_eq!(s.undo.len(), steps + 1, "one undo step");
        let after = s.drawing("test").unwrap().clone();
        assert!(after.feature_frame(frame_id).is_none() && after.datum_feature(datum_id).is_none());
        assert!(after.view(front).is_some() && after.dimension(dimension).is_some(), "the rest of the sheet stays");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.drawing("test").unwrap(), &before);
    }
    /// Tables are drawing objects even on a sheet with no views. Select All stays on the requested
    /// sheet, and selecting either table kind changes neither the document nor its history.
    #[test]
    fn tables_are_selected_by_id_and_select_all_stays_on_its_sheet() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 4}));
        run(&mut s, "drawing.create", json!({}));
        run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
        let mut tables = Vec::new();
        for (sheet, kind) in [("Sheet 1", "parts_list"), ("Sheet 1", "revision"), ("Other", "parts_list")] {
            let made = run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": kind}));
            tables.push(ids::decode(made["table"].as_str().unwrap()).unwrap());
        }
        let drawing = s.open_drawing.unwrap();
        let (before, steps) = (s.doc.clone(), s.undo.len());
        for table in &tables {
            let selected = run(&mut s, "select.set", json!({"items": [item(drawing, *table)]}));
            assert_eq!(selected["selected"], json!(1));
            assert_eq!(s.selection, [Sel::Drawing { drawing, object: *table }]);
        }
        let all = run(&mut s, "select.all", json!({"sheet": "Other"}));
        assert_eq!(all["selected"], json!(1));
        assert_eq!(s.selection, [Sel::Drawing { drawing, object: tables[2] }]);
        let all = run(&mut s, "select.all", json!({}));
        assert_eq!(all["selected"], json!(2));
        assert_eq!(s.selection.len(), 2);
        for table in &tables[..2] {
            assert!(s.selection.contains(&Sel::Drawing { drawing, object: *table }));
        }
        assert!(Arc::ptr_eq(&before, &s.doc));
        assert_eq!(s.undo.len(), steps);
    }

    /// Shared Delete takes both table kinds and a dimension in one step, unlinks a surviving balloon,
    /// and leaves the other sheet's table untouched. Undo/Redo preserve the exact records and ids.
    #[test]
    fn selected_tables_delete_with_annotations_and_restore_their_ids() {
        let (mut s, [front, ..], dimension, balloon, drawing) = sheet_objects();
        let made = run(&mut s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": "parts_list"}));
        let table = ids::decode(made["table"].as_str().unwrap()).unwrap();
        let made = run(&mut s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": "revision"}));
        let revision = ids::decode(made["table"].as_str().unwrap()).unwrap();
        run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
        let made = run(&mut s, "drawing.table.add", json!({"sheet": "Other", "kind": "revision"}));
        let other = ids::decode(made["table"].as_str().unwrap()).unwrap();
        run(&mut s, "drawing.balloon.edit", json!({"balloon": ids::encode(balloon), "set": {"parts_list": ids::encode(table)}}));
        let before = s.drawing("test").unwrap().clone();
        let kept = before.tables.by_id(other).unwrap().clone();
        let items = json!([item(drawing, table), item(drawing, revision), item(drawing, dimension), item(drawing, table)]);
        run(&mut s, "select.set", json!({"items": [item(drawing, table), item(drawing, revision), item(drawing, dimension)]}));
        let (doc, selection, steps) = (s.doc.clone(), s.selection.clone(), s.undo.len());
        let dry = run(&mut s, "selection.delete", json!({"items": items, "dry_run": true}));
        assert!(Arc::ptr_eq(&doc, &s.doc));
        assert_eq!(s.selection, selection);
        assert_eq!(s.undo.len(), steps);
        let deleted = run(&mut s, "selection.delete", json!({"items": items}));
        assert_eq!(deleted, dry);
        assert_eq!(deleted["dimensions"], json!([ids::encode(dimension)]));
        let mut tables = [table, revision];
        tables.sort_unstable();
        assert_eq!(deleted["tables"], json!(tables.map(ids::encode)));
        assert!(s.selection.is_empty());
        assert_eq!(s.undo.len(), steps + 1);
        assert_eq!(s.undo.last().unwrap().part, Some(drawing));
        let after = s.drawing("test").unwrap().clone();
        assert!(after.tables.by_id(table).is_none());
        assert!(after.tables.by_id(revision).is_none());
        assert!(after.dimension(dimension).is_none());
        assert!(after.view(front).is_some());
        assert_eq!(after.balloons.by_id(balloon).unwrap().parts_list, None);
        assert_eq!(after.tables.by_id(other).unwrap(), &kept);
        after.validate().unwrap();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.drawing("test").unwrap(), &before);
        run(&mut s, "select.set", json!({"items": [item(drawing, table)]}));
        assert_eq!(s.selection, [Sel::Drawing { drawing, object: table }]);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.drawing("test").unwrap(), &after);
        assert!(s.selection.is_empty());
    }

    /// A table alone is enough to delete, with a schema-valid reply naming it once in dry runs
    /// and real deletes. This also exercises the empty-selection guard without any annotations.
    #[test]
    fn tables_delete_alone_and_the_reply_matches_its_schema() {
        use crate::schema::delete::SelectionDeleteResult;
        use crate::schema::tests::conforms;
        use crate::schema::{ParamCheck, output_schema_for};

        let output = output_schema_for::<SelectionDeleteResult>();
        let output = output.as_value();
        for level in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
            let mut s = Session { param_check: level, ..Session::default() };
            run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 4}));
            run(&mut s, "drawing.create", json!({}));
            let drawing = s.open_drawing.unwrap();
            for kind in ["parts_list", "revision"] {
                let made = run(&mut s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": kind}));
                let table = ids::decode(made["table"].as_str().unwrap()).unwrap();
                let before = s.drawing("test").unwrap().clone();
                run(&mut s, "select.set", json!({"items": [item(drawing, table)]}));
                let (doc, steps) = (s.doc.clone(), s.undo.len());
                let items = json!([item(drawing, table), item(drawing, table)]);
                let dry = run(&mut s, "selection.delete", json!({"items": items, "dry_run": true}));
                assert!(Arc::ptr_eq(&doc, &s.doc));
                assert_eq!(s.undo.len(), steps);
                assert_eq!(s.selection, [Sel::Drawing { drawing, object: table }]);
                let deleted = run(&mut s, "selection.delete", json!({"items": items}));
                assert_eq!(deleted, dry);
                assert_eq!(deleted["tables"], json!([ids::encode(table)]));
                assert!(conforms(output, output, &deleted), "{level:?}: {deleted}");
                assert!(deleted.get("param_warnings").is_none(), "{level:?}: {deleted}");
                assert!(s.drawing("test").unwrap().tables.is_empty());
                assert!(s.selection.is_empty());
                assert_eq!(s.undo.len(), steps + 1);
                run(&mut s, "edit.undo", json!({}));
                assert_eq!(s.drawing("test").unwrap(), &before);
                run(&mut s, "edit.redo", json!({}));
                assert!(s.drawing("test").unwrap().tables.is_empty());
            }
        }
    }

    /// A bad table reference refuses the whole command, including a valid prefix. Drawing ownership,
    /// malformed ids and a closed drawing leave both drawings, selection and undo/redo unchanged.
    #[test]
    fn table_commands_refuse_hostile_and_foreign_ids_without_mutation() {
        use crate::schema::ParamCheck;

        let add_tables = |s: &mut Session| {
            ["parts_list", "revision"].map(|kind| {
                let made = run(s, "drawing.table.add", json!({"sheet": "Sheet 1", "kind": kind}));
                ids::decode(made["table"].as_str().unwrap()).unwrap()
            })
        };
        for level in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
            let mut s = Session { param_check: level, ..Session::default() };
            run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 4}));
            run(&mut s, "drawing.create", json!({"name": "Local"}));
            let drawing = s.open_drawing.unwrap();
            let tables = add_tables(&mut s);
            let sheet = s.drawing("test").unwrap().sheets[0].id;
            let unknown = (1..=100).find(|id| !s.drawing("test").unwrap().object_ids().any(|used| used == *id)).unwrap();
            run(&mut s, "drawing.create", json!({"name": "Foreign"}));
            let foreign_drawing = s.open_drawing.unwrap();
            let foreign_tables = add_tables(&mut s);
            assert!(tables.iter().all(|table| !foreign_tables.contains(table)));
            run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
            // A real redo entry detects a refused command that quietly discards future history.
            run(&mut s, "drawing.table.edit", json!({"table": ids::encode(tables[0]), "set": {"place": {"at": [70, 80]}}}));
            run(&mut s, "edit.undo", json!({}));
            assert!(!s.redo.is_empty());
            run(&mut s, "select.set", json!({"items": tables.map(|table| item(drawing, table))}));
            let refused = |s: &mut Session, cmd: &str, p: Value| {
                let (before, selection, open) = (s.doc.clone(), s.selection.clone(), s.open_drawing);
                let (undo, redo) = (s.undo.len(), s.redo.len());
                let error = s.execute(cmd, &p).unwrap_err();
                match &error {
                    crate::EngineError::BadParams { msg, .. } => assert!(!msg.trim().is_empty(), "{level:?}: {cmd} {p}"),
                    _ => panic!("{level:?}: {cmd} {p}: expected a parameter refusal, got {error}"),
                }
                assert_eq!(s.doc, before, "{level:?}: {cmd} {p}");
                assert_eq!(s.selection, selection, "{level:?}: {cmd} {p}");
                assert_eq!(s.open_drawing, open, "{level:?}: {cmd} {p}");
                assert_eq!((s.undo.len(), s.redo.len()), (undo, redo), "{level:?}: {cmd} {p}");
            };
            for (table, foreign_table) in tables.into_iter().zip(foreign_tables) {
                for bad in [
                    item(drawing, unknown),
                    item(drawing, sheet),
                    item(foreign_drawing, foreign_table),
                    item(drawing, foreign_table),
                    item(foreign_drawing, table),
                    json!({"type": "drawing", "drawing": ids::encode(drawing), "object": "not-an-id"}),
                    json!({"type": "drawing", "drawing": ids::encode(drawing), "object": table}),
                    json!({"type": "drawing", "drawing": ids::encode(drawing), "object": null}),
                    json!({"type": "drawing", "drawing": ids::encode(drawing)}),
                    json!({"type": "drawing", "object": ids::encode(table)}),
                ] {
                    let items = json!([item(drawing, table), bad]);
                    refused(&mut s, "select.set", json!({"items": items}));
                    refused(&mut s, "selection.delete", json!({"items": items, "dry_run": true}));
                    refused(&mut s, "selection.delete", json!({"items": items}));
                }
            }
            run(&mut s, "drawing.close", json!({}));
            for table in tables {
                let items = json!([item(drawing, table)]);
                refused(&mut s, "select.set", json!({"items": items}));
                refused(&mut s, "selection.delete", json!({"items": items, "dry_run": true}));
                refused(&mut s, "selection.delete", json!({"items": items}));
            }
        }
    }

    /// The app's Delete names a drawing's objects with empty component, canvas and joint lists:
    /// an empty list asks for nothing, so they go; a list that names a model object is refused.
    /// `select.all` takes what is on the sheet.
    #[test]
    fn empty_model_lists_beside_drawing_objects_ask_for_nothing() {
        let (mut s, [_, _, top], dimension, _, drawing) = sheet_objects();
        let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
        let all = run(&mut s, "select.all", json!({ "sheet": sheet }));
        assert!(all["selected"].as_u64().is_some_and(|n| n >= 5), "{all}");
        assert!(s.selection.iter().all(|x| matches!(x, Sel::Drawing { .. })));
        let refused = s.execute("selection.delete", &json!({"items": [item(drawing, dimension)], "occurrences": [1], "canvases": [], "joints": []}));
        assert!(refused.is_err());
        let gone = run(
            &mut s,
            "selection.delete",
            json!({"items": [item(drawing, top), item(drawing, dimension)], "occurrences": [], "canvases": [], "joints": []}),
        );
        assert_eq!(gone["views"], json!([ids::encode(top)]), "{gone}");
        assert!(s.drawing("test").unwrap().dimension(dimension).is_none());
    }

    #[test]
    fn a_drawing_delete_matches_its_schemas_at_every_check_level() {
        use crate::schema::delete::{SelectionDeleteParams, SelectionDeleteResult};
        use crate::schema::tests::conforms;
        use crate::schema::{ParamCheck, input_schema_for, output_schema_for};
        let (input, output) = (input_schema_for::<SelectionDeleteParams>(), output_schema_for::<SelectionDeleteResult>());
        let (input, output) = (input.as_value(), output.as_value());
        for level in [ParamCheck::Warn, ParamCheck::Strict] {
            let (mut s, [_, right, top], dimension, balloon, drawing) = sheet_objects();
            s.param_check = level;
            let p = json!({"items": [item(drawing, right), item(drawing, dimension), item(drawing, balloon)], "contents": "delete"});
            assert!(conforms(input, input, &p), "{level:?}: {p} doesn't match {input}");
            let gone = s.execute("selection.delete", &p).unwrap_or_else(|e| panic!("{level:?}: {e}"));
            assert!(gone.get("param_warnings").is_none(), "{level:?}: {gone}");
            assert!(conforms(output, output, &gone), "{level:?}: {gone} doesn't match {output}");
            let mut views = vec![ids::encode(right), ids::encode(top)];
            views.sort();
            assert_eq!(gone["views"], json!(views), "{gone}");
            assert_eq!((&gone["dimensions"], &gone["balloons"]), (&json!([ids::encode(dimension)]), &json!([ids::encode(balloon)])), "{gone}");
            assert_eq!((&gone["sketches"], &gone["fills"]), (&json!([]), &json!([])), "{gone}");
        }
    }

    /// A view, a dimension and a balloon are selected by their ids, as a view's own id reads in every
    /// reply, with no undo step and no change to the design or its export. Adding one keeps the rest.
    #[test]
    fn a_drawings_objects_are_selected_without_changing_anything() {
        let (mut s, [front, right, top], dimension, balloon, drawing) = sheet_objects();
        for view in [front, right, top] {
            run(&mut s, "drawing.view.edit", json!({"view": ids::encode(view), "set": {"visual_style": "visible"}}));
        }
        let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
        let svg = run(&mut s, "drawing.export", json!({"sheet": sheet}))["svg"].clone();
        assert!(svg.is_string(), "{svg}");
        let (doc, steps) = (s.doc.clone(), s.undo.len());
        let reply = run(&mut s, "select.set", json!({"items": [item(drawing, front), item(drawing, dimension), item(drawing, balloon)]}));
        assert_eq!(reply["selected"], json!(3));
        assert_eq!(s.selection[0], Sel::Drawing { drawing, object: front });
        run(&mut s, "select.set", json!({"items": [item(drawing, right)], "add": true}));
        assert_eq!(s.selection.len(), 4);
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == steps);
        assert_eq!(run(&mut s, "drawing.export", json!({"sheet": sheet}))["svg"], svg);
        run(&mut s, "select.clear", json!({}));
        assert!(s.selection.is_empty());
    }

    /// What isn't a view, dimension or balloon of the drawing open is refused, and the selection stays
    /// as it was: an unknown id, a sheet's, another drawing's, a malformed id, too many items, and
    /// any of them with no drawing open.
    #[test]
    fn what_isnt_on_the_drawing_open_is_not_selected() {
        let (mut s, [front, ..], _, _, drawing) = sheet_objects();
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        run(&mut s, "select.set", json!({"items": [item(drawing, front)]}));
        let other = ids::decode(run(&mut s, "drawing.create", json!({}))["id"].as_str().unwrap()).unwrap();
        let others = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2"}));
        let others = ids::decode(others["view"].as_str().unwrap()).unwrap();
        run(&mut s, "drawing.open", json!({"drawing": ids::encode(drawing)}));
        run(&mut s, "select.set", json!({"items": [item(drawing, front)]}));
        let refused = |s: &mut Session, items: Value| {
            let before = s.selection.clone();
            assert!(s.execute("select.set", &json!({"items": items})).is_err(), "{items}");
            assert_eq!(s.selection, before, "{items}");
        };
        refused(&mut s, json!([item(drawing, 99)]));
        refused(&mut s, json!([item(drawing, 0)]));
        refused(&mut s, json!([item(drawing, sheet)]));
        refused(&mut s, json!([item(99, front)]));
        refused(&mut s, json!([item(other, front)]));
        refused(&mut s, json!([item(other, others)]));
        refused(&mut s, json!([{"type": "drawing", "drawing": ids::encode(drawing), "object": front}]));
        refused(&mut s, json!([{"type": "drawing", "drawing": ids::encode(drawing), "object": "x"}]));
        refused(&mut s, json!([{"type": "drawing", "drawing": ids::encode(drawing)}]));
        refused(&mut s, json!(vec![item(drawing, front); 10_001]));
        run(&mut s, "drawing.close", json!({}));
        refused(&mut s, json!([item(drawing, front)]));
    }

    /// A selected object that goes leaves the selection, and the rest stay: a view going with its
    /// sheet, then closing the drawing takes the others. (An undo or a selection's delete clears the
    /// whole selection, as they always have.)
    #[test]
    fn a_selected_object_that_goes_leaves_the_selection() {
        let (mut s, [front, ..], dimension, _, drawing) = sheet_objects();
        run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
        let mut d = (**s.drawing("test").unwrap()).clone();
        let id = d.allocate_id(&mut ids::IdSource::seeded(4894)).unwrap();
        let kind = ViewKind::Base { source: d.sources[0].id, view: ViewDirection::Named(NamedView::Front) };
        let on_other = View {
            id,
            sheet: d.sheets[1].id,
            kind,
            place: ViewPlace::At([100.0, 100.0]),
            settings: ViewOverrides::default(),
            reference_shown_percent: 0.0,
            centre_marks: None,
            breaks: None,
            label: None,
            rotation: 0.0,
            name: String::new(),
        };
        d.add_views([Arc::new(on_other)]);
        s.doc_mut().put_drawing(Arc::new(d));
        run(&mut s, "select.set", json!({"items": [item(drawing, front), item(drawing, dimension), item(drawing, id)]}));
        run(&mut s, "drawing.sheet.delete", json!({"sheet": "Other", "contents": "delete"}));
        assert_eq!(s.selection, [Sel::Drawing { drawing, object: front }, Sel::Drawing { drawing, object: dimension }]);
        run(&mut s, "drawing.close", json!({}));
        assert!(s.selection.is_empty());
    }

    fn listed(ids_of: &[u64]) -> Value {
        json!(ids_of.iter().map(|id| ids::encode(*id)).collect::<Vec<_>>())
    }

    /// A revision tag is selected and deleted like a note: Select All on its sheet takes it, and it
    /// goes by its id, in one undo step that brings it back; a dry run lists it and changes nothing.
    /// Its revision row stays.
    #[test]
    fn a_selected_revision_tag_is_deleted_in_one_undo_step() {
        let (mut s, [front, ..], _, _, drawing) = sheet_objects();
        let row = run(&mut s, "drawing.revision.add", json!({}))["row"].clone();
        let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
        let tag = run(&mut s, "drawing.revision.tag.add", json!({"row": row, "sheet": sheet, "at": [200.0, 40.0]}))["tag"].clone();
        let tag = ids::decode(tag.as_str().unwrap()).unwrap();
        run(&mut s, "select.all", json!({"sheet": sheet}));
        assert!(s.selection.contains(&Sel::Drawing { drawing, object: tag }), "Select All takes the sheet's tags: {:?}", s.selection);
        run(&mut s, "select.set", json!({"items": [item(drawing, tag)]}));
        assert_eq!(s.selection, [Sel::Drawing { drawing, object: tag }]);
        let record = s.drawing("test").unwrap().clone();
        let (doc, steps) = (s.doc.clone(), s.undo.len());
        let said = run(&mut s, "selection.delete", json!({"items": [item(drawing, tag)], "dry_run": true}));
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == steps, "a dry run changes nothing");
        let reply = run(&mut s, "selection.delete", json!({"items": [item(drawing, tag)]}));
        assert_eq!(said, reply);
        assert_eq!((&reply["tags"], &reply["views"]), (&listed(&[tag]), &json!([])), "{reply}");
        assert_eq!(s.undo.len(), steps + 1);
        let d = s.drawing("test").unwrap();
        assert!(d.revisions.tags().is_empty() && d.revisions.rows().len() == 1 && d.view(front).is_some());
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.drawing("test").unwrap(), &record);
    }

    /// A view goes with its dimensions and balloons and the views made from it, its pictorial view
    /// too, as one undo step that brings all back. A dry run says the same and changes nothing, and
    /// the selection is cleared only by the real delete.
    #[test]
    fn a_view_goes_with_what_is_in_it_after_a_dry_run() {
        let (mut s, [front, right, top], dimension, balloon, drawing) = sheet_objects();
        let iso = run(&mut s, "drawing.view.projected", json!({"parent": ids::encode(front), "side": "above_right", "place": {"at": [60.0, 250.0]}}));
        let iso = ids::decode(iso["view"].as_str().unwrap()).unwrap();
        let record = s.drawing("test").unwrap().clone();
        let (doc, steps) = (s.doc.clone(), s.undo.len());
        run(&mut s, "select.set", json!({"items": [item(drawing, top)]}));
        let p = json!({"items": [item(drawing, front)], "contents": "delete"});
        let mut dry = p.clone();
        dry["dry_run"] = json!(true);
        let said = run(&mut s, "selection.delete", dry);
        assert!(std::sync::Arc::ptr_eq(&doc, &s.doc) && s.undo.len() == steps, "a dry run changes nothing");
        assert_eq!(s.selection.len(), 1);
        let reply = run(&mut s, "selection.delete", p);
        assert_eq!(said, reply);
        let mut views = vec![front, right, top, iso];
        views.sort_unstable();
        assert_eq!(
            (&reply["views"], &reply["dimensions"], &reply["balloons"]),
            (&listed(&views), &listed(&[dimension]), &listed(&[balloon])),
            "{reply}"
        );
        assert_eq!(s.undo.len(), steps + 1, "one undo step");
        assert!(s.selection.is_empty());
        let d = s.drawing("test").unwrap();
        assert!(d.views.is_empty() && d.dimensions.is_empty() && d.balloons.is_empty());
        assert_eq!(d.sheets.len(), 1, "the sheet stays");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.drawing("test").unwrap(), &record);
    }

    /// A view with views projected from it is refused with their names, on any sheet, unless they
    /// are selected too or `contents` takes them; a view from the end of a chain goes alone, and its
    /// parents stay.
    #[test]
    fn a_views_projected_views_go_only_when_asked() {
        let (mut s, [front, right, top], dimension, _, drawing) = sheet_objects();
        run(&mut s, "drawing.sheet.add", json!({"name": "Other"}));
        run(&mut s, "drawing.view.move_to_sheet", json!({"view": ids::encode(top), "sheet": "Other"}));
        let before = s.drawing("test").unwrap().clone();
        let e = s.execute("selection.delete", &json!({"items": [item(drawing, right)]})).unwrap_err().to_string();
        assert!(e.contains(&ids::encode(top)) && e.contains("\"contents\": \"delete\"") && !e.contains(&ids::encode(front)), "{e}");
        assert_eq!(s.drawing("test").unwrap(), &before);
        for contents in [json!("all"), json!(true), json!(null)] {
            assert!(s.execute("selection.delete", &json!({"items": [item(drawing, top)], "contents": contents})).is_err(), "{contents}");
        }
        assert_eq!(s.drawing("test").unwrap(), &before);
        // Selected with its child: nothing else is in the way.
        let reply = run(&mut s, "selection.delete", json!({"items": [item(drawing, top), item(drawing, right)]}));
        let mut views = vec![right, top];
        views.sort_unstable();
        assert_eq!(reply["views"], listed(&views));
        let d = s.drawing("test").unwrap();
        assert_eq!(d.views.iter().map(|v| v.id).collect::<Vec<_>>(), [front]);
        assert_eq!(d.dimensions.iter().map(|x| x.id).collect::<Vec<_>>(), [dimension], "the front view keeps its dimension");
    }

    /// A section view goes with its parent as a projected view does: deleting the parent alone is
    /// refused naming it, and with `contents` both go.
    #[test]
    fn a_section_view_goes_with_its_parent_only_when_asked() {
        let (mut s, [front, ..], _, _, drawing) = sheet_objects();
        let mut d = (**s.drawing("test").unwrap()).clone();
        let id = d.allocate_id(&mut ids::IdSource::seeded(13046)).unwrap();
        let line = CuttingLine::new(SectionKind::Full, vec![Vec2::new(-30.0, 0.0), Vec2::new(30.0, 0.0)], ArrowSide::Right).unwrap();
        let kind = ViewKind::Section { parent: front, line };
        let place = ViewPlace::At([300.0, 60.0]);
        let cut = View {
            id,
            sheet: d.sheets[0].id,
            kind,
            place,
            settings: ViewOverrides::default(),
            reference_shown_percent: 0.0,
            centre_marks: None,
            breaks: None,
            label: None,
            rotation: 0.0,
            name: String::new(),
        };
        d.add_views([Arc::new(cut)]);
        s.doc_mut().put_drawing(Arc::new(d));
        let e = s.execute("selection.delete", &json!({"items": [item(drawing, front)]})).unwrap_err().to_string();
        assert!(e.contains(&ids::encode(id)) && e.contains("projected or cut from what is selected"), "{e}");
        let reply = run(&mut s, "selection.delete", json!({"items": [item(drawing, front)], "contents": "delete"}));
        assert!(reply["views"].as_array().unwrap().contains(&json!(ids::encode(id))), "{reply}");
        assert!(s.drawing("test").unwrap().view(id).is_none());
    }

    /// A dimension or a balloon goes alone, or with its view selected too (once in the reply), and a
    /// mixed selection is one undo step. A dimension that lost its edge can be deleted like any other.
    #[test]
    fn a_dimension_and_a_balloon_go_alone_or_with_their_view() {
        let (mut s, [front, ..], dimension, balloon, drawing) = sheet_objects();
        let steps = s.undo.len();
        let reply = run(&mut s, "selection.delete", json!({"items": [item(drawing, dimension)]}));
        assert_eq!((&reply["views"], &reply["dimensions"]), (&json!([]), &listed(&[dimension])), "{reply}");
        assert!(s.drawing("test").unwrap().dimension(dimension).is_none() && s.drawing("test").unwrap().view(front).is_some());
        run(&mut s, "edit.undo", json!({}));
        let all = json!({"items": [item(drawing, balloon), item(drawing, dimension), item(drawing, dimension), item(drawing, front)], "contents": "delete"});
        let reply = run(&mut s, "selection.delete", all);
        assert_eq!((&reply["dimensions"], &reply["balloons"]), (&listed(&[dimension]), &listed(&[balloon])), "{reply}");
        assert_eq!(s.undo.len(), steps + 1);
        run(&mut s, "edit.undo", json!({}));

        let name = ids::encode(drawing);
        run(&mut s, "drawing.close", json!({}));
        let block = s.doc.features[0].id;
        run(&mut s, "timeline.delete", json!({"features": [block.to_string()]}));
        run(&mut s, "drawing.open", json!({"drawing": name}));
        let read = run(&mut s, "drawing.dimension.inspect", json!({"dimension": ids::encode(dimension)}));
        assert_ne!(read["status"], json!("ok"), "{read}");
        run(&mut s, "selection.delete", json!({"items": [item(drawing, dimension)]}));
        assert!(s.drawing("test").unwrap().dimension(dimension).is_none());
    }

    /// Chosen in any order, dimensions and balloons all go and are listed by id.
    #[test]
    fn what_is_chosen_goes_in_any_order() {
        let (mut s, [front, ..], dimension, balloon, drawing) = sheet_objects();
        let front = ids::encode(front);
        let id = |reply: Value| ids::decode(reply["record"]["id"].as_str().unwrap()).unwrap();
        let occurrence = s.doc.occurrences[0].id;
        let next_dimension = id(run(&mut s, "drawing.dimension.add", json!({"view": front, "kind": {"length": {"edge": [50, 0, 0]}}})));
        let next_balloon =
            id(run(&mut s, "drawing.balloon.add", json!({"view": front, "edge": {"point": [205, 0, 10], "path": [occurrence]}, "at": [80, 40]})));
        let mut dimensions = [dimension, next_dimension];
        let mut balloons = [balloon, next_balloon];
        dimensions.sort_unstable();
        balloons.sort_unstable();
        let items: Vec<Value> = dimensions.iter().chain(&balloons).rev().map(|object| item(drawing, *object)).collect();
        let reply = run(&mut s, "selection.delete", json!({"items": items}));
        assert_eq!((&reply["dimensions"], &reply["balloons"]), (&listed(&dimensions), &listed(&balloons)), "{reply}");
        let d = s.drawing("test").unwrap();
        assert!(d.dimensions.is_empty() && d.balloons.is_empty());
    }

    /// What isn't there, or isn't the drawing's, is refused whole with the drawing as it was: unknown
    /// ids beside good ones, another drawing, the model's items and lists beside the drawing's,
    /// nothing at all, and a drawing's objects with none open.
    #[test]
    fn hostile_deletes_in_a_drawing_are_refused_whole() {
        let (mut s, [front, ..], _, _, drawing) = sheet_objects();
        let sheet = s.drawing("test").unwrap().sheets[0].id;
        let before = s.drawing("test").unwrap().clone();
        let good = item(drawing, front);
        for (p, says) in [
            (json!({"items": [good, item(drawing, 99)]}), "no selectable object"),
            (json!({"items": [good, item(drawing, sheet)]}), "no selectable object"),
            (json!({"items": [good, item(99, front)]}), "isn't the drawing open"),
            (json!({"items": [good, {"type": "body", "name": "Block"}]}), "deleted apart from the model's"),
            (json!({"items": [good, {"type": "feature", "id": 1}]}), "deleted apart from the model's"),
            (json!({"items": [good], "components": ["Part"]}), "deleted apart from the model's"),
            (json!({"items": [good], "occurrences": ["Part:1"]}), "deleted apart from the model's"),
            // A list that names a joint mixes the model's into the drawing's; an empty one names
            // nothing (the app's Delete sends one) and is tested apart.
            (json!({"items": [good], "joints": ["Joint1"]}), "deleted apart from the model's"),
            (json!({}), "nothing to delete"),
            (json!({"items": []}), "nothing to delete"),
            (json!({"items": [{"type": "drawing", "drawing": ids::encode(drawing), "object": front}]}), "bad item"),
        ] {
            let e = s.execute("selection.delete", &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"));
            assert!(e.contains(says), "{p}: {e}");
            assert_eq!(s.drawing("test").unwrap(), &before, "{p}");
        }
        run(&mut s, "drawing.close", json!({}));
        let e = s.execute("selection.delete", &json!({"items": [item(drawing, front)]})).unwrap_err().to_string();
        assert!(e.contains("open a drawing first"), "{e}");
    }

    /// With a drawing open, the model's items are deleted as ever: the model's step, with the
    /// drawing still open and as it was, so undo in the drawing leaves the delete alone.
    #[test]
    fn the_models_items_are_deleted_with_a_drawing_open() {
        let (mut s, ..) = sheet_objects();
        let (open, drawing) = (s.open_drawing, s.drawing("test").unwrap().clone());
        let doc = s.doc.clone();
        run(&mut s, "selection.delete", json!({"items": [{"type": "body", "name": "Block"}]}));
        assert!(!Arc::ptr_eq(&s.doc, &doc), "the model changed");
        assert_eq!(s.open_drawing, open);
        assert_eq!(s.undo.last().unwrap().part, None, "the model's step");
        assert_eq!(s.drawing("test").unwrap(), &drawing);
    }

    #[test]
    fn selected_drawing_items_keep_their_drawing_history_owner() {
        let (mut s, _, dimension, _, drawing) = sheet_objects();
        s.selection = vec![Sel::Drawing { drawing, object: dimension }];
        let params = json!({"items":s.selection});
        run(&mut s, "selection.delete", params);
        assert_eq!(s.undo.last().unwrap().part, Some(drawing));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.drawing("test").unwrap().has_object(dimension));
    }

    /// Seeded selections of the drawing's objects, deleted or dry-run in turn with undos between:
    /// each is refused or leaves a drawing that keeps its rules, saves and reads back as itself, and
    /// holds nothing that hangs off what went.
    #[test]
    fn seeded_deletes_in_a_drawing_keep_its_rules() {
        let pick = |seed: u64, salt: u64, n: u64| ((seed ^ salt).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33) % n;
        let (mut s, [front, right, top], dimension, balloon, drawing) = sheet_objects();
        let objects = [front, right, top, dimension, balloon, 99];
        for seed in 1..=300u64 {
            let items: Vec<Value> = (0..pick(seed, 1, 5)).map(|i| item(drawing, objects[pick(seed, 10 + i, 6) as usize])).collect();
            let mut p = json!({"items": items});
            if pick(seed, 2, 2) == 0 {
                p["contents"] = json!("delete");
            }
            if pick(seed, 3, 4) == 0 {
                p["dry_run"] = json!(true);
            }
            let _ = s.execute("selection.delete", &p);
            let d = s.drawing("test").unwrap();
            d.validate().unwrap();
            assert_eq!(solidcraft_doc::drawing::Drawing::from_json(&d.to_json().unwrap()).unwrap(), **d, "seed {seed}");
            assert!(d.dimensions.iter().all(|x| d.view(x.view).is_some()) && d.balloons.iter().all(|x| d.view(x.view).is_some()), "seed {seed}");
            if pick(seed, 4, 3) == 0 {
                let _ = s.execute("edit.undo", &json!({}));
            }
        }
    }

    fn joint_assembly() -> Session {
        let mut s = Session::default();
        for (name, x) in [("A", 0), ("B", 30), ("C", 60)] {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]}));
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.ground", json!({"occurrence": "A:1", "grounded": true}));
        for (name, other, face) in [("Hinge", "B:1", [40, 10, 0]), ("Glue", "C:1", [70, 10, 0])] {
            run(
                &mut s,
                "joint.create",
                json!({"type": "revolute", "name": name,
                "a": {"occurrence": "A:1", "face": [10, 10, 10]}, "b": {"occurrence": other, "face": face}}),
            );
        }
        run(&mut s, "joint.motion_link", json!({"a": "Hinge", "b": "Glue", "ratio": 1}));
        s
    }

    #[test]
    fn joint_origin_delete_previews_once_and_leaves_the_same_named_joint_and_its_link() {
        let mut s = joint_assembly();
        run(&mut s, "joint.origin", json!({"name":"Hinge","occurrence":0,"point":[0,0,0]}));
        run(&mut s, "browser.visibility", json!({"joints":[{"origin":"Hinge"}],"visible":false}));
        let item = json!({"type":"joint_origin","name":"Hinge"});
        run(&mut s, "select.set", json!({"items":[item]}));
        let steps = s.undo.len();
        let dry = run(&mut s, "selection.delete", json!({"items":[item,item],"dry_run":true}));
        let schema = crate::schema::output_schema_for::<crate::schema::delete::SelectionDeleteResult>();
        assert!(crate::schema::tests::conforms(schema.as_value(), schema.as_value(), &dry), "{dry}");
        assert_eq!(dry["deleted_joint_origins"], json!(["Hinge"]));
        assert_eq!(dry["deleted_joints"], json!([]));
        assert_eq!(dry["deleted"], json!([]));
        assert_eq!(s.doc.assembly.origins.len(), 1);
        assert!(!s.joint_origin_visible("Hinge"));
        assert_eq!(s.selection, [Sel::JointOrigin { name: "Hinge".into() }]);
        assert_eq!(s.undo.len(), steps);
        assert_eq!(run(&mut s, "selection.delete", json!({"items":[item]})), dry);
        assert!(s.doc.assembly.origins.is_empty() && s.selection.is_empty() && s.visibility.hidden_joint_origins.is_empty());
        assert_eq!(s.doc.assembly.joints.len(), 2);
        assert_eq!(s.doc.assembly.links.len(), 1);
        assert_eq!(s.undo.len(), steps + 1);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.assembly.origins[0].name, "Hinge");
        assert!(!s.joint_origin_visible("Hinge"));
        run(&mut s, "edit.redo", json!({}));
        assert!(s.doc.assembly.origins.is_empty() && s.visibility.hidden_joint_origins.is_empty());
    }

    #[test]
    fn joint_origin_delete_rejects_unknown_or_protected_names_before_removing_anything() {
        let mut s = Session::default();
        for name in ["A", "B"] {
            run(&mut s, "joint.origin", json!({"name":name,"occurrence":0,"point":[1,2,3]}));
        }
        let steps = s.undo.len();
        s.set_command_check(Some(Arc::new(|id, p, _| if id == "joint.delete" && p["origin"] == "B" { Err("protected".into()) } else { Ok(()) })));
        for name in ["B", "missing"] {
            for dry_run in [true, false] {
                let items = ["A", name].map(|name| json!({"type":"joint_origin","name":name}));
                assert!(s.execute("selection.delete", &json!({"items":items,"dry_run":dry_run})).is_err());
                assert_eq!(s.doc.assembly.origins.len(), 2);
                assert_eq!(s.undo.len(), steps);
            }
        }
    }

    #[test]
    fn joint_origin_deleted_on_a_worker_drops_only_its_own_late_hide() {
        let mut s = Session::default();
        for name in ["Seat", "Pin"] {
            run(&mut s, "joint.origin", json!({"name":name,"occurrence":0,"point":[1,2,3]}));
        }
        let mut worker = s.scratch();
        run(&mut worker, "selection.delete", json!({"items":[{"type":"joint_origin","name":"Seat"}]}));
        run(&mut s, "browser.visibility", json!({"joints":[{"origin":"Seat"},{"origin":"Pin"}],"visible":false}));
        s.accept_computed(worker).unwrap();
        assert_eq!(s.visibility.hidden_joint_origins, ["Pin"]);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.assembly.origins.len(), 2);
        assert!(!s.joint_origin_visible("Seat") && !s.joint_origin_visible("Pin"));
    }

    /// #32824: an origin that goes with its occurrence, alone or with its component, is listed
    /// with the one asked for, as `deleted_joints` lists the joints on it; in a dry run too.
    #[test]
    fn joint_origins_that_go_with_their_occurrence_are_listed_with_the_ones_asked_for() {
        let mut s = joint_assembly();
        let copy = run(&mut s, "occurrence.copy", json!({"component": "B", "translate": [0, 40, 0]}))["occurrence"].as_u64().unwrap();
        for (name, occurrence) in [("On the copy", json!(copy)), ("Asked", json!("A:1")), ("On C", json!("C:1")), ("Kept", json!("B:1"))] {
            run(&mut s, "joint.origin", json!({"name": name, "occurrence": occurrence, "point": [0, 0, 0]}));
        }
        // The copy goes alone, C's only occurrence takes its component with it.
        let p = json!({"items": [{"type": "joint_origin", "name": "Asked"}], "occurrences": [copy, "C:1"]});
        let mut dry = p.clone();
        dry["dry_run"] = json!(true);
        let dry = run(&mut s, "selection.delete", dry);
        assert_eq!(dry["deleted_joint_origins"], json!(["On the copy", "Asked", "On C"]));
        assert_eq!(s.doc.assembly.origins.len(), 4);
        assert_eq!(run(&mut s, "selection.delete", p), dry);
        assert_eq!(s.doc.assembly.origins.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["Kept"]);
    }

    /// #32824: a delete refused after the origin went puts the origin back still selected, with
    /// whatever else was selected.
    #[test]
    fn a_refused_delete_leaves_its_joint_origin_and_occurrence_selected() {
        let mut s = joint_assembly();
        run(&mut s, "joint.origin", json!({"name": "Seat", "occurrence": "A:1", "point": [0, 0, 0]}));
        let c = s.doc.occurrences.iter().find(|o| o.name == "C:1").unwrap().id;
        let items = json!([{"type": "joint_origin", "name": "Seat"}, {"type": "occurrence", "path": [c]}]);
        run(&mut s, "select.set", json!({"items": items}));
        let (selection, steps) = (s.selection.clone(), s.undo.len());
        assert_eq!(selection.len(), 2);
        assert!(s.execute("selection.delete", &json!({"items": items, "point_clouds": ["nope"]})).is_err());
        assert_eq!((s.doc.assembly.origins.len(), s.doc.occurrences.len(), s.undo.len()), (1, 3, steps));
        assert_eq!(s.selection, selection);
    }

    #[test]
    fn selected_joints_and_their_link_are_deleted_in_one_undo_step_with_a_read_only_dry_run() {
        let mut s = joint_assembly();
        let features = serde_json::to_value(&s.doc.features).unwrap();
        let hinge = s.doc.assembly.joints[0].id;
        let dry = run(&mut s, "selection.delete", json!({"joints": [hinge, "Hinge", "Glue"], "dry_run": true}));
        assert_eq!(dry["deleted_joints"].as_array().unwrap().len(), 2);
        assert_eq!(s.doc.assembly.joints.len(), 2);
        assert_eq!(s.doc.assembly.links.len(), 1);
        assert_eq!(serde_json::to_value(&s.doc.features).unwrap(), features);
        run(&mut s, "selection.delete", json!({"joints": [hinge, "Hinge", "Glue"]}));
        assert!(s.doc.assembly.joints.is_empty() && s.doc.assembly.links.is_empty());
        assert_eq!(serde_json::to_value(&s.doc.features).unwrap(), features);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.assembly.joints.len(), 2);
        assert_eq!(s.doc.assembly.links.len(), 1);
        assert_eq!(serde_json::to_value(&s.doc.features).unwrap(), features);
        run(&mut s, "edit.redo", json!({}));
        assert!(s.doc.assembly.joints.is_empty() && s.doc.assembly.links.is_empty());
    }

    /// The last instance of a component takes the component, and the joints on it, with it: the
    /// reply names them, as it does for an instance deleted alone, and a dry run says the same.
    #[test]
    fn deleting_a_components_last_instance_names_the_joints_that_went_with_it() {
        for by_component in [false, true] {
            let mut s = joint_assembly();
            let ids: Vec<u64> = s.doc.assembly.joints.iter().map(|j| j.id).collect();
            let params = if by_component { json!({"components": ["B"]}) } else { json!({"occurrences": ["B:1"]}) };
            let mut dry_params = params.clone();
            dry_params["dry_run"] = json!(true);
            let dry = run(&mut s, "selection.delete", dry_params);
            assert_eq!(s.doc.assembly.joints.len(), 2, "a dry run changes nothing");
            let deleted = run(&mut s, "selection.delete", params);
            assert_eq!(deleted, dry);
            let left: Vec<&str> = s.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
            assert_eq!(left, ["Glue"], "the joint on the deleted component goes with it");
            assert_eq!(deleted["deleted_joints"], json!([ids[0]]), "the reply names it: {deleted}");
        }
    }

    #[test]
    fn an_unknown_joint_refuses_the_whole_delete_without_losing_features_or_other_joints() {
        let mut s = joint_assembly();
        let before = serde_json::to_value(&s.doc.features).unwrap();
        let feature = s.doc.features[0].id;
        assert!(s.execute("selection.delete", &json!({"items": [{"type": "feature", "id": feature}], "joints": ["Hinge", "missing"]})).is_err());
        for joints in [json!("Hinge"), json!([null]), json!([-1]), json!([1.5]), json!(vec!["Hinge"; 10_001])] {
            assert!(s.execute("selection.delete", &json!({"joints": joints})).is_err());
        }
        assert_eq!(serde_json::to_value(&s.doc.features).unwrap(), before);
        assert_eq!(s.doc.assembly.joints.len(), 2);
        assert_eq!(s.doc.assembly.links.len(), 1);
    }

    #[test]
    fn numeric_joint_ids_do_not_delete_a_different_joint_with_that_numeric_name() {
        for batch in [false, true] {
            let mut s = joint_assembly();
            let hinge = s.doc.assembly.joints[0].id;
            let glue = s.doc.assembly.joints[1].id;
            run(&mut s, "joint.edit", json!({"joint": hinge, "name": glue.to_string()}));
            let features = serde_json::to_value(&s.doc.features).unwrap();
            let (command, params) = if batch { ("selection.delete", json!({"joints": [glue]})) } else { ("joint.delete", json!({"joint": glue})) };
            run(&mut s, command, params);
            assert_eq!(s.doc.assembly.joints.len(), 1);
            assert_eq!(s.doc.assembly.joints[0].id, hinge, "a numeric id must not match another joint's name");
            assert_eq!(serde_json::to_value(&s.doc.features).unwrap(), features);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.assembly.joints.len(), 2);
        }
    }

    /// An instance deleted while its component has others goes alone, and the joints on it go
    /// with it, with their motion links (#7749): left behind, a joint names an occurrence that is
    /// gone, and every solve reports it.
    #[test]
    fn an_instance_deleted_alone_takes_its_joints_with_it() {
        let mut s = joint_assembly();
        let b1 = s.doc.occurrences.iter().find(|o| o.name == "B:1").unwrap().id;
        let b2 = run(&mut s, "occurrence.copy", json!({"occurrence": "B:1", "translate": [0, 40, 0]}))["occurrence"].as_u64().unwrap();
        let dry = run(&mut s, "selection.delete", json!({"occurrences": [b1], "dry_run": true}));
        assert_eq!(s.doc.assembly.joints.len(), 2, "a dry run changes nothing");
        let deleted = run(&mut s, "selection.delete", json!({"occurrences": [b1]}));
        assert_eq!(deleted, dry);
        let left: Vec<&str> = s.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
        assert_eq!(left, ["Glue"], "the joint on the deleted instance goes with it");
        assert!(s.doc.assembly.links.is_empty(), "and so does its motion link");
        assert_eq!(deleted["deleted_joints"].as_array().map(Vec::len), Some(1), "the reply names it: {deleted}");
        assert!(s.doc.occurrences.iter().any(|o| o.id == b2), "the other instance stays");
        let solved = run(&mut s, "joint.solve", json!({}));
        assert_eq!(solved["errors"], json!([]), "no joint is left pointing at the deleted instance");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.assembly.joints.len(), 2);
        assert_eq!(s.doc.assembly.links.len(), 1);
    }

    #[test]
    fn occurrences_components_and_sketch_entities() {
        let (mut s, _) = part();
        let b = s.model.state().bodies[1].name.clone();
        run(&mut s, "component.from_bodies", json!({"bodies": [b]}));
        let c = s.doc.components[0].id;
        let o1 = s.doc.occurrence_of(c).unwrap().id;
        run(&mut s, "occurrence.copy", json!({"component": c, "translate": [0, 30, 0]}));
        assert_eq!(s.doc.occurrences.len(), 2);
        // One instance goes alone; the last one takes its component.
        run(&mut s, "selection.delete", json!({"occurrences": [o1]}));
        assert_eq!((s.doc.occurrences.len(), s.doc.components.len()), (1, 1));
        let o2 = s.doc.occurrences[0].id;
        run(&mut s, "selection.delete", json!({"occurrences": [o2]}));
        assert!(s.doc.components.is_empty());
        // Sketch entities while sketching.
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
        let sk = s.active_sketch.unwrap();
        let id = s.model.state().sketch(sk).unwrap().sketch.curves[0].id.clone();
        run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_curve", "id": id}]}));
        assert!(s.model.state().sketch(sk).unwrap().sketch.curves.is_empty());
    }

    /// Components deleted together go with one evaluation of the model, as one does, not one each
    /// (on a large design each evaluation can rebuild most of it), and leave the design as
    /// deleting them one at a time does: a subcomponent picked with its parent goes with it, a
    /// deleted body's material goes, and one undo brings them all back.
    #[test]
    fn components_deleted_together_evaluate_the_model_once() {
        // Four parts with a box each, the last one inside the third, and the first box steel.
        let design = || {
            let mut s = Session::default();
            let mut parts = Vec::new();
            for i in 0..4 {
                if i < 3 {
                    run(&mut s, "component.activate", json!({"component": 0}));
                }
                parts.push(run(&mut s, "component.create", json!({"name": format!("Part {i}")}))["component"].as_u64().unwrap());
                run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [i * 10, 0, 0]}));
            }
            run(&mut s, "component.activate", json!({"component": 0}));
            let steel = s.model.state().bodies[0].name.clone();
            run(&mut s, "material.assign", json!({"bodies": [steel], "material": "Steel"}));
            (s, parts)
        };
        let evaluations = |s: &mut Session, components: &[u64]| {
            let before = s.evaluation_count();
            run(s, "selection.delete", json!({"components": components}));
            s.evaluation_count() - before
        };
        let (mut one, parts) = design();
        let for_one = evaluations(&mut one, &parts[..1]);
        let (mut together, parts) = design();
        assert_eq!(evaluations(&mut together, &[parts[0], parts[2], parts[3]]), for_one, "three components, one evaluation");
        assert_eq!(together.doc.components.len(), 1);
        assert_eq!(bodies(&together), 1);
        assert!(together.doc.materials.is_empty(), "the steel box went: {:?}", together.doc.materials);

        let (mut apart, parts) = design();
        for c in [parts[0], parts[2]] {
            run(&mut apart, "component.delete", json!({"component": c}));
        }
        assert!(*together.doc == *apart.doc, "the same design as deleting them one at a time");
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&together), names(&apart));

        run(&mut together, "edit.undo", json!({}));
        assert_eq!((together.doc.components.len(), bodies(&together)), (4, 4));
    }

    /// #31717: a box round the first two of three joined lines takes them and their ends, the
    /// end the second shares with the third included. Delete takes the two lines and their own
    /// ends; the third line and the end it shares stay. A point picked alone still takes the
    /// lines it ends.
    #[test]
    fn a_box_round_two_of_three_joined_lines_deletes_only_those_two() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [20, 0], [30, 10]]}));
        let sketch = |s: &Session| s.model.state().sketch(sk).unwrap().sketch.clone();
        let (lines, ends): (Vec<String>, Vec<Vec<String>>) = {
            let k = sketch(&s);
            assert_eq!(k.curves.len(), 3, "three joined lines");
            let ends = k.curves.iter().map(|c| c.kind.point_ids().iter().map(|&q| k.points[q].id.clone()).collect()).collect();
            (k.curves.iter().map(|c| c.id.clone()).collect(), ends)
        };
        let shared = ends[1].iter().find(|q| ends[2].contains(q)).cloned().expect("the second and third lines share an end");
        let mut items: Vec<Value> = lines[..2].iter().map(|id| json!({"type": "sketch_curve", "id": id})).collect();
        let mut points: Vec<String> = ends[0].iter().chain(&ends[1]).cloned().collect();
        points.sort();
        points.dedup();
        items.extend(points.iter().map(|id| json!({"type": "sketch_point", "id": id})));
        run(&mut s, "selection.delete", json!({ "items": items }));
        let k = sketch(&s);
        assert_eq!(k.curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), vec![lines[2].clone()], "only the third line stays");
        assert!(k.point_index(&shared).is_some(), "the end it shares stays with it");
        let gone: Vec<&String> = points.iter().filter(|q| **q != shared).collect();
        assert!(gone.iter().all(|q| k.point_index(q).is_none()), "the two lines' own ends go: {gone:?}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(sketch(&s).curves.len(), 3);
        // The shared end picked on its own takes both lines it ends.
        run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_point", "id": shared}]}));
        assert_eq!(sketch(&s).curves.iter().map(|c| c.id.clone()).collect::<Vec<_>>(), vec![lines[0].clone()]);
    }

    /// A rectangle picked by clicking inside it (a profile) goes with Delete while sketching
    /// (#7107): its four lines go, the circle inside it (its hole) stays, and undo brings them
    /// back. Outside the sketch a profile still goes only with its sketch.
    #[test]
    fn a_profile_deletes_the_curves_around_it_while_sketching() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 3, "id": "hole"}));
        let index = {
            let st = s.model.state();
            solidcraft_sketch::profile_at_point(&st.sketch(sk).unwrap().profiles, cad_values::Vec2::new(30.0, 10.0)).unwrap()
        };
        let before = curves(&s, sk);
        assert_eq!(before.len(), 5, "four lines and a circle: {before:?}");
        let item = json!({"items": [{"type": "profile", "sketch": sk, "index": index}]});
        run(&mut s, "selection.delete", item.clone());
        assert_eq!(curves(&s, sk), vec!["hole".to_string()], "only the rectangle goes");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(curves(&s, sk), before);
        run(&mut s, "sketch.finish", json!({}));
        let err = s.execute("selection.delete", &item).unwrap_err().to_string();
        assert!(err.contains("a profile goes with its sketch") && err.contains("edit the sketch"), "{err}");
        assert_eq!(curves(&s, sk), before);
    }

    /// A region of two overlapping rectangles goes with Delete while sketching (#29415): only the
    /// lines that bound that region alone go; the lines it shares with the neighbouring region stay.
    #[test]
    fn a_profile_keeps_the_curves_it_shares_with_another_profile() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 10], "p1": [60, 30]}));
        let index = {
            let st = s.model.state();
            solidcraft_sketch::profile_at_point(&st.sketch(sk).unwrap().profiles, cad_values::Vec2::new(5.0, 5.0)).unwrap()
        };
        let count = |s: &Session| s.model.state().sketch(sk).unwrap().sketch.curves.len();
        assert_eq!(count(&s), 8);
        run(&mut s, "selection.delete", json!({"items": [{"type": "profile", "sketch": sk, "index": index}]}));
        // The left and bottom sides of the first rectangle bound only that region.
        assert_eq!(count(&s), 6, "the lines shared with the overlap stay");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(count(&s), 8);
    }

    /// A picked letter goes with its whole text, counters too (an O's inside is a profile of
    /// its own), and the rectangle beside it stays.
    #[test]
    fn a_letter_profile_deletes_its_whole_text_while_sketching() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
        run(&mut s, "sketch.text", json!({"text": "OB", "at": [60, 0], "height": 10}));
        let (index, rect) = {
            let st = s.model.state();
            let ss = st.sketch(sk).unwrap();
            let text = |id: &String| ss.sketch.curves.iter().any(|c| &c.id == id && c.link.is_some());
            let index = ss.profiles.iter().position(|p| p.outer_curves.iter().all(text)).unwrap();
            (index, ss.sketch.curves.iter().filter(|c| c.link.is_none()).map(|c| c.id.clone()).collect::<Vec<_>>())
        };
        assert_eq!(rect.len(), 4, "{rect:?}");
        assert!(curves(&s, sk).len() > 4, "the text has outlines");
        run(&mut s, "selection.delete", json!({"items": [{"type": "profile", "sketch": sk, "index": index}]}));
        assert_eq!(curves(&s, sk), rect, "the whole text goes, the rectangle stays");
    }

    /// #18464: a click on an imported mesh picks one of its faces; Delete then removes the mesh
    /// body instead of refusing with "Delete Face needs a solid body". A solid's face still
    /// becomes a Delete Face feature.
    #[test]
    fn delete_on_a_mesh_face_removes_the_mesh_body() {
        let mut s = Session::default();
        let dir = std::env::temp_dir().join(format!("solidcraft-delete-mesh-face-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stl = dir.join("cube.stl");
        let mut cube = Session::default();
        run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
        run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
        for _ in 0..2 {
            run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
        }
        let _ = std::fs::remove_dir_all(&dir);
        let meshes: Vec<String> = s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect();
        assert_eq!(meshes.len(), 2, "{meshes:?}");
        let face = json!({"type": "face", "body": meshes[0], "index": 0, "point": [10.0, 10.0, 20.0]});
        let r = run(&mut s, "selection.delete", json!({"items": [face]}));
        assert_eq!(r["bodies"], json!([meshes[0]]), "{r}");
        let left: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(left, vec![meshes[1].clone()], "only the other mesh is left");
        run(&mut s, "edit.undo", json!({}));
        let back: Vec<String> = s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect();
        assert_eq!(back, meshes, "undo brings the deleted mesh back");
    }

    /// Deleting an occurrence of a linked component must not renumber disambiguated body names
    /// (`VIS (3)` → `VIS (2)`) on untouched components, which would break downstream patterns and
    /// mirrors that reference those bodies by display name. Verified both in a live session and
    /// when opening a legacy design saved with unpinned colliding `body_names`.
    #[test]
    fn deleting_an_occurrence_keeps_other_components_disambiguated_body_names_and_patterns() {
        let dir = std::env::temp_dir().join(format!("solidcraft-delete-occ-renumber-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let save_part = |name: &str| {
            let path = dir.join(format!("{name}.sc"));
            let mut part = Session::default();
            run(&mut part, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "VIS"}));
            run(&mut part, "file.save", json!({"path": path.to_string_lossy()}));
            path
        };
        let (p1, p2, p3) = (save_part("S1"), save_part("S2"), save_part("S3"));

        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": p1.to_string_lossy(), "name": "S1"}));
        let s2 = run(&mut s, "component.insert_design", json!({"path": p2.to_string_lossy(), "name": "S2", "translate": [30, 0, 0]}));
        let s3 = run(&mut s, "component.insert_design", json!({"path": p3.to_string_lossy(), "name": "S3", "translate": [60, 0, 0]}));
        let occ_s2 = s2["occurrence"].as_u64().unwrap();
        let occ_s3 = s3["occurrence"].as_u64().unwrap();

        let body_names = |s: &Session| -> Vec<String> { s.model.state().bodies.iter().map(|b| b.name.clone()).collect() };
        assert_eq!(body_names(&s), ["VIS", "VIS (2)", "VIS (3)"]);

        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["VIS (3)"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 20, "name": "PatternVIS"}),
        );
        run(&mut s, "solid.mirror", json!({"bodies": ["VIS (3)"], "plane": {"origin": [0, 0, 20], "normal": [0, 0, 1]}, "name": "MirrorVIS"}));
        let pat = s.doc.find_feature("PatternVIS").unwrap();
        assert!(
            matches!(&pat.kind, solidcraft_doc::FeatureKind::Pattern { bodies, placements, .. } if bodies.len() == 1 && bodies[0] == "VIS (3)" && placements == &[vec![occ_s3]]),
            "{:?}",
            pat.kind
        );
        assert_eq!(body_names(&s), ["VIS", "VIS (2)", "VIS (3)", "VIS (3) (2)", "VIS (3) (3)", "VIS (3) (4)"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);

        // Save a legacy-style copy where the three linked Import features kept unpinned `["VIS"]`.
        let mut legacy_doc = (*s.doc).clone();
        for f in &mut legacy_doc.features {
            if matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. }) {
                f.body_names = vec!["VIS".into()];
            }
        }
        let legacy_json = legacy_doc.to_json();

        let assert_clean_delete = |s: &mut Session, label: &str| {
            let dry = run(s, "selection.delete", json!({"occurrences": [occ_s2], "dry_run": true}));
            assert_eq!(dry["would_fail"], json!([]), "{label} dry_run: {dry}");
            assert!(s.doc.occurrences.iter().any(|o| o.id == occ_s2), "{label}: dry_run must not mutate");

            let deleted = run(s, "selection.delete", json!({"occurrences": [occ_s2]}));
            assert_eq!(deleted["would_fail"], json!([]), "{label} delete: {deleted}");
            assert!(!s.doc.occurrences.iter().any(|o| o.id == occ_s2), "{label}: S2 occurrence removed");
            assert_eq!(
                body_names(s),
                ["VIS", "VIS (3)", "VIS (3) (2)", "VIS (3) (3)", "VIS (3) (4)"],
                "{label}: untouched VIS (3) and its pattern/mirror copies must stay intact"
            );
            for r in &s.model.results {
                assert!(r.error.is_none(), "{label}: feature `{}` failed: {:?}", r.name, r.error);
                assert!(r.warning.is_none(), "{label}: feature `{}` warned: {:?}", r.name, r.warning);
            }
            // Full recompute from scratch keeps the exact same bodies and zero errors.
            run(s, "timeline.compute_all", json!({}));
            assert_eq!(body_names(s), ["VIS", "VIS (3)", "VIS (3) (2)", "VIS (3) (3)", "VIS (3) (4)"], "{label} after compute_all");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{label} after compute_all");
        };

        // 1. Live session: delete S2, verify undo and redo.
        assert_clean_delete(&mut s, "live");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(body_names(&s), ["VIS", "VIS (2)", "VIS (3)", "VIS (3) (2)", "VIS (3) (3)", "VIS (3) (4)"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(body_names(&s), ["VIS", "VIS (3)", "VIS (3) (2)", "VIS (3) (3)", "VIS (3) (4)"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));

        // 2. Legacy design opened via `Session::opened_at` (the `doc.open` path).
        let mut opened = Session::opened_at(solidcraft_doc::Document::from_json(&legacy_json).unwrap(), None, None);
        assert!(!opened.is_dirty(), "pinning disambiguated names on open must not mark the design dirty");
        assert_clean_delete(&mut opened, "opened_at legacy");

        // 3. Legacy design constructed directly in memory via `Session::new`.
        let mut raw = Session::new(solidcraft_doc::Document::from_json(&legacy_json).unwrap());
        assert_clean_delete(&mut raw, "Session::new legacy");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #12081: a sketch pattern picked as a whole goes with Delete, also with a count of 1 (no
    /// copies). A pattern with copies takes its copies and their relations; the sources stay.
    #[test]
    fn a_sketch_pattern_deletes_with_or_without_copies_and_keeps_its_sources() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.line", json!({"points": [[10, 5], [15, 5]], "ids": ["source"]}));
        let single = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["source"], "count": 1, "spacing": 20}))["pattern"].clone();
        let triple = run(&mut s, "sketch.pattern.rectangular", json!({"entities": ["source"], "count": 3, "spacing": 20}))["pattern"].clone();
        let patterns = |s: &Session| s.doc.sketch(sk).unwrap().patterns.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        let constraints = |s: &Session| s.doc.sketch(sk).unwrap().constraints.len();
        assert_eq!(curves(&s, sk).len(), 3, "the source and two copies");
        let sketch = |s: &Session| serde_json::to_value(s.doc.sketch(sk).unwrap()).unwrap();
        let (before, relations) = (sketch(&s), constraints(&s));

        run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_pattern", "id": single}]}));
        assert_eq!(patterns(&s), vec![triple.as_str().unwrap().to_string()], "only the pattern with no copies goes");
        assert_eq!((curves(&s, sk).len(), constraints(&s)), (3, relations), "nothing else changes");
        run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_pattern", "id": triple}]}));
        assert!(patterns(&s).is_empty());
        assert_eq!(curves(&s, sk), vec!["source".to_string()], "the copies go, the source stays");
        assert!(constraints(&s) < relations, "the copies' relations go too");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(sketch(&s), before, "undo brings both patterns back");

        // A line drawn from a copy's end point uses that point: it stays, with the point.
        let end = format!("{}.end", curves(&s, sk).last().unwrap());
        run(&mut s, "sketch.line", json!({"points": [end, [35, 15]]}));
        let mine = curves(&s, sk).last().unwrap().clone();
        run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_pattern", "id": triple}]}));
        assert_eq!(curves(&s, sk), vec!["source".to_string(), mine.clone()]);
        run(&mut s, "edit.undo", json!({}));
        // Deleted along with the pattern, it leaves no point of the copy behind.
        let points = |s: &Session| s.doc.sketch(sk).unwrap().points.len();
        let all = points(&s);
        run(&mut s, "selection.delete", json!({"items": [{"type": "sketch_pattern", "id": triple}, {"type": "sketch_curve", "id": mine}]}));
        assert_eq!(curves(&s, sk), vec!["source".to_string()]);
        assert!(points(&s) + 5 <= all, "the line's two points and the copies' points go: {} of {all}", points(&s));
        let err = s.execute("sketch.delete", &json!({"entities": ["pat404"]})).unwrap_err().to_string();
        assert!(err.contains("unknown sketch entity"), "{err}");
    }

    fn curves(s: &Session, sk: u64) -> Vec<String> {
        s.model.state().sketch(sk).unwrap().sketch.curves.iter().map(|c| c.id.clone()).collect()
    }

    /// #24824: a line or point of a sketch that is not open, picked in the model, stays, and the reply
    /// names the sketch to edit, once for all that is picked of it: as the error when nothing else is
    /// deleted, else in `skipped`.
    #[test]
    fn a_sketch_line_picked_outside_its_sketch_names_the_sketch_to_edit() {
        let mut s = Session::default();
        let sk = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Outline"}))["sketch"].as_u64().unwrap();
        let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"][0].as_str().unwrap().to_string();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0]}));
        let before = s.doc.sketch(sk).unwrap().clone();
        let point = before.points.iter().map(|p| p.id.clone()).find(|id| id != "origin").unwrap();
        let picked = [
            json!({"type": "external_sketch_curve", "sketch": sk, "id": line}),
            json!({"type": "external_sketch_point", "sketch": sk, "id": point}),
            json!({"type": "body", "name": "Body1"}),
        ];
        let says = "the geometry is in sketch `Outline`: edit `Outline` to delete it";
        let refused = s.execute("selection.delete", &json!({"items": picked[..2]})).unwrap_err().to_string();
        assert!(refused.ends_with(says), "{refused}");
        assert_eq!(run(&mut s, "selection.delete", json!({"items": picked}))["skipped"], json!([says]));
        assert_eq!(bodies(&s), 0);
        assert_eq!(s.doc.sketch(sk).unwrap(), &before, "the sketch stays as it is");
    }

    /// #34091: deleting every face of a body says how to delete the body instead.
    #[test]
    fn deleting_every_face_of_a_body_says_to_delete_the_body() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 20}));
        let faces: Vec<Value> = [[50, 50, 20], [50, 100, 10], [0, 50, 10], [50, 0, 10], [100, 50, 10], [50, 50, 0]]
            .iter()
            .enumerate()
            .map(|(i, p)| json!({"type": "face", "body": "Body1", "index": i, "point": p}))
            .collect();
        let refused = s.execute("selection.delete", &json!({"items": faces})).unwrap_err().to_string();
        assert!(refused.contains("select the body itself"), "{refused}");
        assert_eq!(bodies(&s), 1);
    }
}
