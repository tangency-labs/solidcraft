//! The Manufacturing entry of Document Settings (#21070, RFC 0023): the design's setups. Each is a
//! way the design is made: a process (none, FDM, CNC), what it covers (the whole design or one
//! body) and, for FDM, a profile (print direction, layer height, line width, minimum wall). One
//! is active: the view's "Show manufacturing intent" draws its intent, and this window edits it.
//! OK applies the edits and the choice of the active setup (`intent.setup.set` and
//! `intent.setup.activate`, each an undo step); Cancel and the close button change nothing: edits
//! to a setup stay drafts, kept by setup id while another is chosen, until OK.
//! Adding, removing and exporting from a setup are actions that run at once
//! (`intent.setup.add`, `intent.setup.remove`, `intent.setup.export`). Export from setup applies
//! its setup's edits once a file is chosen (cancelling keeps nothing); File > Export includes the active setup's intent only while the view shows
//! it (`export_intent`).

use std::collections::BTreeMap;

use serde_json::{Value, json};
use solidcraft_engine::doc::{FabricationMode, IntentSetup, SetupTarget};

use crate::SolveApp;
use crate::ui_kit::{self, action_row, choice_row, expr_row, text_row};

/// The directions offered, as the layers' up: +Z first (the design default). A design direction
/// that is none of them is kept as it is.
const AXES: &[[f64; 3]] = &[[0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]];

/// What a click on an action button asks for, done after the frame's drawing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Add,
    Remove,
    Export,
    ExportAnyway,
}

/// The fields of one setup as typed: its draft until OK.
#[derive(Clone)]
struct Fields {
    name: String,
    process: usize,
    layer_height: String,
    line_width: String,
    min_wall: String,
    direction: usize,
    target: usize,
}

/// What is being typed; the setups themselves live in the document.
pub struct ManufacturingSettings {
    /// The design the window was opened for: it closes when another is shown.
    uid: u64,
    /// The active setup as chosen here: 0 for none, else 1 + the setup's place in the design.
    active: usize,
    /// Whose values the fields below hold (same numbering as `active`).
    loaded: usize,
    /// The setup's name as typed.
    name: String,
    /// An index into [`FabricationMode::ALL`].
    process: usize,
    /// The layer height, line width and minimum wall as typed ("0.2 mm").
    layer_height: String,
    line_width: String,
    min_wall: String,
    /// An index into [`AXES`], or `AXES.len()` for the setup's own direction.
    direction: usize,
    /// 0 for the whole design, else 1 + the place of the body in `bodies`.
    target: usize,
    /// The edits to setups that were left for another (by setup id), applied at OK.
    drafts: BTreeMap<String, Fields>,
    /// The bodies a setup can be for (definition names).
    bodies: Vec<String>,
    /// The name of the setup the Add button makes.
    new_name: String,
    /// The last refusal.
    error: Option<String>,
    /// An export a detached item stopped (setup id, path): offered again as Export anyway.
    retry: Option<(String, String)>,
    /// A button was clicked.
    act: Option<Act>,
}

/// Open the window on the design's setups, the active one chosen.
pub fn open(app: &mut SolveApp) {
    let intent = &app.session.doc.manufacturing_intent;
    let at = intent.active_setup.as_deref().and_then(|id| intent.setups.iter().position(|s| s.id == id)).map_or(0, |i| i + 1);
    let mut d = ManufacturingSettings {
        uid: app.session.uid,
        active: at,
        loaded: usize::MAX,
        name: String::new(),
        process: 0,
        layer_height: String::new(),
        line_width: String::new(),
        min_wall: String::new(),
        direction: 0,
        target: 0,
        drafts: BTreeMap::new(),
        bodies: Vec::new(),
        new_name: String::new(),
        error: None,
        retry: None,
        act: None,
    };
    load(app, &mut d, at);
    app.manufacturing_settings = Some(d);
}

/// Close it, changing nothing.
pub fn close(app: &mut SolveApp) {
    app.manufacturing_settings = None;
}

/// The id of the setup the fields were loaded from.
fn loaded_id(app: &SolveApp, d: &ManufacturingSettings) -> Option<String> {
    d.loaded.checked_sub(1).and_then(|i| app.session.doc.manufacturing_intent.setups.get(i)).map(|s| s.id.clone())
}

/// Keep the fields as the draft of the setup they were loaded from.
fn stash(app: &SolveApp, d: &mut ManufacturingSettings) {
    if let Some(id) = loaded_id(app, d) {
        let f = Fields {
            name: d.name.clone(),
            process: d.process,
            layer_height: d.layer_height.clone(),
            line_width: d.line_width.clone(),
            min_wall: d.min_wall.clone(),
            direction: d.direction,
            target: d.target,
        };
        d.drafts.insert(id, f);
    }
}

/// Put the values of setup number `at` (0: none) into the fields: its draft when it has one, else
/// what the design saves. The fields of the setup shown until now are kept as its draft.
fn load(app: &SolveApp, d: &mut ManufacturingSettings, at: usize) {
    stash(app, d);
    d.active = at;
    d.loaded = at;
    d.bodies = app.session.world_state().map(|w| w.bodies.iter().map(|b| b.definition_name().to_string()).collect()).unwrap_or_default();
    d.bodies.sort();
    d.bodies.dedup();
    let Some(setup) = at.checked_sub(1).and_then(|i| app.session.doc.manufacturing_intent.setups.get(i)) else { return };
    if let Some(f) = d.drafts.get(&setup.id).cloned() {
        (d.name, d.process, d.layer_height, d.line_width, d.min_wall, d.direction, d.target) =
            (f.name, f.process, f.layer_height, f.line_width, f.min_wall, f.direction, f.target);
        return;
    }
    d.name = setup.name.clone();
    d.process = FabricationMode::ALL.iter().position(|m| *m == setup.process).unwrap_or(0);
    d.direction = AXES.iter().position(|a| *a == setup.profile.direction).unwrap_or(AXES.len());
    d.layer_height = format!("{} mm", setup.profile.layer_height);
    d.line_width = format!("{} mm", setup.profile.line_width);
    d.min_wall = format!("{} mm", setup.profile.min_wall);
    d.target = match &setup.target {
        SetupTarget::Design => 0,
        SetupTarget::Body { body } => d.bodies.iter().position(|b| b == body).map_or(0, |i| i + 1),
    };
}

fn millimetres(text: &str) -> Option<f64> {
    text.trim().trim_end_matches("mm").trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Apply one setup's edited fields: one `intent.setup.set`, only when something differs.
fn commit(app: &mut SolveApp, id: &str, d: &Fields, bodies: &[String]) -> Result<(), String> {
    if let Some(params) = prepare(app, id, d, bodies)? {
        app.run("intent.setup.set", params)?;
    }
    Ok(())
}

/// The `intent.setup.set` parameters for one setup's edited fields, or `None` when nothing
/// differs. Checks the fields only; the design is not touched.
fn prepare(app: &SolveApp, id: &str, d: &Fields, bodies: &[String]) -> Result<Option<Value>, String> {
    let Some(was) = app.session.doc.manufacturing_intent.setup(id).cloned() else { return Ok(None) };
    let process = FabricationMode::ALL.get(d.process).copied().unwrap_or_default();
    let mut params = json!({"setup": was.id});
    let mut changed = false;
    if d.name.trim() != was.name {
        params["name"] = json!(d.name.trim());
        changed = true;
    }
    if process != was.process {
        params["process"] = json!(process.name());
        changed = true;
    }
    let want_body = d.target.checked_sub(1).and_then(|i| bodies.get(i)).cloned().unwrap_or_default();
    let had_body = match &was.target {
        SetupTarget::Design => String::new(),
        SetupTarget::Body { body } => body.clone(),
    };
    if want_body != had_body {
        params["body"] = json!(want_body);
        changed = true;
    }
    if process == FabricationMode::Fdm {
        let (Some(layer), Some(line), Some(wall)) = (millimetres(&d.layer_height), millimetres(&d.line_width), millimetres(&d.min_wall)) else {
            return Err(solidcraft_ui_text::tr_by_id("error.intent_layer").to_string());
        };
        let direction = AXES.get(d.direction).copied().unwrap_or(was.profile.direction);
        if direction != was.profile.direction {
            params["direction"] = json!(direction);
            changed = true;
        }
        for (key, now, then) in [
            ("layer_height", layer, was.profile.layer_height),
            ("line_width", line, was.profile.line_width),
            ("min_wall", wall, was.profile.min_wall),
        ] {
            if now != then {
                params[key] = json!(now);
                changed = true;
            }
        }
    }
    Ok(changed.then_some(params))
}

/// Check the edits to the setup being shown without saving them: they stay its draft. A refused
/// one is shown with its reason.
fn check_fields(app: &SolveApp, d: &mut ManufacturingSettings) -> bool {
    stash(app, d);
    let Some(id) = loaded_id(app, d) else { return true };
    let Some(f) = d.drafts.get(&id).cloned() else { return true };
    match prepare(app, &id, &f, &d.bodies) {
        Ok(_) => true,
        Err(e) => {
            d.error = Some(e);
            false
        }
    }
}

/// Save the draft of setup `id`, now: an export confirmed in the save dialog writes the saved
/// setup. Without the window, or a draft, there is nothing to save.
fn apply_draft(app: &mut SolveApp, id: &str) -> bool {
    let Some(mut d) = app.manufacturing_settings.take() else { return true };
    let ok = match d.drafts.get(id).cloned() {
        None => true,
        Some(f) => match commit(app, id, &f, &d.bodies) {
            Ok(()) => {
                d.drafts.remove(id);
                true
            }
            Err(e) => {
                d.error = Some(e);
                false
            }
        },
    };
    // Showing the setup again takes its values from the design, not from the stale fields.
    d.loaded = usize::MAX;
    let at = d.active;
    load(app, &mut d, at);
    app.manufacturing_settings = Some(d);
    ok
}

/// Apply the edits and the choice of the active setup, all or nothing; the window stays open with
/// the reason when they are refused. Every draft is checked first, so a refused one changes
/// nothing, and the changes themselves are undone together if the design refuses one.
fn apply(app: &mut SolveApp, d: &mut ManufacturingSettings) -> bool {
    stash(app, d);
    let mut sets = Vec::new();
    for (id, f) in d.drafts.clone() {
        match prepare(app, &id, &f, &d.bodies) {
            Ok(params) => sets.extend(params),
            Err(e) => {
                // Show the setup that was refused, with the reason.
                let intent = &app.session.doc.manufacturing_intent;
                if let Some(at) = intent.setups.iter().position(|s| s.id == id) {
                    d.active = at + 1;
                }
                d.error = Some(e);
                return false;
            }
        }
    }
    let intent = &app.session.doc.manufacturing_intent;
    let wanted = d.active.checked_sub(1).and_then(|i| intent.setups.get(i)).map(|s| s.id.clone());
    let activate = (wanted != intent.active_setup).then(|| match &wanted {
        Some(id) => json!({"setup": id}),
        None => json!({}),
    });
    if sets.is_empty() && activate.is_none() {
        d.drafts.clear();
        return true;
    }
    let checkpoint = app.run("edit.checkpoint", json!({})).ok().and_then(|v| v["checkpoint"].as_u64());
    let mut failure = None;
    for params in sets {
        if let Err(e) = app.run("intent.setup.set", params) {
            failure = Some(e);
            break;
        }
    }
    if failure.is_none()
        && let Some(params) = activate
        && let Err(e) = app.run("intent.setup.activate", params)
    {
        failure = Some(e);
    }
    if let Some(id) = checkpoint {
        let restore = if failure.is_some() { json!({"checkpoint": id}) } else { json!({"checkpoint": id, "forget": true}) };
        let _ = app.run("edit.restore_checkpoint", restore);
    }
    match failure {
        Some(e) => {
            d.error = Some(e);
            false
        }
        None => {
            d.drafts.clear();
            true
        }
    }
}

/// The file name offered for an export from `setup`: the design's name and the setup's, in the
/// format its process is printed or machined from.
fn offered(app: &SolveApp, setup: &IntentSetup) -> String {
    let ext = if setup.process == FabricationMode::Fdm { "3mf" } else { "step" };
    format!("{} ({}).{ext}", app.session.doc.name, setup.name)
}

/// Export from setup `id` to `path`. A detached item stops it with a reason the window shows
/// beside an Export anyway button, which asks again with `force`.
fn run_export(app: &mut SolveApp, id: String, path: String, force: bool) {
    let mut params = json!({"setup": id, "path": path});
    if force {
        params["export_anyway"] = json!(true);
    }
    match app.run("intent.setup.export", params) {
        Ok(result) => {
            if let Some(d) = app.manufacturing_settings.as_mut() {
                d.error = None;
                d.retry = None;
            }
            crate::toolbar::exported(app, &path, &result);
        }
        Err(e) => {
            if let Some(d) = app.manufacturing_settings.as_mut() {
                d.retry = e.contains("detached").then(|| (id.clone(), path.clone()));
                d.error = Some(e);
            }
        }
    }
}

/// Ask where to write the file, then export from the setup.
fn export(app: &mut SolveApp, id: String) {
    let Some(setup) = app.session.doc.manufacturing_intent.setup(&id).cloned() else { return };
    let name = offered(app, &setup);
    app.pick_save(&name, &["3mf", "stl", "step", "stp"], move |app, path| {
        // Cancelling the dialog keeps nothing: the edits are saved only once a file is chosen.
        if let Some(path) = path
            && apply_draft(app, &id)
        {
            run_export(app, id, path, false);
        }
    });
}

/// Do what a button asked for, then show the setups as they are now.
fn act(app: &mut SolveApp, d: &mut ManufacturingSettings, what: Act) {
    d.error = None;
    let id = d.loaded.checked_sub(1).and_then(|i| app.session.doc.manufacturing_intent.setups.get(i)).map(|s| s.id.clone());
    match what {
        Act::Add => {
            let n = app.session.doc.manufacturing_intent.setups.len() + 1;
            let name = match d.new_name.trim() {
                "" => solidcraft_ui_text::tr_by_id("ui.intent.setup_default").replace("{n}", &n.to_string()),
                typed => typed.to_string(),
            };
            match app.run("intent.setup.add", json!({"name": name, "process": "fdm", "activate": true})) {
                Ok(_) => {
                    d.new_name.clear();
                    let last = app.session.doc.manufacturing_intent.setups.len();
                    load(app, d, last);
                }
                Err(e) => d.error = Some(e),
            }
        }
        Act::Remove => {
            let Some(id) = id else { return };
            match app.run("intent.setup.remove", json!({"setup": id})) {
                Ok(_) => {
                    d.drafts.remove(&id);
                    d.loaded = usize::MAX;
                    let intent = &app.session.doc.manufacturing_intent;
                    let at = intent.active_setup.as_deref().and_then(|id| intent.setups.iter().position(|s| s.id == id)).map_or(0, |i| i + 1);
                    load(app, d, at);
                }
                Err(e) => d.error = Some(e),
            }
        }
        Act::Export => {
            if let Some(id) = id
                && check_fields(app, d)
            {
                export(app, id);
            }
        }
        Act::ExportAnyway => {
            if let Some((id, path)) = d.retry.take() {
                run_export(app, id, path, true);
            }
        }
    }
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut d) = app.manufacturing_settings.take() else { return };
    if d.uid != app.session.uid {
        return;
    }
    // Another setup was chosen: its values replace the fields (the edits to the last one stay
    // as its draft until OK).
    if d.active != d.loaded {
        let wanted = d.active;
        load(app, &mut d, wanted);
    }
    let title = solidcraft_ui_text::tr_by_id("ui.intent.manufacturing");
    let window = ui_kit::Window::new(egui::Id::unique("sc_manufacturing_settings"), "settings", title).fields();
    let (pivot, at) = crate::shell::floating_editor_anchor(app, ctx);
    let window = window.placed(pivot, at);
    let setups: Vec<String> = app.session.doc.manufacturing_intent.setups.iter().map(|s| s.name.clone()).collect();
    let (closed, action) = window.show(ctx, true, |ui| {
        let t = solidcraft_ui_text::tr_by_id;
        let mut names: Vec<&str> = vec![t("ui.intent.setup_none")];
        names.extend(setups.iter().map(String::as_str));
        choice_row(ui, t("ui.intent.setup"), "manufacturing_setup", &mut d.active, &names);
        if d.loaded > 0 {
            text_row(ui, t("ui.intent.setup_name"), &mut d.name, "");
            choice_row(
                ui,
                t("ui.intent.mode"),
                "manufacturing_mode",
                &mut d.process,
                &[t("ui.intent.mode_none"), t("ui.intent.mode_fdm"), t("ui.intent.mode_cnc")],
            );
            let mut covers: Vec<&str> = vec![t("ui.intent.target_design")];
            covers.extend(d.bodies.iter().map(String::as_str));
            choice_row(ui, t("ui.intent.target"), "manufacturing_target", &mut d.target, &covers);
            if FabricationMode::ALL.get(d.process) == Some(&FabricationMode::Fdm) {
                let labels = [
                    t("ui.intent.up_z"),
                    t("ui.intent.down_z"),
                    t("ui.intent.up_x"),
                    t("ui.intent.down_x"),
                    t("ui.intent.up_y"),
                    t("ui.intent.down_y"),
                    t("ui.intent.as_set"),
                ];
                let available = if d.direction == AXES.len() { labels.len() } else { labels.len() - 1 };
                choice_row(ui, t("ui.intent.direction"), "manufacturing_direction", &mut d.direction, &labels[..available]);
                expr_row(ui, t("ui.intent.layer_height"), &mut d.layer_height);
                expr_row(ui, t("ui.intent.line_width"), &mut d.line_width);
                expr_row(ui, t("ui.intent.min_wall"), &mut d.min_wall);
            }
            if action_row(ui, "intent_export_setup", t("ui.intent.export_setup")) {
                d.act = Some(Act::Export);
            }
            if action_row(ui, "intent_remove_setup", t("ui.intent.remove_setup")) {
                d.act = Some(Act::Remove);
            }
        }
        text_row(ui, t("ui.intent.new_setup"), &mut d.new_name, "");
        if action_row(ui, "intent_add_setup", t("ui.intent.add_setup")) {
            d.act = Some(Act::Add);
        }
        if let Some(error) = &d.error {
            ui_kit::text(ui, error, ui_kit::Text::Report("error", true));
        }
        if d.retry.is_some() && action_row(ui, "intent_export_anyway", t("ui.intent.export_anyway")) {
            d.act = Some(Act::ExportAnyway);
        }
    });
    if let Some(what) = d.act.take() {
        act(app, &mut d, what);
    }
    if closed || action == ui_kit::Action::Cancel || (action == ui_kit::Action::Ok && apply(app, &mut d)) {
        return;
    }
    app.manufacturing_settings = Some(d);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Act, act, apply, load, open};
    use crate::scenario::Harness;

    /// An edit to a setup stays a draft while another is chosen and is applied by OK only: Cancel
    /// (dropping the window) leaves the design as it was.
    #[test]
    fn edits_wait_for_ok_across_a_change_of_setup() {
        let mut h = Harness::new();
        h.app.run("intent.setup.add", json!({"name": "A", "process": "fdm"})).unwrap();
        h.app.run("intent.setup.add", json!({"name": "B", "process": "cnc"})).unwrap();
        let saved = h.app.session.doc.to_json();
        open(&mut h.app);
        let mut d = h.app.manufacturing_settings.take().expect("the window is open");
        load(&h.app, &mut d, 1);
        d.name = "A renamed".to_string();
        load(&h.app, &mut d, 2);
        assert_eq!(d.name, "B", "the other setup's own values");
        load(&h.app, &mut d, 1);
        assert_eq!(d.name, "A renamed", "the draft comes back");
        assert_eq!(h.app.session.doc.to_json(), saved, "nothing is saved before OK");
        load(&h.app, &mut d, 2);
        assert!(apply(&mut h.app, &mut d), "{:?}", d.error);
        assert_eq!(h.app.session.doc.manufacturing_intent.setups[0].name, "A renamed");
    }

    /// OK is all or nothing: a later setup's draft that fails validation leaves an earlier valid
    /// draft unsaved, and Cancel after the failed OK keeps nothing.
    #[test]
    fn a_refused_draft_leaves_every_setup_unchanged() {
        let mut h = Harness::new();
        h.app.run("intent.setup.add", json!({"name": "A", "process": "fdm"})).unwrap();
        h.app.run("intent.setup.add", json!({"name": "B", "process": "fdm"})).unwrap();
        let saved = h.app.session.doc.to_json();
        open(&mut h.app);
        let mut d = h.app.manufacturing_settings.take().expect("the window is open");
        load(&h.app, &mut d, 1);
        d.name = "A renamed".to_string();
        load(&h.app, &mut d, 2);
        d.layer_height = "not a number".to_string();
        d.name = "B renamed".to_string();
        assert!(!apply(&mut h.app, &mut d), "the invalid draft refuses OK");
        assert!(d.error.is_some(), "the reason is shown");
        assert_eq!(h.app.session.doc.to_json(), saved, "neither setup changed");
        // Cancel drops the window: still nothing saved.
        drop(d);
        assert_eq!(h.app.session.doc.to_json(), saved);
        let names: Vec<_> = h.app.session.doc.manufacturing_intent.setups.iter().map(|s| s.name.clone()).collect();
        assert_eq!(names, ["A", "B"]);
    }

    /// Export from a setup saves its edits only once a file is chosen: cancelling the save dialog,
    /// then Setups, leaves the setup as it was; choosing a file saves them.
    #[test]
    fn cancelling_an_export_from_setups_saves_nothing() {
        let mut h = Harness::new();
        h.app.run("intent.setup.add", json!({"name": "A", "process": "fdm"})).unwrap();
        let saved = h.app.session.doc.to_json();
        open(&mut h.app);
        let mut d = h.app.manufacturing_settings.take().expect("the window is open");
        load(&h.app, &mut d, 1);
        d.name = "A renamed".to_string();
        // The save dialog is cancelled.
        h.app.services.pick_save = Some(Box::new(|_, _| Box::pin(std::future::ready(None))));
        act(&mut h.app, &mut d, Act::Export);
        assert!(d.error.is_none(), "{:?}", d.error);
        h.app.manufacturing_settings = Some(d);
        h.frames(3);
        assert_eq!(h.app.session.doc.to_json(), saved, "nothing is saved by a cancelled export");
        // Cancel on Setups drops the window: still nothing saved.
        crate::manufacturing_settings::close(&mut h.app);
        assert_eq!(h.app.session.doc.manufacturing_intent.setups[0].name, "A");

        // A file chosen saves the edits.
        open(&mut h.app);
        let mut d = h.app.manufacturing_settings.take().expect("the window is open");
        load(&h.app, &mut d, 1);
        d.name = "A renamed".to_string();
        let dir = h.dir.clone();
        h.app.services.pick_save = Some(Box::new(move |name, _| Box::pin(std::future::ready(Some(dir.join(name).to_string_lossy().into_owned())))));
        act(&mut h.app, &mut d, Act::Export);
        h.app.manufacturing_settings = Some(d);
        h.frames(3);
        assert_eq!(h.app.session.doc.manufacturing_intent.setups[0].name, "A renamed");
    }
}
