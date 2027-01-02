//! Undo and Redo of a dialog's handle drags (#22838) and picks (#24385). A drag on a canvas
//! handle (Extrude's distance arrow or taper handle, a hole's depth, a fillet's radius, …) or a
//! click that picks into one of its inputs (Combine's bodies, Move's points, …) changes only the
//! open dialog, not the design. So Ctrl+Z takes back the last drag or pick first, the way it takes
//! back a spline's last point; with none left to take back it undoes the design as before.
//!
//! Only drags and picks made one after another go back: typing, or a click that drags no handle,
//! picks nothing and counts no component whole (As-Built, Rigid Group), forgets them, so Undo never
//! throws away a value typed or chosen after them. While Align keeps matches (Cumulative snap,
//! #37728), or a step goes back or on to one, nothing forgets: each of its buttons is a step of its
//! own, and the dialog shows no other value a step back could throw away, so Undo reaches the design
//! only after the last match.

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::selection::SelInput;
use solidcraft_engine::Sel;

/// At most this many drags and picks of one dialog are kept.
const KEPT: usize = 64;

/// A dialog's values that a handle drag or a pick can change: its kind's fields, the parameters it
/// keeps beside them (a spline fillet's radii and knots), and its picks.
#[derive(Clone, Debug)]
pub(crate) struct Values {
    kind: Kind,
    extra: serde_json::Map<String, serde_json::Value>,
    inputs: Vec<SelInput>,
    active: usize,
    picked_edges: Vec<Sel>,
    chain_applied: bool,
    /// Profiles picked by hand: an edited Extrude on all of a sketch's profiles keeps "all" until
    /// they are, so taking that pick back takes this back too.
    profile_selection_changed: bool,
    /// The sketches whose profiles were picked by hand: a feature's default pick of any other
    /// sketch is kept, so taking a pick back takes this back too (#33362).
    profiles_picked_in: std::collections::BTreeSet<u64>,
    /// Plane, Axis and Point: the tool's picks, which choose the method the window is.
    auto: Option<crate::dialogs::Auto>,
    /// Align's Cumulative snap: the matches kept so far, and the pending pair's flip and axis.
    align_matches: Option<Box<crate::dialogs_align::cumulative::Draft>>,
    /// The parameter a pattern's handle pulled (#41262).
    pulled_parameter: Option<String>,
}

impl Values {
    pub(crate) fn of(d: &Dialog) -> Self {
        Values {
            kind: d.kind.clone(),
            extra: d.extra.clone(),
            inputs: d.inputs.clone(),
            active: d.active,
            picked_edges: d.picked_edges.clone(),
            chain_applied: d.chain_applied,
            profile_selection_changed: d.profile_selection_changed,
            profiles_picked_in: d.profiles_picked_in.clone(),
            auto: d.auto.clone(),
            align_matches: d.align_matches.clone(),
            pulled_parameter: d.pulled_parameter.clone(),
        }
    }

    /// Put these values in the dialog, and give back the ones they replace.
    fn swap(self, d: &mut Dialog) -> Self {
        Values {
            kind: std::mem::replace(&mut d.kind, self.kind),
            extra: std::mem::replace(&mut d.extra, self.extra),
            inputs: std::mem::replace(&mut d.inputs, self.inputs),
            active: std::mem::replace(&mut d.active, self.active),
            picked_edges: std::mem::replace(&mut d.picked_edges, self.picked_edges),
            chain_applied: std::mem::replace(&mut d.chain_applied, self.chain_applied),
            profile_selection_changed: std::mem::replace(&mut d.profile_selection_changed, self.profile_selection_changed),
            profiles_picked_in: std::mem::replace(&mut d.profiles_picked_in, self.profiles_picked_in),
            auto: std::mem::replace(&mut d.auto, self.auto),
            align_matches: std::mem::replace(&mut d.align_matches, self.align_matches),
            pulled_parameter: std::mem::replace(&mut d.pulled_parameter, self.pulled_parameter),
        }
    }
}

/// The pull of a base shape's size arrow (#41195) or a pattern's handle (#41262) under the press
/// that lasts: Esc takes it back and the window stays open, where Esc during another handle's drag
/// closes the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pull {
    #[default]
    None,
    Held,
    /// Esc took it back: the arrow rests until the button comes up.
    TakenBack,
}

/// A dialog's handle drags and picks: its values on the far side of each. UI state only, never
/// saved or sent with a command.
#[derive(Clone, Debug, Default)]
pub(crate) struct DragUndo {
    /// One draft snapshot across all Live previews of an agent edit.
    live: Option<Values>,
    live_committed: bool,
    /// The values when the primary button went down, while that press lasts.
    pressed: Option<Values>,
    /// A handle was dragged since that press.
    dragged: bool,
    /// A size arrow pulled since that press.
    pull: Pull,
    /// The values before a press that ended without a handle drag, until it is known whether the
    /// click picked something (the pick lands later in the frame the button comes up in).
    clicked: Option<Values>,
    /// Something was picked into the dialog since the last press ([`DragUndo::picked`]).
    picked: bool,
    /// One of the dialog's own buttons kept a step ([`keep_now`]) since [`before`]: the click in
    /// the dialog's own window that pressed it is no second step.
    stepped: bool,
    undo: Vec<Values>,
    redo: Vec<Values>,
}

impl DragUndo {
    pub(crate) fn intent(&mut self, before: Values, phase: Option<crate::ui_intent::Phase>, previewing: bool) {
        use crate::ui_intent::Phase;
        match phase {
            Some(Phase::Live) => {
                self.live.get_or_insert(before);
                return;
            }
            Some(Phase::Commit) => {
                self.live.get_or_insert(before);
                self.live_committed = true;
            }
            Some(Phase::Cancel) => {}
            None => return,
        }
        // Overlapping previews share a draft. Record its undo step once every
        // preview has committed or restored its own field.
        if !previewing {
            let committed = std::mem::take(&mut self.live_committed);
            if let Some(original) = self.live.take()
                && committed
            {
                self.keep(original);
            }
        }
    }
    /// Forget every drag and pick, the one under a press that still lasts too.
    fn forget(&mut self) {
        self.live = None;
        self.live_committed = false;
        self.undo.clear();
        self.redo.clear();
        self.pressed = None;
        self.dragged = false;
        self.pull = Pull::None;
        self.clicked = None;
        self.picked = false;
    }

    /// A size arrow is being pulled: Esc takes the pull back ([`cancel_pull`]).
    pub(crate) fn pulls(&mut self) {
        if self.pressed.is_some() {
            self.pull = Pull::Held;
        }
    }

    /// A size arrow is held after a pull, or rests after Esc took that back.
    pub(crate) fn pulled(&self) -> bool {
        self.pull != Pull::None
    }

    /// Esc took back the pull under the press that still lasts: no arrow moves until it ends.
    pub(crate) fn rests(&self) -> bool {
        self.pull == Pull::TakenBack
    }

    /// Something is picked into the dialog's inputs (a click in the view, the Browser or the
    /// History, or a box), or a Browser row starts or stops counting a component whole: the click
    /// it ends goes back with Undo.
    pub(crate) fn picked(&mut self) {
        self.picked = true;
    }

    fn keep(&mut self, before: Values) {
        if self.undo.len() == KEPT {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
    }
}

/// Align keeps matches, or did before Clear matches, Undo last match or an Undo: what else is
/// clicked or pressed does not forget the steps to them.
fn keeps_matches(d: &Dialog) -> bool {
    let Some(now) = d.align_matches.as_deref() else { return false };
    let steps = d.drag_undo.undo.iter().chain(&d.drag_undo.redo);
    !now.is_empty() || steps.filter_map(|step| step.align_matches.as_deref()).any(|matches| !matches.is_empty())
}

/// Decide what the last click without a handle drag was: one that picked something, or changed
/// which components count whole, goes back with Undo; one that did neither (a choice in the dialog,
/// a click on empty space) forgets the drags and picks. A pick outside any click forgets them too, as the values before it are not known.
pub(crate) fn settle(d: &mut Dialog) {
    let held = keeps_matches(d);
    let track = &mut d.drag_undo;
    match track.clicked.take() {
        Some(before) if std::mem::take(&mut track.picked) => {
            if changed_by_pick(&before, d) {
                d.drag_undo.keep(before);
            }
        }
        // A pick taken out in the dialog goes back too; a click on empty space changed nothing.
        Some(before) if held => {
            if before.inputs != d.inputs {
                track.keep(before);
            }
        }
        Some(_) => track.forget(),
        None if track.picked && track.pressed.is_none() && !held => track.forget(),
        None => {}
    }
}

/// Whether a pick changed `d` from `before`. A pick of the profiles a form already had changes only
/// which sketches were picked in.
fn changed_by_pick(before: &Values, d: &Dialog) -> bool {
    before.inputs != d.inputs
        || before.auto != d.auto
        || before.profiles_picked_in != d.profiles_picked_in
        || !crate::dialogs_assembly::same_whole_picks(&before.kind, &d.kind)
}

/// The dialog's values before a click in its own window, for [`picked_in_window`].
pub(crate) struct Before(Values);

pub(crate) fn before(d: &mut Dialog) -> Before {
    d.drag_undo.stepped = false;
    Before(Values::of(d))
}

/// A pick made by a click in the dialog's own window (Apply to N or Remove from N in a detached
/// Endplate Connector, #34244 review): the window's presses reach no tracker, so the values from
/// before the click go back with Undo as one step, as a docked click that picked does. While Align
/// keeps matches, a pick taken out by the click goes back too, as in [`settle`]. True when the
/// click picked, took a pick out or pressed one of the dialog's own step buttons.
pub(crate) fn picked_in_window(d: &mut Dialog, before: Before) -> bool {
    let Before(before) = before;
    if !std::mem::take(&mut d.drag_undo.picked) {
        if d.drag_undo.stepped {
            return true;
        }
        let taken_out = keeps_matches(d) && before.inputs != d.inputs;
        if taken_out {
            d.drag_undo.keep(before);
        }
        return taken_out;
    }
    if changed_by_pick(&before, d) {
        d.drag_undo.keep(before);
    }
    true
}

/// Whether text was typed, pasted, cut or deleted in `ctx`'s window this frame: a value typed
/// after a drag is kept, so the drags before it are forgotten.
pub(crate) fn typed(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(e, egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut)
                || matches!(e, egui::Event::Ime(egui::ImeEvent::Commit(text)) if !text.is_empty())
                || matches!(e, egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. })
        })
    })
}

/// The click under way was no edit of the form (the docked header's Pop Out Dialog, which only
/// moves the form to its own window): it is dropped unsettled, so the drags and picks before it
/// stay on the Undo stack (#34244 review).
pub(crate) fn drop_click(d: &mut Dialog) {
    let track = &mut d.drag_undo;
    track.clicked = None;
    track.picked = false;
}

/// Forgets the dialog's handle drags and picks, as typing does ([`typed`]), unless Align keeps
/// matches. A size arrow still held goes back to where it was pressed, whatever is typed meanwhile,
/// in either window (#41195).
pub(crate) fn forget(d: &mut Dialog) {
    if keeps_matches(d) {
        return;
    }
    let track = &mut d.drag_undo;
    let (pressed, pull) = (track.pressed.take(), track.pull);
    track.forget();
    if pull != Pull::None {
        (track.pressed, track.pull) = (pressed, pull);
    }
}

/// Once a frame, before the canvas handles draw: `pressed` is a primary press this frame, `down`
/// whether the primary button is held, and `dragging` whether a handle was dragged in the
/// previous frame. A press that ends after a drag keeps the values from before it for Undo.
pub(crate) fn track(app: &mut SolveApp, ctx: &egui::Context, pressed: bool, down: bool, dragging: bool) {
    let Some(d) = app.dialog.as_mut() else { return };
    if typed(ctx) {
        forget(d);
    }
    settle(d);
    if pressed {
        let before = Values::of(d);
        let track = &mut d.drag_undo;
        track.pressed = Some(before);
        track.dragged = false;
        track.pull = Pull::None;
        track.picked = false;
        return;
    }
    let track = &mut d.drag_undo;
    track.dragged |= dragging;
    if !down {
        track.pull = Pull::None;
    }
    if down || dragging {
        return;
    }
    let Some(before) = track.pressed.take() else { return };
    if std::mem::take(&mut track.dragged) {
        track.keep(before);
    } else {
        track.clicked = Some(before);
    }
}

/// A handle's own action that changed the dialog's parameters at once (Reset or Add Connector
/// in a loft handle's menu, #16528): it goes back with Undo as a drag does. `before` is the
/// dialog's `extra` as it was. The press or click that chose it is not also a plain click, so it
/// does not forget the drags before it.
pub(crate) fn record(d: &mut Dialog, before: serde_json::Map<String, serde_json::Value>) {
    let mut values = Values::of(d);
    values.extra = before;
    keep_now(d, values);
}

/// One of the dialog's own buttons is about to change it at once (Align's Keep match, Flip match,
/// Undo last match, Clear matches, #37728): that goes back with Undo as a pick does.
pub(crate) fn before_change(d: &mut Dialog) {
    let values = Values::of(d);
    keep_now(d, values);
}

fn keep_now(d: &mut Dialog, before: Values) {
    let track = &mut d.drag_undo;
    track.pressed = None;
    track.dragged = false;
    track.clicked = None;
    track.picked = false;
    track.stepped = true;
    track.keep(before);
}

/// Esc while a size arrow is pulled: the dialog's values from before the press come back, with no
/// step for Undo, and the arrow rests until the button comes up. False when none is pulled. While
/// it rests Esc does nothing more: egui may lay out the frame of the press twice, and the second
/// time must not close the window.
pub(crate) fn cancel_pull(d: &mut Dialog) -> bool {
    let track = &mut d.drag_undo;
    match track.pull {
        Pull::None => return false,
        Pull::TakenBack => return true,
        Pull::Held => {}
    }
    let Some(before) = track.pressed.take() else { return false };
    track.pull = Pull::TakenBack;
    track.dragged = false;
    before.swap(d);
    true
}

/// The last drag went back by itself (a loft handle dropped where the loft is refused, #16528):
/// the dialog is as it was before it, so its Undo step goes too, and Undo takes back the drag
/// before it.
pub(crate) fn taken_back(d: &mut Dialog) {
    d.drag_undo.undo.pop();
}

/// Undo's or Redo's key, pressed while a dialog is open and the keyboard is free or in that
/// dialog's value box: the last handle drag or pick goes back (or again), and the key is used up,
/// so the design's history and the value box's own text undo are left alone. False when nothing
/// went back or again: the key then works as before.
pub(crate) fn keys(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let Some(value_focus) = app.dialog.as_ref().map(Dialog::value_focus) else { return false };
    let stepped = pressed(ctx, value_focus, |key| {
        let commands = crate::keymap::commands_for(app, key);
        let mut done = |back| app.dialog.as_mut().is_some_and(|d| step(d, back));
        if commands.contains(&"edit.undo") && done(true) {
            Some(true)
        } else if commands.contains(&"edit.redo") && done(false) {
            Some(false)
        } else {
            None
        }
    });
    stepped.is_some()
}

/// The first chord pressed in `ctx`'s window that `step_of` takes (by its key name), consumed so
/// no field sees it: only while nothing has the keyboard or the dialog's value field
/// (`value_focus`) has it. Both windows of a dialog read their Undo and Redo through it (#12266).
pub(crate) fn pressed(ctx: &egui::Context, value_focus: Option<egui::Id>, mut step_of: impl FnMut(&str) -> Option<bool>) -> Option<bool> {
    let focus = ctx.memory(|memory| memory.focused());
    if focus.is_some() && focus != value_focus {
        return None;
    }
    // Any key: Undo and Redo may be bound to other keys than Z and Y.
    let presses: Vec<crate::keymap::ChordKey> = ctx.input(|i| crate::keymap::chord_keys(i).into_iter().filter(|c| c.pressed).collect());
    presses.into_iter().find_map(|press| {
        // In the value box AltGr types (AltGr+Z is `ż` on a Polish keyboard); elsewhere AltGr
        // is Ctrl+Alt on Windows (#23867).
        let mods = if focus.is_some() { press.raw } else { press.modifiers };
        let back = step_of(&crate::keymap::key_name(press.key, mods))?;
        ctx.input_mut(|i| i.consume_key(press.raw, press.key));
        Some(back)
    })
}

/// [`keys`] for the Undo or Redo button and menu item: true when the open dialog had a handle
/// drag or pick to take back (`back`) or to bring back, and did so, so the design is left alone.
/// The click on the button is not a plain click in the dialog: it forgets nothing.
pub(crate) fn button(app: &mut SolveApp, back: bool) -> bool {
    let Some(d) = app.dialog.as_mut() else { return false };
    let track = &mut d.drag_undo;
    if !track.dragged && !track.picked {
        track.pressed = None;
        track.clicked = None;
    }
    step(d, back)
}

/// Whether [`button`] has something to take back (`back`) or to bring back, for the button to be
/// offered where the design has no step of its own.
pub(crate) fn offers(app: &SolveApp, back: bool) -> bool {
    app.dialog.as_ref().is_some_and(|d| {
        matches!(&d.kind, Kind::EndPlate(k) if crate::end_plate_canvas::offers(k, back))
            || !if back { &d.drag_undo.undo } else { &d.drag_undo.redo }.is_empty()
    })
}

/// Whether something else holds the app's input, so a dialog's own window steps nothing and runs
/// no command: an issue report being reviewed, a file being picked or opened while the design waits for it, the app bar being customised, a
/// modal card, or Keyboard Shortcuts waiting for a key, which the main window's shortcuts also leave alone
/// (#34244 review).
pub(crate) fn input_held_elsewhere(app: &SolveApp) -> bool {
    app.issue_report.draft.is_some()
        || app.file_picker_busy()
        || app.file_load_holds()
        || app.toolbar_custom.app_bar_customizing
        || crate::ui_kit::input_blocked()
        || crate::keymap::capturing(app)
}

/// The keys that would step `d` back or forward now, for its own window, which reads its keyboard
/// without the app ([`crate::dialog_window::show`]): a direction with nothing to step has none,
/// so its keys still reach the window's fields.
pub(crate) fn chords(app: &SolveApp, d: &Dialog) -> crate::dialog_window::Chords {
    let track = &d.drag_undo;
    let sketch = |back| matches!(&d.kind, Kind::EndPlate(k) if crate::end_plate_canvas::offers(k, back));
    let free = track.pressed.is_none();
    let back = sketch(true) || (free && (!track.undo.is_empty() || track.clicked.is_some()));
    let forward = sketch(false) || (free && !track.redo.is_empty());
    let keys = |on: bool, id: &str| if on { crate::keymap::keys(app, id) } else { Vec::new() };
    let commands = ["ui.dialog_ok", "ui.dialog_apply", "ui.dialog_pop_out"].into_iter().flat_map(|id| crate::keymap::keys(app, id)).collect();
    let confirm = ["ui.dialog_ok", "ui.dialog_apply"].into_iter().flat_map(|id| crate::keymap::keys(app, id)).collect();
    let blocked = input_held_elsewhere(app);
    // A click released in the window may pick in the same batch as an Undo (Apply to N): the
    // pick is recorded before the step, so the window takes Undo then even with no step yet.
    // Only the Endplate Connector picks from its own window; in any other dialog such a release
    // picks nothing, and its Undo stays a field's text undo (#34244 review).
    let undo_after_click = keys(free && matches!(d.kind, Kind::EndPlate(_)), "edit.undo");
    crate::dialog_window::Chords {
        undo: keys(back, "edit.undo"),
        redo: keys(forward, "edit.redo"),
        undo_after_click,
        value_focus: d.value_focus(),
        commands,
        confirm,
        blocked,
        once: app.preferences.shortcut_again_ends_tool,
        first: crate::keymap::waiting_first(app).map(str::to_owned),
        pairs: crate::keymap::two_keys_from(app, &crate::dialog_window::COMMANDS),
        box_left: crate::save_typed::box_left(app),
        value_out: Default::default(),
    }
}

/// Put the dialog's values back to before its last handle drag or pick (`back`), or to after
/// the last one taken back; the Endplate Connector's last sketch edit first. False when there is
/// none, or while the primary button is held.
pub(crate) fn step(d: &mut Dialog, back: bool) -> bool {
    // The Endplate Connector's sketch keeps its own edits (`end_plate_canvas`), taken back first.
    if let Kind::EndPlate(k) = &mut d.kind
        && crate::end_plate_canvas::step(k, back)
    {
        return true;
    }
    settle(d);
    let track = &mut d.drag_undo;
    if track.pressed.is_some() {
        return false;
    }
    let from = if back { &mut track.undo } else { &mut track.redo };
    let Some(values) = from.pop() else { return false };
    let mut now = values.swap(d);
    // (a weld's ghost bead and the answers to its running work are not in the values: every clone shares them)
    if let (Kind::Weld(was), Kind::Weld(state)) = (&mut now.kind, &mut d.kind) {
        crate::dialogs_weld::values_back(was, state);
    }
    let track = &mut d.drag_undo;
    if back { &mut track.redo } else { &mut track.undo }.push(now);
    true
}
