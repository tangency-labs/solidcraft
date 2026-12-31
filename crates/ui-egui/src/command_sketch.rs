//! A new sketch drawn from inside a feature's dialog (#6383). New Sketch (or a click on an
//! origin or construction plane while the profiles are still empty) puts the dialog aside and
//! opens a sketch; finishing or cancelling the sketch brings the dialog back, with the new
//! sketch's profile picked when it has only one (with more, the user picks). OK makes the sketch
//! and the feature one undo step; Cancel leaves the design and its undo history as they were
//! before New Sketch. Unless something else was changed while the dialog was back, or a setting
//! of the design ([`same_settings`]) while its sketch was open: going back would lose it, Undo
//! included, so Cancel then keeps the design as it is.
//!
//! The sketch stays a timeline entry of its own and the feature's command runs as from any other
//! sketch: only the dialog and the undo history know the two were made together. A dialog kind
//! offers it through [`profile_input`]; only Extrude does so far.

use std::sync::Arc;

use serde_json::json;
use solidcraft_engine::doc::{Document, FeatureKind};
use solidcraft_engine::{Sel, StepId};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::Field;

/// A feature dialog that drew (or is drawing) its own sketch.
pub struct InlineSketch {
    /// The waiting dialog, while its sketch (or the pick of the sketch's plane) is open.
    parked: Option<Dialog>,
    /// The command whose dialog it is: its label names the merged undo step.
    command: &'static str,
    /// The input of the dialog that takes the new sketch's profiles.
    input: usize,
    /// The design and undo history before the first New Sketch: Cancel goes back to it.
    checkpoint: u64,
    start_doc: Arc<Document>,
    start_undo: crate::undo_merge::UndoMark,
    /// The design when the dialog was put aside: a sketch not in it is the new one.
    parked_doc: Arc<Document>,
    /// The newest undo step then.
    parked_at: Option<StepId>,
    /// The status line has said how to go back to the dialog.
    told: bool,
    /// The newest undo step when the dialog last came back.
    back_at: Option<StepId>,
    /// Something was done besides the sketch that going back would lose.
    other_work: bool,
}

impl InlineSketch {
    /// The dialog waiting while its sketch is drawn.
    pub fn parked(&self) -> Option<&Dialog> {
        self.parked.as_ref()
    }

    /// Whether the design was changed since the dialog came back, or besides an earlier New
    /// Sketch. Only meaningful once it has come back.
    fn changed_from_dialog(&self, app: &SolveApp) -> bool {
        self.other_work || app.session.undo.iter().any(|step| Some(step.id) > self.back_at)
    }

    /// Whether a setting was changed while the dialog was put aside: the design differs, or a
    /// step made meanwhile (Cancel Sketch keeps what it took back as one) does.
    fn settings_changed_aside(&self, app: &SolveApp) -> bool {
        let differs = |doc: &Document| !same_settings(doc, &self.parked_doc);
        differs(&app.session.doc) || app.session.undo.iter().any(|step| Some(step.id) > self.parked_at && differs(&step.doc))
    }
}

/// Whether two states of a design agree on what a person sets on it and drawing a sketch never
/// writes: user parameters, units, materials, looks, per-body choices and saved views.
fn same_settings(a: &Document, b: &Document) -> bool {
    a.params.iter().filter(|p| !p.model).eq(b.params.iter().filter(|p| !p.model))
        && a.text_params == b.text_params
        && a.user_parameter_groups == b.user_parameter_groups
        && a.units == b.units
        && a.metadata == b.metadata
        && a.materials == b.materials
        && a.user_materials == b.user_materials
        && a.appearances == b.appearances
        && a.body_visual_styles == b.body_visual_styles
        && a.edgeless_bodies == b.edgeless_bodies
        && a.triangle_edge_bodies == b.triangle_edge_bodies
        && a.massless_bodies == b.massless_bodies
        && a.body_masses == b.body_masses
        && a.named_views == b.named_views
        && a.home_view == b.home_view
        && a.named_selections == b.named_selections
        && a.saved_sections == b.saved_sections
}

/// The command of a dialog that offers New Sketch and the input its profiles go to. Editing a
/// feature keeps its own sketch.
pub fn profile_input(d: &Dialog) -> Option<(&'static str, usize)> {
    if d.editing.is_some() {
        return None;
    }
    match d.kind {
        Kind::Extrude { .. } => Some(("solid.extrude", 0)),
        _ => None,
    }
}

/// A plane clicked now starts a sketch on it: the profiles input is active and still empty
/// (a plane is not a profile, so the click means nothing else there).
pub fn plane_starts_sketch(d: &Dialog) -> bool {
    profile_input(d).is_some_and(|(_, input)| input == d.active && d.inputs.get(input).is_some_and(|i| i.items.is_empty()))
}

/// The New Sketch button, under the dialog's selection inputs.
pub fn offer_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if profile_input(d).is_none() || app.applying.is_some() {
        return;
    }
    let label = solidcraft_ui_text::tr_label("New Sketch");
    let mut create = false;
    render(host, [Field::action("new_sketch", label, true, &mut create).with_help(tr!("dialog.new_sketch_hint")).target("dialog:new_sketch")]);
    d.new_sketch |= create;
}

/// Put `d` aside and open a sketch: on `plane` when one was clicked, otherwise through Create
/// Sketch's own plane pick. A dialog that offers no New Sketch stays as it is.
pub fn begin(app: &mut SolveApp, d: Dialog, plane: Option<Sel>) {
    let Some((command, input)) = profile_input(&d).filter(|_| app.applying.is_none() && app.session.active_sketch.is_none()) else {
        app.dialog = Some(d);
        return;
    };
    let parked_doc = app.session.doc.clone();
    let parked_at = app.session.undo.iter().map(|step| step.id).max();
    let inline = match app.inline_sketch.take() {
        // Another sketch for the same dialog: Cancel still goes back to before the first.
        Some(inline) => {
            let other_work = inline.changed_from_dialog(app);
            InlineSketch { parked: Some(d), parked_doc, parked_at, told: false, other_work, ..inline }
        }
        None => InlineSketch {
            parked: Some(d),
            command,
            input,
            start_doc: parked_doc.clone(),
            start_undo: crate::undo_merge::UndoMark::of(&app.session.undo),
            checkpoint: app.session.checkpoint(),
            parked_doc,
            parked_at,
            told: false,
            back_at: None,
            other_work: false,
        },
    };
    app.inline_sketch = Some(inline);
    let _ = app.session.execute("select.clear", &json!({}));
    match plane {
        Some(sel) => {
            if let Err(error) = crate::dialogs::start_sketch(app, &sel) {
                resume(app);
                app.set_status(error, true);
            }
        }
        None => app.dialog = Dialog::for_command(app, "sketch.create"),
    }
}

/// Once a frame: bring the waiting dialog back when its sketch is done, and let go of a flow
/// another command took over (what it made stays, as from any sketch).
pub fn tick(app: &mut SolveApp) {
    let Some(inline) = &mut app.inline_sketch else { return };
    if inline.parked.is_none() {
        // Back in the dialog: it ends through `closed`. A dialog replaced by another one ends it too.
        if !app.dialog.as_ref().is_some_and(|d| profile_input(d).is_some()) {
            forget(app);
        }
        return;
    }
    if app.session.active_sketch.is_some() {
        if !std::mem::replace(&mut inline.told, true) {
            let label = solidcraft_engine::find_command(inline.command).map_or("", |c| c.label);
            let label = solidcraft_ui_text::tr_label(label).to_string();
            app.set_status(tr!("dialog.new_sketch_return", command = &label), false);
        }
        return;
    }
    match &app.dialog {
        // Still picking the sketch's plane.
        Some(d) if matches!(d.kind, Kind::Sketch) => {}
        Some(_) => forget(app),
        None => resume(app),
    }
}

/// A Start of the waiting dialog's own command (its ribbon button, shortcut or gesture) while its
/// sketch is open finishes the sketch and goes back to the dialog. True when it did.
pub fn start_hook(app: &mut SolveApp, id: &str) -> bool {
    let waiting = app.inline_sketch.as_ref().is_some_and(|i| i.parked.is_some() && i.command == id);
    if waiting && app.session.active_sketch.is_some() {
        app.finish_sketch();
        return true;
    }
    false
}

/// The dialog closed: applied, the steps since New Sketch become the feature's one undo step;
/// otherwise the design and undo history go back to before it. The plane pick closing while the
/// feature's dialog waits is not the end.
pub fn closed(app: &mut SolveApp, applied: bool) {
    if app.inline_sketch.as_ref().is_none_or(|i| i.parked.is_some()) {
        return;
    }
    let Some(inline) = app.inline_sketch.take() else { return };
    if applied {
        let label = solidcraft_engine::find_command(inline.command).map_or(inline.command, |c| c.label);
        crate::undo_merge::merge_undo(&mut app.session.undo, &inline.start_doc, &inline.start_undo, label);
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": inline.checkpoint, "forget": true}));
    } else if inline.changed_from_dialog(app) {
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": inline.checkpoint, "forget": true}));
        app.set_status(tr!("dialog.new_sketch_kept"), false);
    } else {
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": inline.checkpoint}));
    }
}

/// The waiting dialog again, with the profile of the sketch just made picked when it has only
/// one: with more, nothing is picked, so the user chooses which to use. With no new
/// sketch at all (it was cancelled), the design and history go back to before New Sketch, so
/// nothing of it is left to undo (unless going back would lose other changes).
fn resume(app: &mut SolveApp) {
    let Some(mut inline) = app.inline_sketch.take() else { return };
    let Some(mut d) = inline.parked.take() else { return };
    let is_new = |doc: &Document, id: u64| doc.feature(id).is_none();
    let sketches = |doc: &Arc<Document>| {
        app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. }) && is_new(doc, f.id)).map(|f| f.id).next_back()
    };
    let made = sketches(&inline.parked_doc);
    let no_sketch = sketches(&inline.start_doc).is_none();
    inline.other_work |= inline.settings_changed_aside(app);
    if no_sketch && !inline.other_work {
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": inline.checkpoint}));
        inline.checkpoint = app.session.checkpoint();
    }
    if let Some(sketch) = made {
        let profiles = app.session.world_state().ok().and_then(|st| st.sketch(sketch).map(|ss| ss.profiles.len())).unwrap_or(0);
        if let Some(input) = d.inputs.get_mut(inline.input) {
            input.items = if profiles == 1 { vec![Sel::Profile { sketch, index: 0 }] } else { Vec::new() };
        }
        d.profile_selection_changed = true;
        d.error = None;
        d.refused = None;
    }
    inline.back_at = app.session.undo.iter().map(|step| step.id).max();
    d.active = inline.input;
    d.focus = true;
    app.dialog = Some(d);
    app.inline_sketch = Some(inline);
}

/// Let go of the flow, keeping the design as it is.
pub fn forget(app: &mut SolveApp) {
    if let Some(inline) = app.inline_sketch.take() {
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": inline.checkpoint, "forget": true}));
    }
}
