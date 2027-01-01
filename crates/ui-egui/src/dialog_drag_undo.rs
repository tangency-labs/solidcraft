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
    /// The steps that typing forgot, and the pass it did so in ([`on_list`] gives them back).
    typed_over: Option<(u64, Vec<Values>, Vec<Values>)>,
    /// When the last click ended, of those in a row that began with a click the refused-faces list used
    /// ([`DragUndo::ends_list_double_click`]).
    list_clicks: Option<f64>,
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

    /// This frame ends a double-click begun on the refused-faces list, which goes away while the
    /// preview runs for what the first click picked: the second click picks and presses nothing of
    /// what it lands on, nor does a third. Told by the time from click to click, as egui tells a
    /// double-click, so it holds also where one frame has more than one press or release.
    pub(crate) fn ends_list_double_click(&self, ctx: &egui::Context) -> bool {
        let Some(last) = self.list_clicks else { return false };
        let primary = egui::PointerButton::Primary;
        let delay = ctx.options(|o| o.input_options.max_double_click_delay);
        ctx.input(|i| {
            let again = i.pointer.button_double_clicked(primary) || i.pointer.button_triple_clicked(primary);
            again && (0.0..delay).contains(&(i.time - last))
        })
    }

    /// The press or click under way is no plain click: it forgets nothing.
    fn not_plain(&mut self) {
        self.pressed = None;
        self.dragged = false;
        self.clicked = None;
        self.picked = false;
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
fn settle(d: &mut Dialog) {
    let held = keeps_matches(d);
    let track = &mut d.drag_undo;
    match track.clicked.take() {
        Some(before) if std::mem::take(&mut track.picked) => {
            // A pick of the profiles a form already had changes only which sketches were picked in.
            if before.inputs != d.inputs
                || before.auto != d.auto
                || before.profiles_picked_in != d.profiles_picked_in
                || !crate::dialogs_assembly::same_whole_picks(&before.kind, &d.kind)
            {
                track.keep(before);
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

/// Once a frame, before the canvas handles draw: `pressed` is a primary press this frame, `down`
/// whether the primary button is held, and `dragging` whether a handle was dragged in the
/// previous frame. A press that ends after a drag keeps the values from before it for Undo.
pub(crate) fn track(app: &mut SolveApp, ctx: &egui::Context, pressed: bool, down: bool, dragging: bool) {
    let Some(d) = app.dialog.as_mut() else { return };
    let typed = ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(e, egui::Event::Text(_) | egui::Event::Paste(_))
                || matches!(e, egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. })
        })
    });
    if typed && !keeps_matches(d) {
        let track = &mut d.drag_undo;
        let (pressed, pull) = (track.pressed.take(), track.pull);
        // (the first of several views has them)
        let pass = ctx.cumulative_pass_nr();
        if track.typed_over.as_ref().is_none_or(|(at, ..)| *at != pass) {
            track.typed_over = Some((pass, std::mem::take(&mut track.undo), std::mem::take(&mut track.redo)));
        }
        track.forget();
        // A size arrow still held goes back to where it was pressed, whatever is typed meanwhile
        // (#41195).
        if pull != Pull::None {
            (track.pressed, track.pull) = (pressed, pull);
        }
    }
    if d.drag_undo.ends_list_double_click(ctx) {
        d.drag_undo.clicked = None;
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

/// One of the dialog's own buttons or rows is about to change it at once (Align's Keep match, Flip
/// match, Undo last match, Clear matches, #37728; a refused-faces list's faces put into Keep
/// undrafted): that goes back with Undo as a pick does.
pub(crate) fn before_change(d: &mut Dialog) {
    let values = Values::of(d);
    keep_now(d, values);
}

/// The refused-faces list is pressed in this frame, anywhere in it or on its scroll handle, or one of
/// its rows or buttons is `used`. That is no plain click, and the Space that uses a row is no typing,
/// so the steps before it stay. What it picks is a step of its own ([`before_change`]). The dialog is
/// drawn after the views, so [`track`] has seen this frame's press, click or text already.
pub(crate) fn on_list(d: &mut Dialog, ctx: &egui::Context, used: bool) {
    let track = &mut d.drag_undo;
    track.not_plain();
    if used {
        // (none for the Space key)
        track.list_clicks = ctx.input(|i| i.pointer.primary_clicked().then_some(i.time));
    }
    if let Some((pass, undo, redo)) = track.typed_over.take()
        && pass == ctx.cumulative_pass_nr()
    {
        (track.undo, track.redo) = (undo, redo);
    }
}

/// Once a frame, after the dialog is drawn: whether the clicks in a row begun on its refused-faces list
/// go on, for [`DragUndo::ends_list_double_click`], or another click came between. The click that ends
/// such a double-click is no plain click. The steps that this frame's typing forgot can't come back any
/// more.
pub(crate) fn after_dialog(d: &mut Dialog, ctx: &egui::Context) {
    let again = d.drag_undo.ends_list_double_click(ctx);
    let (now, clicked) = ctx.input(|i| (i.time, i.pointer.any_click()));
    let track = &mut d.drag_undo;
    track.typed_over = None;
    if again {
        track.not_plain();
        track.list_clicks = Some(now);
    } else if clicked && track.list_clicks.is_some_and(|last| last < now) {
        track.list_clicks = None;
    }
}

fn keep_now(d: &mut Dialog, before: Values) {
    d.drag_undo.not_plain();
    d.drag_undo.keep(before);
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
    let Some(d) = app.dialog.as_ref() else { return false };
    let focus = ctx.memory(|memory| memory.focused());
    if focus.is_some() && focus != d.value_focus() {
        return false;
    }
    // Any key: Undo and Redo may be bound to other keys than Z and Y.
    let presses: Vec<crate::keymap::ChordKey> = ctx.input(|i| crate::keymap::chord_keys(i).into_iter().filter(|c| c.pressed).collect());
    for press in presses {
        // In the value box AltGr types (AltGr+Z is `ż` on a Polish keyboard); elsewhere AltGr
        // is Ctrl+Alt on Windows (#23867).
        let mods = if focus.is_some() { press.raw } else { press.modifiers };
        let commands = crate::keymap::commands_for(app, &crate::keymap::key_name(press.key, mods));
        let done = (commands.contains(&"edit.undo") && step(app, true)) || (commands.contains(&"edit.redo") && step(app, false));
        if done {
            ctx.input_mut(|i| i.consume_key(press.raw, press.key));
            return true;
        }
    }
    false
}

/// Put the open dialog's values back to before its last handle drag or pick (`back`), or to after
/// the last one taken back; the Endplate Connector's last sketch edit first. False when there is
/// none, or while the primary button is held.
fn step(app: &mut SolveApp, back: bool) -> bool {
    let Some(d) = app.dialog.as_mut() else { return false };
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
