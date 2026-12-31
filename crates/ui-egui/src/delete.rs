//! Delete (the Delete and Backspace keys, and every menu's Delete item): whatever is selected in
//! the viewport, the browser or the timeline goes in one undoable step through `selection.delete`.
//! When it takes other features with it, makes some fail or can't be done, the Delete window
//! ([`crate::dialogs_delete`]) opens on it. A confirmation asks where that window can't: with
//! another dialog or tool open, in a sketch or a drawing, and for picks of several kinds.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_engine::doc::KeptResults;

use crate::SolveApp;
use crate::ui_kit;

/// Longest list of names the confirmation shows before "and n more".
const MAX_LISTED: usize = 20;

/// A delete waiting for confirmation: its parameters and the dry run's report.
#[derive(Clone, Debug)]
pub struct Pending {
    /// The design asked about ([`solidcraft_engine::Session::uid`]). Its ids name other things in
    /// another one, so the card waits, hidden, until this design is shown again.
    pub session: u64,
    pub params: Value,
    pub report: Value,
    /// What the dry run computed ahead, for the delete to find (#9917).
    pub kept: Option<Arc<KeptResults>>,
}

/// The `solid.remove` parameters that take out what `params` (as `selection.delete` takes them)
/// deletes, for a delete of placed components, alone or with bodies. `None` for anything else, and
/// for a placement that isn't in the design now.
pub(crate) fn remove_params(app: &SolveApp, params: &Value) -> Option<Value> {
    let doc = &app.session.doc;
    let list = |key: &str| params.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let scoped = params.get("all_bodies").and_then(Value::as_bool).unwrap_or(false);
    if scoped || !list("canvases").is_empty() || !list("joints").is_empty() || !list("point_clouds").is_empty() {
        return None;
    }
    let mut occurrences = Vec::new();
    let mut bodies = Vec::new();
    for item in list("items") {
        match item["type"].as_str() {
            Some("occurrence") => occurrences.push(item["path"].as_array()?.last()?.as_u64()?),
            Some("body") => bodies.push(item["name"].as_str()?),
            _ => return None,
        }
    }
    for occurrence in list("occurrences") {
        occurrences.push(occurrence.as_u64()?);
    }
    for component in list("components") {
        let component = component.as_u64()?;
        occurrences.extend(doc.active_occurrences().filter(|o| o.component == component).map(|o| o.id));
    }
    occurrences.sort_unstable();
    occurrences.dedup();
    let unplaced = doc.unplaced_occurrences();
    let placed = |id: &u64| !unplaced.contains(id) && doc.occurrences.iter().any(|o| o.id == *id);
    if occurrences.is_empty() || !occurrences.iter().all(placed) {
        return None;
    }
    let mut remove = json!({ "occurrences": occurrences });
    if !bodies.is_empty() {
        remove["bodies"] = json!(bodies);
    }
    Some(remove)
}

/// What Delete acts on now: the selection (bodies locked on no placement), plus the components picked in
/// the browser (their occurrences).
pub fn selection_params(app: &SolveApp) -> Value {
    use solidcraft_engine::Sel;
    let mut items: Vec<Sel> = Vec::new();
    let locked = app.session.locked_on_any_placement(app.session.selection.iter().filter_map(|s| match s {
        Sel::Body { name } | Sel::Face { body: name, .. } => Some(name.as_str()),
        _ => None,
    }));
    let stays = |s: &&Sel| match s {
        Sel::Body { name } => locked.contains(name),
        // A face of a mesh stands for the whole mesh.
        Sel::Face { body, .. } => {
            locked.contains(body) && crate::open_meshing::session_world(&app.session).body(body).is_some_and(|b| b.body.is_mesh())
        }
        _ => false,
    };
    for s in app.session.selection.iter().filter(|s| !stays(s)) {
        // A MidPoint glyph shared by lines whose midpoints meet removes every constraint it
        // shows, and the point they shared when nothing else holds it.
        let group = match s {
            Sel::SketchConstraint { id } => crate::sketch_tools::active_glyph_deletion(app, id),
            _ => vec![s.clone()],
        };
        for g in group {
            if !items.contains(&g) {
                items.push(g);
            }
        }
    }
    let occurrences: Vec<u64> = app.tree.picked_components.iter().filter_map(|c| app.session.doc.occurrence_of(*c).map(|o| o.id)).collect();
    // Undo can remove a canvas while its Browser selection survives.
    let canvases: Vec<solidcraft_engine::doc::ids::ObjectId> =
        app.tree.picked_canvases.iter().copied().filter(|id| app.session.doc.canvases.iter().any(|c| c.id == *id)).collect();
    // A whole-body selection is a scope: name it, not the 56,100 bodies it covers.
    let mut params = json!({
        "items": items,
        "all_bodies": app.session.all_bodies_selected(),
        "occurrences": occurrences,
        "canvases": canvases,
        "joints": app.tree.picked_joints,
    });
    // A drawing's view goes with the views projected or cut from it, as a view takes its
    // dimensions with it: one delete, one undo step, and Ctrl+Z brings them all back.
    if items.iter().any(|item| matches!(item, Sel::Drawing { .. })) {
        params["contents"] = json!("delete");
    }
    params
}

fn is_empty(p: &Value) -> bool {
    let scoped = p.get("all_bodies").and_then(Value::as_bool).unwrap_or(false);
    !scoped
        && ["items", "occurrences", "components", "canvases", "joints", "groups"]
            .iter()
            .all(|k| p.get(*k).and_then(Value::as_array).is_none_or(|a| a.is_empty()))
}

fn shared_occurrences(app: &SolveApp, params: &Value) -> bool {
    let explicit = params.get("occurrences").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64);
    let selected = params
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "occurrence")
        .filter_map(|item| item["path"].as_array()?.last()?.as_u64());
    explicit.chain(selected).any(|id| app.session.occurrence_id_scope_count(id).is_ok_and(|n| n > 1))
}

/// Delete what is selected (the Delete key). A selected sketch dimension or constraint glyph
/// goes first, as before.
pub fn delete_selection(app: &mut SolveApp) {
    // In Frame Member, the tubes picked in the view are taken out of its path (#15705).
    if crate::dialogs_frame::remove_picked(app) {
        return;
    }
    // A selected weld (its bead clicked in the view, or its row in the Welds folder) goes whole.
    if crate::browser::delete_selected_weld(app) {
        return;
    }
    // A section picked by its row in the Analysis folder goes as its menu's Delete takes it.
    if crate::section_look_at::delete_picked(app) {
        return;
    }
    if crate::sketch3d::delete_selected(app) || crate::sketch_tools::delete_glyph(app) || crate::model_notes::delete_selected(app) {
        return;
    }
    // An automatic centre mark or line picked on the sheet is hidden from its view (#34859).
    if crate::drawing_sheet_page::auto_marks::hide_picked(app) {
        return;
    }
    let mut params = selection_params(app);
    // The keys reach here only while no field has the keyboard: with nothing else picked, a frame
    // or datum open in its tool goes as a selected item does.
    if is_empty(&params) && crate::model_gdt::delete_editing(app, false) {
        return;
    }
    // In Edit Joint with nothing else selected, Delete means the joint being edited (#3749).
    if is_empty(&params)
        && let Some(id) = edited_joint(app)
    {
        params["joints"] = json!([id]);
    }
    request(app, params);
}

/// Whether Delete has nothing to act on: nothing selected, no weld selected, and no joint open in
/// Edit Joint.
pub fn nothing_to_delete(app: &SolveApp) -> bool {
    is_empty(&selection_params(app))
        && edited_joint(app).is_none()
        && app.viewport.notes.selected.is_none()
        && crate::drawing_sheet_page::auto_marks::picked(app).is_none()
        && crate::browser::weld_to_delete(app).is_none()
        && !crate::section_look_at::deletable(app)
}

/// The joint the open Edit Joint dialog edits.
fn edited_joint(app: &SolveApp) -> Option<u64> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Joint(f))) => f.editing,
        _ => None,
    }
}

/// Why a joint cannot be deleted now (the history it changes is busy), if it cannot.
fn joint_delete_blocked(app: &SolveApp) -> Option<&'static str> {
    if app.dialog.is_some() {
        Some("Close the open dialog before deleting a joint")
    } else if app.tool.is_some() {
        Some("Finish the active tool before deleting a joint")
    } else if app.computing_since().is_some() {
        Some("Wait for the design to finish computing before deleting a joint")
    } else if app.file_load_holds() {
        Some("Wait for the file to finish loading before deleting a joint")
    } else {
        None
    }
}

/// Delete `params` (as `selection.delete` takes them): at once, or after a confirmation when
/// other features go with it or would fail. The dry run that finds out evaluates the history
/// after what is deleted, so it may compute off the window thread (#2678).
pub fn request(app: &mut SolveApp, mut params: Value) {
    if let Some(params) = params.as_object_mut() {
        params.entry("preserve_projection_link").or_insert(json!(true));
    }
    let joints: Vec<u64> = params.get("joints").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect();
    if !joints.is_empty() {
        // Deleting just the joint Edit Joint edits closes the dialog first, as its Cancel does.
        let only_edited = edited_joint(app).is_some_and(|id| joints == [id])
            && ["items", "occurrences", "components", "canvases"]
                .iter()
                .all(|k| params.get(*k).and_then(Value::as_array).is_none_or(|a| a.is_empty()));
        if only_edited && app.applying.is_none() && app.tool.is_none() && app.computing_since().is_none() && !app.file_load_holds() {
            crate::dialogs::cancel(app);
        }
        if let Some(why) = joint_delete_blocked(app) {
            app.set_status(why, true);
            return;
        }
    }
    if is_empty(&params) {
        return;
    }
    let mut dry = params.clone();
    dry["dry_run"] = json!(true);
    app.check_delete(vec![("selection.delete".to_string(), dry)], crate::deferred::AfterCheck(params));
}

/// The names a delete's report lists under `key`.
pub(crate) fn names(report: &Value, key: &str) -> Vec<String> {
    report[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// [`request`] once its dry run's report is in.
pub(crate) fn checked(app: &mut SolveApp, params: Value, report: Result<Value, String>, kept: Option<Arc<KeptResults>>) {
    let report = match report {
        Ok(r) => r,
        Err(e) => {
            // The window opens on what was picked, to say why and offer what can go instead.
            if !crate::dialogs_delete::open(app, &params, None) {
                app.set_status(e.replace("selection.delete: ", ""), true);
            }
            return;
        }
    };
    let further = crate::dialogs_delete::reaches_further(app, &params, &report).unwrap_or_else(|| takes_more(app, &params, &report));
    if !further {
        run(app, &params, kept);
    } else if !crate::dialogs_delete::open(app, &params, Some(&report)) {
        app.menu.confirm = Some(Pending { session: app.session.uid, params, report, kept });
    }
}

/// Whether a delete the window has no icon for (picks of several kinds, a joint, a drawing's view)
/// does more than was asked for, by the `report` of its trial run.
fn takes_more(app: &SolveApp, params: &Value, report: &Value) -> bool {
    let items = params.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let asked = items.iter().filter(|i| i["type"] == "feature" || i["type"] == "plane").count();
    // An ink delete can remove the sketch it emptied as part of the requested delete.
    let emptied = report["emptied_ink_sketches"].as_array().map_or(0, Vec::len);
    let extra = report["deleted"].as_array().is_some_and(|deleted| deleted.len() > asked + emptied);
    let fails = report["would_fail"].as_array().is_some_and(|a| !a.is_empty());
    let images = !names(report, "lost_canvases").is_empty();
    extra || fails || images || shared_occurrences(app, params)
}

/// Delete for real. With the history rolled back it builds the history after the marker to see
/// what the delete breaks: the dry run built it ahead, off the window thread, and `kept` it.
fn run(app: &mut SolveApp, params: &Value, kept: Option<Arc<KeptResults>>) {
    match app.run_with_kept(kept, |app| app.run("selection.delete", params.clone())) {
        Ok(r) => {
            app.tree.picked_components.clear();
            app.tree.picked_canvases.clear();
            app.tree.picked_joints.clear();
            // What was skipped, and what a Delete Face took beyond the faces picked.
            let skipped = r["skipped"].as_array().and_then(|a| a.first()).and_then(Value::as_str).map(|s| format!("deleted; {s}"));
            let grown = r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string);
            let mut lines: Vec<String> = skipped.into_iter().chain(grown).collect();
            if !lines.is_empty() {
                // Beside a released sketch pattern, which offers Undo (#39672).
                let released = r["released_patterns"].as_array().is_some_and(|patterns| !patterns.is_empty());
                if released {
                    lines.insert(0, tr!("sketch.delete_pattern_released").into());
                }
                app.set_status(lines.join(" "), false);
                app.status_undo = released;
            }
        }
        Err(e) => app.set_status(e.replace("selection.delete: ", ""), true),
    }
}

/// What the Delete Face a reply made or edited (`face.delete`, `timeline.redefine`) deleted beyond
/// its pick, for the status line.
pub(crate) fn grown_note(app: &SolveApp, reply: &Value) -> Option<String> {
    let id = reply.get("feature").and_then(Value::as_u64)?;
    app.session.model.result(id)?.state.grown_faces(id).map(solidcraft_engine::doc::GrownFaces::notice)
}

/// Answer the Delete window, or the confirmation when the window isn't open (also `ui.confirm`):
/// delete (or remove, where the window is set to), or keep everything. Whether either was open.
pub fn confirm(app: &mut SolveApp, accept: bool) -> Result<bool, String> {
    if let Some(answered) = crate::dialogs::answer_delete(app, accept) {
        return answered.map(|()| true);
    }
    Ok(answer_card(app, accept))
}

/// Answer the confirmation card alone, whatever else is open. Whether it was there.
fn answer_card(app: &mut SolveApp, accept: bool) -> bool {
    let Some(p) = app.menu.confirm.take_if(|p| p.session == app.session.uid) else { return false };
    if accept {
        run(app, &p.params, p.kept);
    }
    true
}

/// The confirmation card.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(p) = app.menu.confirm.clone().filter(|p| p.session == app.session.uid) else { return };
    let list = |k: &str| names(&p.report, k);
    let (mut deleted, fails) = (list("deleted"), list("would_fail"));
    // A drawing's views are listed by the names the browser gives them: those that go beyond the
    // ones selected, as the report's ids say.
    let asked: Vec<&str> = p.params["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["type"] == "drawing")
        .filter_map(|item| item["object"].as_str())
        .collect();
    if !asked.is_empty() {
        let names: Vec<String> = list("views")
            .iter()
            .filter(|view| !asked.contains(&view.as_str()))
            .filter_map(|view| solidcraft_engine::doc::ids::decode(view))
            .filter_map(|view| crate::drawing_workspace::browser::name_of(app, view))
            .collect();
        if names.len() == deleted.len() {
            deleted = names;
        }
    }
    let shared = shared_occurrences(app, &p.params);
    // A drawing's delete takes views with it, not features: the list is headed so.
    let of_drawing = p.params["items"].as_array().is_some_and(|items| items.iter().any(|item| item["type"] == "drawing"));
    let also = if of_drawing { tr!("delete.views_too") } else { solidcraft_ui_text::tr_label("These features will be deleted:") };
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("sc_delete_confirm"), "delete", solidcraft_ui_text::tr_label("Delete"))
        .tone(ui_kit::Tone::Danger)
        .actions(tr!("ui.delete"), "Cancel", None)
        .show(ctx, true, |ui| {
            if shared {
                ui_kit::text(
                    ui,
                    solidcraft_ui_text::tr_label("This child is shared. Deleting it removes it from every copy of its parent."),
                    ui_kit::Text::Report("shared", false),
                );
            }
            for (key, heading, names, error) in
                [("deleted", also, &deleted, false), ("fails", solidcraft_ui_text::tr_label("These features will fail:"), &fails, true)]
            {
                if names.is_empty() {
                    continue;
                }
                ui_kit::text(ui, heading, ui_kit::Text::Report(key, error));
                for name in names.iter().take(MAX_LISTED) {
                    ui_kit::text(ui, &format!("  • {name}"), ui_kit::Text::Report(&format!("{key}:{name}"), error));
                }
                if names.len() > MAX_LISTED {
                    let more = (names.len() - MAX_LISTED).to_string();
                    ui_kit::text(ui, &tr!("delete.and_more", count = &more), ui_kit::Text::Report(&format!("{key}:more"), error));
                }
            }
            let canvases = list("lost_canvases");
            if !canvases.is_empty() {
                let lost = tr!("delete.canvases_lose_sketch", names = &canvases.join(", "));
                ui_kit::text(ui, &lost, ui_kit::Text::Report("lost_canvases", true));
            }
        });
    match action {
        ui_kit::Action::Ok => answer_card(app, true),
        ui_kit::Action::Cancel => answer_card(app, false),
        _ => closed && answer_card(app, false),
    };
}
