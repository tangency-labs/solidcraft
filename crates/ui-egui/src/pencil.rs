//! Pen selection and Pencil mode finger input.
//!
//! A bare pen stroke also opens a sketch on its picked planar face or visible plane, without
//! the preference. Movement follows egui's click decision; short taps keep selection.
//!
//! Regardless of Pencil mode:
//! - a pen tap adds an item to the selection or takes it out, and a pen tap on empty space
//!   clears the selection (`viewport::show`, `pen_select`);
//! - with the Line tool's chain open, a pen tap where nothing snaps ends the chain and keeps
//!   what is drawn ([`tap_ends_chain`]); a tap on a point still draws to it;
//! - a pen double-tap selects the whole body, or the whole sketch, of the item under it
//!   ([`whole`]);
//!
//! With Pencil mode on:
//! - a short, still finger tap in the open view clicks on lift ([`filter`]). Tablet layout uses
//!   the common viewport picker with a larger edge target; other layouts replay a click. A
//!   finger on a panel, a window, or a button over the view still clicks as usual;
//! - a finger double-tap on a planar face selects the face and starts a sketch on it, and one on
//!   a curved face selects it and zooms to it ([`finger_double_tap`]);
//! - a palm, one touch resting on the screen while the pen tip is down, neither clicks nor moves the view
//!   until it lifts; a second touch landing beside it makes both fingers of one gesture, which
//!   still pans and zooms the view while the pen is down (`palm`).
//!
//! The platform says what a contact is: the raw pointer stream (`input_sources`,
//! docs/input-sources.md) keeps each event's source, and [`PlatformTaps`] is worked out from it.
//! eframe runs a frame on `pointerdown`, before the browser's touch events arrive, so a finger is
//! known from `finger_down` in that frame and from its touch events after it.

use egui::{Event, PointerButton, Pos2, RawInput, TouchPhase};
use serde_json::json;

use crate::SolveApp;
use crate::viewport::{Hit, Proj};
use solidcraft_engine::Sel;

#[derive(Clone, Default)]
struct InteractionHistory {
    current: Option<&'static str>,
    previous: Option<&'static str>,
    eraser_return: Option<&'static str>,
}

impl InteractionHistory {
    fn observe(&mut self, current: Option<&'static str>) {
        if self.current != current {
            if self.current.is_some() {
                self.previous = self.current;
            }
            self.current = current;
        }
    }
}

/// Native Pencil barrel shortcuts use the same tool lifecycle as toolbar actions. History is
/// local to this egui context/window, never a global tool or a synthetic screen double click.
pub(crate) fn handle_interactions(app: &mut SolveApp, ctx: &egui::Context, input: &crate::input_sources::PointerFrame) {
    use crate::input_sources::{PenAction, Phase};
    let id = egui::Id::unique("native-pencil-tool-history");
    let mut history = ctx.data_mut(|data| data.get_temp::<InteractionHistory>(id).unwrap_or_default());
    history.observe(app.tool.as_ref().map(|tool| tool.cmd));
    let busy = input.lost
        || !input.native_touch_pointer
        || !app.pointers.contacts().is_empty()
        || input.events.iter().any(|event| event.phase == Phase::Down)
        || app.dialog.is_some()
        || app.file_picker.is_some()
        || crate::dim_view::editing()
        || ctx.text_edit_focused()
        || ctx.memory(|memory| memory.top_modal_layer().is_some())
        || app.tool.as_ref().is_some_and(|tool| !tool.pts.is_empty() || !tool.picks.is_empty() || !tool.point_picks.is_empty());
    if !busy {
        for action in input.pen_actions.iter().take(crate::input_sources::MAX_PEN_ACTIONS) {
            match action {
                PenAction::ToolPalette => {
                    // CAD has command/tool choices instead of an ink colour palette.
                    app.start("ui.palette");
                    break;
                }
                PenAction::PreviousTool => {
                    if let Some(previous) = history.previous {
                        app.start(previous);
                    }
                }
                PenAction::ToggleEraser if crate::brush_3d::active(app) => {
                    let mode = if crate::brush_3d::erasing(app) { crate::brush_3d::Mode::Draw } else { crate::brush_3d::Mode::Erase };
                    crate::brush_3d::select_mode(app, mode);
                }
                PenAction::ToggleEraser if app.session.active_sketch.is_some() => {
                    if app.tool.as_ref().is_some_and(|tool| tool.cmd == "sketch.trim") {
                        if let Some(previous) = history.eraser_return.take() {
                            app.start(previous);
                        } else {
                            crate::tools::finish(app);
                        }
                    } else {
                        history.eraser_return = app.tool.as_ref().map(|tool| tool.cmd);
                        app.start("sketch.trim");
                    }
                }
                PenAction::ToggleEraser => {}
            }
            history.observe(app.tool.as_ref().map(|tool| tool.cmd));
        }
    }
    ctx.data_mut(|data| data.insert_temp(id, history));
}

/// The longest touch that still counts as a tap, in seconds.
const TAP_TIME: f64 = 0.4;
/// The farthest a finger may move and still tap, in points.
const TAP_SLOP: f32 = crate::navigation::TOUCH_DRAG_SLOP;
/// The longest gap between the two taps of a double-tap, in seconds.
const DOUBLE_TAP_TIME: f64 = 0.4;
/// The farthest apart the two taps of a double-tap may be, in points.
const DOUBLE_TAP_SLOP: f32 = 24.0;
/// A finger reported down whose touch events never come stops holding presses back after this
/// long, in seconds.
const ORPHAN_TIME: f64 = 1.0;
/// The most fingers followed at once.
const MAX_CONTACTS: usize = 16;
/// The most pen touches followed at once.
const MAX_PENS: usize = 16;
/// How far a pen tip's lift may be from the release egui sees and still be the pen's, in points.
/// Safari reports an Apple Pencil's lift twice, as `pointerup` and as `touchend`, a few points
/// apart (3.2 points on an iPad), and eframe makes a release of each, often in one frame.
pub const PEN_RELEASE_SLOP: f32 = 12.0;

/// Whether the release at `at` is the pen tip's lifted at `pen`.
pub(crate) fn is_pen_release(pen: Option<Pos2>, at: Pos2) -> bool {
    pen.is_some_and(|pen| pen.is_finite() && at.is_finite() && pen.distance(at) <= PEN_RELEASE_SLOP)
}

/// The first pen turns touchscreen navigation on, so fingers move the view on a device with a pen,
/// until the user has set it themselves. `seen` is the setting as the last frame left it: a change
/// since then is the user's, and from then on their choice stays.
pub(crate) fn pen_turns_on_touch(prefs: &mut crate::prefs::Prefs, seen: &mut Option<bool>, input: &crate::input_sources::PointerFrame) {
    if seen.is_some_and(|s| s != prefs.touchscreen_navigation) {
        prefs.touchscreen_navigation_set_by_user = true;
    }
    let pen_here =
        input.events.iter().any(|e| e.is_pen() && !matches!(e.phase, crate::input_sources::Phase::Leave | crate::input_sources::Phase::Cancel));
    if pen_here && !prefs.touchscreen_navigation && !prefs.touchscreen_navigation_set_by_user {
        prefs.touchscreen_navigation = true;
    }
    *seen = Some(prefs.touchscreen_navigation);
}

/// What the platform knows about this frame's contacts and egui doesn't.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlatformTaps {
    /// Where a pen tip was pressed in this frame.
    pub pen_press: Option<Pos2>,
    /// Where a pen tip was lifted: the primary release at this point is a pen tap.
    pub pen_release: Option<Pos2>,
    /// Where a finger went down on the app's canvas since the last frame.
    pub finger_down: Option<Pos2>,
    /// A pen tip is on the screen now.
    pub pen_down: bool,
    /// Touches belonging to a pen: named by the platform or matched to a pen contact.
    /// Some platforms send touch events as well as pen pointer events, and eframe hands them
    /// on as egui touches.
    pub stylus: Vec<egui::TouchId>,
    /// Every contact was lost (the window lost the focus): none of them will be heard lifted.
    pub lost: bool,
}

/// One finger on the screen.
#[derive(Clone, Copy, Debug)]
struct Contact {
    device: egui::TouchDeviceId,
    id: egui::TouchId,
    start: Pos2,
    starts_in_view: bool,
    at: Pos2,
    since: f64,
    moved: bool,
}

/// The fingers on the view while Pencil mode is on.
#[derive(Debug, Default)]
pub(crate) struct Fingers {
    /// A finger that went down in the open view is still down: primary presses are held back.
    holding: bool,
    /// When `holding` began, for a finger whose touch events never come.
    held_since: f64,
    contacts: Vec<Contact>,
    /// More than one finger was down during this touch: it is a gesture, not a tap.
    several: bool,
    /// This contact started with a tablet sketch tool. After cancellation it stays blocked
    /// until all fingers lift, rather than turning the remaining finger into a new stroke.
    tool_touch: bool,
    /// The tool before this finger's uncommitted gesture, for cancellation or a second finger.
    tool_before: Option<Box<crate::tools::Tool>>,
    /// The last finger tap in the view: where and when it ended.
    last_tap: Option<(Pos2, f64)>,
    /// A finger double-tap in the view, for the viewport to act on.
    pub(crate) double_tap: Option<Pos2>,
    /// A short, solitary tablet touch, consumed once by the shared viewport picker.
    pub(crate) tap: Option<Pos2>,
    /// A stationary tablet finger hold, consumed once by the existing viewport menu.
    pub(crate) context_menu: Option<Pos2>,
    /// Arm the hold timer during the UI pass; begin_pass clears requests from the raw hook.
    pub(crate) menu_after: Option<std::time::Duration>,
    /// The hold already opened a menu: its remaining motion and lift belong to that menu.
    menu_held: bool,
    /// Touches that are a pen's, not a finger's: they are left out of the frame.
    pens: Vec<egui::TouchId>,
    /// Palms: a single touch that landed while the pen tip was down, with where it is and
    /// whether it landed in the open view. It neither clicks nor moves the view until it lifts
    /// ([`filter`]).
    palms: Vec<(egui::TouchDeviceId, egui::TouchId, Pos2, bool)>,
    /// Touches that landed while the pen was down but with another finger: a gesture, not a palm.
    promoted: Vec<egui::TouchId>,
    /// This frame's touches that are palms, for navigation to leave alone.
    pub(crate) ignore_now: Vec<(egui::TouchDeviceId, egui::TouchId)>,
    /// Palms that became fingers this frame (a second finger landed), with where each is now:
    /// navigation starts them there.
    pub(crate) promote_now: Vec<(egui::TouchDeviceId, egui::TouchId, Pos2)>,
}

/// A pen tip held still off the open view opens the pressed row's menu, as a finger's hold does.
/// egui's long touch only counts a hold with touch events, and a pen reaches egui as a mouse. Once
/// the hold outlasts a click, the tip's press ends there and a right-click takes its place, so
/// the row opens its usual menu; the tip's lift is then dropped. In the view a hold is Select Other.
pub(crate) fn pen_hold_menu(app: &mut SolveApp, ctx: &egui::Context, raw: &mut RawInput) {
    let release = |e: &Event| matches!(e, Event::PointerButton { button: PointerButton::Primary, pressed: false, .. });
    if app.pointers.hold_menu {
        // A new press owns its release, even when both arrive in this frame.
        if raw.events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })) {
            app.pointers.hold_menu = false;
            return;
        }
        let before = raw.events.len();
        raw.events.retain(|e| !release(e));
        app.pointers.hold_menu = raw.events.len() == before;
        return;
    }
    let pen_off_view = app.pointers.contacts().iter().any(|c| c.source == crate::input_sources::Source::Pen && !in_view(app, ctx, c.start));
    if !pen_off_view || raw.events.iter().any(|e| matches!(e, Event::PointerButton { .. })) {
        return;
    }
    let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    // The press as egui saw it last frame: still down, still a click, and when and where it began.
    // Touches mean the platform hands egui the pen as a touch, and egui's own long touch has it.
    let (still, since, origin) = ctx.input(|i| {
        let p = &i.pointer;
        (p.primary_down() && p.could_any_button_be_click() && !i.any_touches(), p.press_start_time(), p.press_origin())
    });
    let (limit, slop) = ctx.options(|o| {
        // The native/web Pencil pointer disables egui's touch-hold timer to reject palms.
        // Its own deliberate row hold must retain the user's original click deadline.
        (app.click_options_before_pen.map_or(o.input_options.max_click_duration, |(_, duration)| duration), o.input_options.max_click_dist)
    });
    let (Some(since), Some(at)) = (since, origin) else { return };
    let moved = raw.events.iter().any(|e| match e {
        Event::PointerMoved(p) => {
            solidcraft_kernel::points::point_distance([f64::from(p.x), f64::from(p.y), 0.0], [f64::from(at.x), f64::from(at.y), 0.0])
                .map_or(true, |distance| distance.value > f64::from(slop))
        }
        _ => false,
    });
    if !still || moved {
        return;
    }
    if now - since <= limit {
        ctx.request_repaint_after(std::time::Duration::try_from_secs_f64(limit - (now - since) + 0.01).unwrap_or_default());
        return;
    }
    let button = |button, pressed| Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE };
    raw.events.extend([button(PointerButton::Primary, false), button(PointerButton::Secondary, true), button(PointerButton::Secondary, false)]);
    app.pointers.hold_menu = true;
}

/// Whether `p` is on the open view: inside it, not under a panel or a window over it, and not on
/// the view's axes or navigation bar.
fn in_view(app: &SolveApp, ctx: &egui::Context, p: Pos2) -> bool {
    let Some(rect) = app.viewport.rect else { return false };
    p.is_finite()
        && crate::toolbar::design_shown(app)
        && rect.contains(p)
        && !crate::shell::covered(app, p)
        && !app.viewport.axes.is_some_and(|axes| axes.contains(p))
        // The navigation row paints in the canvas layer, so layer hit-testing alone cannot
        // protect its buttons from becoming camera gestures or tablet selection taps.
        && !app.viewport.layout.as_ref().is_some_and(|layout| layout.viewport == rect && layout.navigation.contains(p))
        && app.viewport.layer.is_some_and(|layer| ctx.layer_id_at(p).is_none_or(|at| at == layer))
}

/// A tablet sketch tool takes a single finger even when the header is in Pencil mode.
pub(crate) fn finger_uses_tool(app: &SolveApp) -> bool {
    app.preferences.tablet_layout && app.session.active_sketch.is_some() && app.tool.is_some() && app.dialog.is_none()
}

fn begin_view_touch(app: &mut SolveApp, now: f64, pen_down: bool) {
    if !app.viewport.fingers.holding {
        let tool_before =
            (!pen_down && app.viewport.fingers.contacts.is_empty() && finger_uses_tool(app)).then(|| app.tool.clone().map(Box::new)).flatten();
        let fingers = &mut app.viewport.fingers;
        fingers.held_since = now;
        fingers.tool_touch = tool_before.is_some();
        fingers.tool_before = tool_before;
        fingers.menu_held = false;
    }
    app.viewport.fingers.holding = true;
}

/// Discard only the pending finger gesture, keeping points placed before it. In particular,
/// clearing egui's press alone would make `draw_drag` commit when it sees the button is up.
fn cancel_tool_touch(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(before) = app.viewport.fingers.tool_before.take() else { return };
    crate::sketch_tools::cancel_trim_drag(app);
    if app.tool.as_ref().is_some_and(|tool| tool.cmd == before.cmd) {
        app.tool = Some(*before);
    }
    app.viewport.draw_drag = None;
    app.viewport.draw_drag_handled = false;
    app.viewport.tool_click = false;
    app.held_click.clear();
    app.held_pen_release = None;
    ctx.input_mut(|input| input.pointer = Default::default());
    ctx.stop_dragging();
}

/// Before the frame: while a finger that went down in the open view is down, take the primary
/// presses and releases the browser makes for it out of the frame. On lift, a short, still tap
/// becomes a click; finger double-taps are also noted.
/// A pen's touches (Safari's for an Apple Pencil) are not a finger's: they leave the frame, so
/// neither this nor touchscreen navigation takes the pen for a finger, and its presses stay.
/// Pen touches leave the frame with Pencil mode off too; fingers keep their usual behavior.
pub(crate) fn filter(app: &mut SolveApp, ctx: &egui::Context, raw: &mut RawInput, taps: &PlatformTaps) {
    let finger_down = taps.finger_down;
    let pencil = app.preferences.pencil_mode;
    let tablet = app.preferences.tablet_layout;
    let tap_slop = if tablet { crate::navigation::TOUCH_DRAG_SLOP } else { TAP_SLOP };
    if !pencil && !tablet {
        cancel_tool_touch(app, ctx);
        let pens = std::mem::take(&mut app.viewport.fingers.pens);
        app.viewport.fingers = Fingers { pens, ..Default::default() };
    }
    if !pencil {
        app.viewport.fingers.palms.clear();
        app.viewport.fingers.promoted.clear();
    }
    let now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
    app.viewport.fingers.ignore_now.clear();
    app.viewport.fingers.promote_now.clear();
    app.viewport.fingers.tap = None;
    app.viewport.fingers.context_menu = None;
    app.viewport.fingers.menu_after = None;
    if app.viewport.fingers.menu_held {
        let fingers = &mut app.viewport.fingers;
        fingers.ignore_now.extend(fingers.contacts.iter().map(|contact| (contact.device, contact.id)));
    }
    if taps.lost {
        // Their lifts won't come. Ordinary fingers and navigation ownership must be cleared too.
        cancel_tool_touch(app, ctx);
        app.viewport.fingers = Fingers::default();
        app.viewport.touch = Default::default();
        ctx.input_mut(|input| input.pointer = Default::default());
        ctx.stop_dragging();
        raw.events.retain(|event| !matches!(event, Event::Touch { .. } | Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone));
        return;
    }
    if (pencil || tablet)
        && let Some(p) = finger_down
        && in_view(app, ctx, p)
    {
        begin_view_touch(app, now, taps.pen_down);
    }
    if taps.pen_down {
        // The native adapter preserves a fresh Pencil press. End the old finger ownership
        // first so that press cannot inherit the finger's drag origin or pending shape.
        cancel_tool_touch(app, ctx);
        let prior = &app.viewport.fingers;
        let palm =
            prior.contacts.first().copied().filter(|_| pencil && prior.contacts.len() == 1 && prior.palms.is_empty() && prior.promoted.is_empty());
        let landed_in_view = palm.is_some_and(|contact| in_view(app, ctx, contact.start));
        let fingers = &mut app.viewport.fingers;
        fingers.last_tap = None;
        fingers.tap = None;
        fingers.double_tap = None;
        fingers.several = true;
        // A finger already resting on the screen must not orbit the view when the Pencil lands.
        if let Some(contact) = palm {
            fingers.contacts.clear();
            fingers.palms.push((contact.device, contact.id, contact.at, landed_in_view));
        }
    }
    app.viewport.fingers.ignore_now.extend(app.viewport.fingers.palms.iter().map(|(device, id, ..)| (*device, *id)));
    let touches: Vec<_> = raw
        .events
        .iter()
        .enumerate()
        .filter_map(|(index, e)| match e {
            Event::Touch { device_id, id, phase, pos, .. } => Some((index, *device_id, *id, *phase, *pos)),
            _ => None,
        })
        .collect();
    let modifiers = raw
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::ModifiersChanged(modifiers) | Event::PointerButton { modifiers, .. } => Some(*modifiers),
            _ => None,
        })
        .unwrap_or_else(|| ctx.input(|i| i.modifiers));
    let mut pen_touches = Vec::new();
    let mut cancelled_finger = false;
    let mut clicks = Vec::new();
    for (index, device, id, phase, pos) in touches {
        let fingers = &mut app.viewport.fingers;
        let pen = taps.stylus.contains(&id) || (phase != TouchPhase::Start && fingers.pens.contains(&id));
        if phase == TouchPhase::Start {
            // A start is a new contact, even when the platform reuses an old pen touch id.
            fingers.pens.retain(|p| *p != id);
        }
        if pen {
            match phase {
                TouchPhase::Start | TouchPhase::Move if !taps.lost && fingers.pens.len() < MAX_PENS && !fingers.pens.contains(&id) => {
                    fingers.pens.push(id)
                }
                TouchPhase::End | TouchPhase::Cancel => fingers.pens.retain(|p| *p != id),
                _ => {}
            }
            pen_touches.push(index);
            continue;
        }
        if !pencil && !tablet {
            continue;
        }
        let starts_in_view = phase == TouchPhase::Start && in_view(app, ctx, pos);
        let ends_in_view = phase == TouchPhase::End && in_view(app, ctx, pos);
        if pencil && palm(&mut app.viewport.fingers, device, id, phase, pos, taps.pen_down, starts_in_view, now) {
            continue;
        }
        if starts_in_view && app.viewport.fingers.contacts.is_empty() {
            begin_view_touch(app, now, taps.pen_down);
        }
        let fingers = &mut app.viewport.fingers;
        match phase {
            TouchPhase::Start => {
                if fingers.contacts.is_empty() {
                    fingers.several = taps.pen_down;
                } else {
                    fingers.several = true;
                }
                if pos.is_finite() && fingers.contacts.len() < MAX_CONTACTS && !fingers.contacts.iter().any(|c| c.device == device && c.id == id) {
                    fingers.contacts.push(Contact { device, id, start: pos, starts_in_view, at: pos, since: now, moved: false });
                }
            }
            TouchPhase::Move => {
                if let Some(c) = fingers.contacts.iter_mut().find(|c| c.device == device && c.id == id)
                    && pos.is_finite()
                {
                    c.moved |= solidcraft_kernel::points::point_distance(
                        [f64::from(pos.x), f64::from(pos.y), 0.0],
                        [f64::from(c.start.x), f64::from(c.start.y), 0.0],
                    )
                    .map_or(true, |distance| distance.value > f64::from(tap_slop));
                    c.at = pos;
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                let Some(i) = fingers.contacts.iter().position(|c| c.device == device && c.id == id) else { continue };
                cancelled_finger |= phase == TouchPhase::Cancel;
                let c = fingers.contacts.remove(i);
                let end = if pos.is_finite() { pos } else { c.at };
                let tap = !taps.lost
                    && phase == TouchPhase::End
                    && c.starts_in_view
                    && ends_in_view
                    && fingers.holding
                    && !fingers.tool_touch
                    && !fingers.menu_held
                    && !fingers.several
                    && !c.moved
                    && fingers.contacts.is_empty()
                    && !taps.pen_down
                    && now - c.since <= TAP_TIME
                    && solidcraft_kernel::points::point_distance(
                        [f64::from(end.x), f64::from(end.y), 0.0],
                        [f64::from(c.start.x), f64::from(c.start.y), 0.0],
                    )
                    .is_ok_and(|distance| distance.value <= f64::from(tap_slop));
                if tap {
                    if tablet {
                        fingers.tap = Some(end);
                    } else {
                        clicks.push(end);
                    }
                    match fingers.last_tap.take() {
                        Some((at, when)) if now - when <= DOUBLE_TAP_TIME && end.distance(at) <= DOUBLE_TAP_SLOP => fingers.double_tap = Some(end),
                        _ => fingers.last_tap = Some((end, now)),
                    }
                } else {
                    // A drag, a hold or a gesture between two taps: they are not a double-tap.
                    fingers.last_tap = None;
                }
            }
        }
    }
    if !pen_touches.is_empty() {
        drop_pen_touches(raw, &pen_touches);
    }
    let lifted = app.viewport.fingers.contacts.is_empty()
        && raw.events.iter().any(|e| matches!(e, Event::Touch { phase: TouchPhase::End | TouchPhase::Cancel, .. }));
    let orphaned = app.viewport.fingers.contacts.is_empty() && !lifted && now - app.viewport.fingers.held_since > ORPHAN_TIME;
    if cancelled_finger || app.viewport.fingers.several || orphaned || !finger_uses_tool(app) {
        cancel_tool_touch(app, ctx);
    }
    hold_menu(app, ctx, now, taps.pen_down);
    let fingers = &mut app.viewport.fingers;
    if !fingers.holding {
        return;
    }
    // A touch's press is also where egui learns the finger is (eframe sends no move before it):
    // the press becomes a move there, so the view still knows the finger is over it and
    // touchscreen navigation can take the gesture, but nothing is clicked.
    let suppress = (pencil || fingers.tool_touch) && fingers.tool_before.is_none();
    for e in raw.events.iter_mut().filter(|_| suppress) {
        if let Event::PointerButton { pos, button: PointerButton::Primary, pressed, .. } = *e {
            let pen = if pressed { taps.pen_press } else { taps.pen_release };
            if !is_pen_release(pen, pos) {
                *e = Event::PointerMoved(pos);
            }
        }
    }
    // The original press was suppressed: replay a complete click only after the tap is known.
    // Keep the touch events intact for navigation, and leave simultaneous pen buttons alone.
    if !taps.pen_down && taps.pen_press.is_none() && taps.pen_release.is_none() {
        for pos in clicks {
            raw.events.push(Event::PointerMoved(pos));
            for pressed in [true, false] {
                raw.events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
            }
            raw.events.push(Event::PointerGone);
        }
    }
    // The last finger has lifted (its release was just taken out), or a finger reported down
    // never sent its touch events: presses are the pointer's again.
    if lifted || orphaned {
        fingers.holding = false;
        fingers.several = false;
        fingers.tool_touch = false;
        fingers.tool_before = None;
        fingers.menu_held = false;
    }
}

/// Pencil mode removes the primary press, so egui cannot recognize its normal long touch.
/// Keep that gesture here while retaining the viewport's single selection/menu path.
fn hold_menu(app: &mut SolveApp, ctx: &egui::Context, now: f64, pen_down: bool) {
    if !app.preferences.tablet_layout
        || !app.preferences.pencil_mode
        || pen_down
        || app.tool.is_some()
        || app.dialog.is_some()
        || crate::dim_view::editing()
        || app.viewport.context_menu.is_some()
    {
        return;
    }
    let fingers = &mut app.viewport.fingers;
    if !fingers.holding || fingers.tool_touch || fingers.several || fingers.menu_held || fingers.contacts.len() != 1 {
        return;
    }
    let Some(contact) = fingers.contacts.first().copied().filter(|contact| !contact.moved) else { return };
    let delay = ctx.options(|options| options.input_options.max_click_duration);
    let remaining = delay - (now - contact.since);
    if !delay.is_finite() || delay <= 0.0 || !remaining.is_finite() {
        return;
    }
    if remaining > 0.0 {
        fingers.menu_after = std::time::Duration::try_from_secs_f64(remaining).ok();
        return;
    }
    fingers.context_menu = Some(contact.at);
    fingers.menu_held = true;
    fingers.last_tap = None;
    fingers.double_tap = None;
    fingers.ignore_now.push((contact.device, contact.id));
}

/// Palm rejection while the pen tip is down. A single touch that lands while the pen is down
/// is a palm: it is followed here, kept from clicking in the view and left out of navigation
/// and finger taps until it lifts. A second touch that lands while that
/// palm is still down makes both fingers: a two-finger gesture still pans and zooms the view
/// while the pen draws. Returns whether the touch is a palm and is done with.
#[allow(clippy::too_many_arguments)]
fn palm(
    fingers: &mut Fingers,
    device: egui::TouchDeviceId,
    id: egui::TouchId,
    phase: TouchPhase,
    pos: Pos2,
    pen_down: bool,
    in_view: bool,
    now: f64,
) -> bool {
    if let Some(i) = fingers.palms.iter().position(|(d, t, _, _)| *d == device && *t == id) {
        match phase {
            TouchPhase::Move => {
                if let Some(palm) = fingers.palms.get_mut(i)
                    && pos.is_finite()
                {
                    palm.2 = pos;
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                fingers.palms.remove(i);
            }
            TouchPhase::Start => {}
        }
        fingers.ignore_now.push((device, id));
        return true;
    }
    if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
        fingers.promoted.retain(|p| *p != id);
    }
    if phase != TouchPhase::Start || !pen_down || fingers.promoted.contains(&id) {
        return false;
    }
    if fingers.palms.is_empty() {
        if pos.is_finite() && fingers.palms.len() < MAX_CONTACTS {
            fingers.palms.push((device, id, pos, in_view));
        }
        if in_view {
            if !fingers.holding {
                fingers.held_since = now;
            }
            fingers.holding = true;
        }
        fingers.ignore_now.push((device, id));
        return true;
    }
    // A second touch while the palm is down: both are fingers of one gesture. A palm that
    // landed off the view (on a panel) can't take the view by joining one: navigation never
    // hears of it, as of any touch that starts there.
    for (d, t, at, landed_in_view) in std::mem::take(&mut fingers.palms) {
        fingers.ignore_now.retain(|(id_d, id_t)| !(*id_d == d && *id_t == t));
        if landed_in_view {
            fingers.promote_now.push((d, t, at));
        }
        if fingers.promoted.len() < MAX_CONTACTS {
            fingers.promoted.push(t);
        }
        if fingers.contacts.len() < MAX_CONTACTS && !fingers.contacts.iter().any(|c| c.device == d && c.id == t) {
            fingers.contacts.push(Contact { device: d, id: t, start: at, starts_in_view: landed_in_view, at, since: now, moved: true });
        }
    }
    if fingers.promoted.len() < MAX_CONTACTS {
        fingers.promoted.push(id);
    }
    false
}

/// Take a pen's touches out of the frame, with what eframe makes of them: for `touchstart` a
/// primary press just before the touch, for `touchend` a primary release and the pointer gone.
/// The pen's own pointer events already press and release, so each pen tap is then one click,
/// not the two (a double-click) that egui would otherwise count, and the hover stays.
fn drop_pen_touches(raw: &mut RawInput, pen_touches: &[usize]) {
    let mut kept: Vec<Event> = Vec::with_capacity(raw.events.len());
    for (index, e) in raw.events.drain(..).enumerate() {
        match &e {
            // An ended pen and a new finger can share an id in this frame.
            Event::Touch { phase, .. } if pen_touches.contains(&index) => {
                // eframe pushes what it makes of a touch right before the touch itself: one of
                // each, so the pen's own press or release before them stays.
                let pressed = |k: &Event| matches!(k, Event::PointerButton { button: PointerButton::Primary, pressed: true, .. });
                let released = |k: &Event| matches!(k, Event::PointerButton { button: PointerButton::Primary, pressed: false, .. });
                match phase {
                    TouchPhase::Start => {
                        if kept.last().is_some_and(pressed) {
                            kept.pop();
                        }
                    }
                    TouchPhase::End | TouchPhase::Cancel => {
                        if kept.last().is_some_and(|k| matches!(k, Event::PointerGone)) {
                            kept.pop();
                        }
                        if kept.last().is_some_and(released) {
                            kept.pop();
                        }
                    }
                    TouchPhase::Move => {}
                }
            }
            _ => kept.push(e),
        }
    }
    raw.events = kept;
}

/// A pen tap at `p`, while the Line tool's chain has drawn a segment, ends the chain when nothing
/// snaps under the pen: no sketch point, crossing, midpoint or model snap point. The grid and
/// horizontal or vertical alignment don't count, so a tap off the drawing ends it, and a tap on a
/// point still draws to it, so an outline can close.
pub(crate) fn tap_ends_chain(app: &SolveApp, proj: &Proj, p: Pos2) -> bool {
    is_pen_release(app.pen_release, p)
        && app.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line" && !t.pts.is_empty() && t.chain.drawn())
        && crate::viewport::sketch_point_at(app, proj, p).is_some_and(|(_, snapped)| snapped.is_none())
        && !crate::viewport::pick_for_tool(app, proj, p).iter().any(|hit| matches!(hit, Hit::Vertex { .. }))
}

/// A finger double-tap at `p`: on a planar face of a body, select the face and start a sketch on
/// it (the view turns to face it as New Sketch does); on a curved face, select it and zoom to it
/// (Zoom to Selection). Only with nothing else under way: no tool, window or open sketch. Returns
/// whether the finger action was handled.
pub(crate) fn finger_double_tap(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    if app.tool.is_some() || app.dialog.is_some() || app.session.active_sketch.is_some() {
        return false;
    }
    let face = crate::viewport::pick(app, proj, p).into_iter().find_map(|hit| match hit {
        Hit::Face { body, index, point } => Some(Sel::Face { body, index, point }),
        _ => None,
    });
    let Some(face) = face else { return false };
    if app.run("select.set", json!({ "items": [face.clone()] })).is_err() {
        return false;
    }
    if let Sel::Face { body, index, .. } = &face
        && crate::dialogs::planar_face(&app.session, body, *index).is_none()
    {
        app.animate_view("fit");
        return true;
    }
    match crate::dialogs::start_sketch(app, &face) {
        Ok(()) => true,
        Err(why) => {
            app.set_status(why, true);
            false
        }
    }
}

/// A bare pen press on a picked face or visible plane, before it becomes a drawing stroke.
#[derive(Clone, Debug)]
pub(crate) struct SketchStroke {
    id: i64,
    pub(crate) view: u64,
    held_release: Option<Pos2>,
    lifted: bool,
    pub(crate) projection: Proj,
    from: Pos2,
    plane: Sel,
    pub(crate) facing: Option<solidcraft_viewport::Camera>,
}

/// Track the plane at pen-down, never a plane crossed later. Return its press once it draws.
pub(crate) fn sketch_stroke(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, enabled: bool) -> Option<Pos2> {
    use crate::input_sources::{Phase, Source};
    let owner_gone = app.viewport.pen_sketch_stroke.as_ref().is_some_and(|stroke| {
        if app.docs.views.get(stroke.view).is_some() {
            app.docs.views.active().id != stroke.view
                && !(app.docs.views.is_tiled() && app.docs.views.tiles().is_some_and(|tiles| tiles.contains(stroke.view)))
        } else {
            !crate::view_windows::layout_views(app).iter().any(|(_, view)| view.id == stroke.view)
        }
    });
    if owner_gone {
        cancel_sketch_stroke(app);
        return None;
    }
    let view = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    if app.viewport.pen_sketch_stroke.as_ref().is_some_and(|stroke| stroke.view != view) {
        return None;
    }
    let interrupted =
        app.viewport.pen_sketch_stroke.as_ref().is_some_and(|s| s.facing.is_some()) && app.tool.as_ref().is_none_or(|tool| tool.cmd != "sketch.line");
    if !enabled || app.pointers.frame().lost || interrupted {
        cancel_sketch_stroke(app);
        return None;
    }
    let mut events: Vec<_> =
        app.pointers.frame().events.iter().map(|e| (e.source, e.id, e.phase, e.button, e.buttons, e.on_canvas, e.sample.pos)).collect();
    let deferred = !app.held_click.is_empty();
    if !deferred
        && app.pen_release.is_some()
        && let Some(stroke) = app.viewport.pen_sketch_stroke.as_mut()
        && let Some(pos) = stroke.held_release.take()
    {
        events.insert(0, (Source::Pen, stroke.id, Phase::Up, Some(0), 0, true, pos));
    }
    let mut started = None;
    for (source, id, phase, button, buttons, on_canvas, pos) in events {
        if app.viewport.pen_sketch_stroke.as_ref().is_some_and(|stroke| stroke.lifted || stroke.held_release.is_some()) {
            continue;
        }
        if phase == Phase::Down && source == Source::Pen && button == Some(0) && buttons == 1 && on_canvas {
            app.viewport.pen_sketch_stroke = None;
            if app.tool.is_none() && app.dialog.is_none() && app.session.active_sketch.is_none() && in_view(app, ctx, pos) {
                let plane = crate::viewport::pick(app, proj, pos).into_iter().next().and_then(|hit| match hit {
                    Hit::Face { body, index, point } if crate::dialogs::planar_face(&app.session, &body, index).is_some() => {
                        Some(Sel::Face { body, index, point })
                    }
                    Hit::Plane { name, feature, .. } => Some(Sel::Plane { name, feature }),
                    _ => None,
                });
                app.viewport.pen_sketch_stroke = plane.map(|plane| SketchStroke {
                    id,
                    view,
                    held_release: None,
                    lifted: false,
                    projection: *proj,
                    from: pos,
                    plane,
                    facing: None,
                });
                if app.viewport.pen_sketch_stroke.is_some() {
                    app.cancel_view_animation();
                }
            }
        }
        let Some(stroke) = app.viewport.pen_sketch_stroke.as_ref().filter(|s| s.id == id) else { continue };
        if stroke.facing.is_none() && (app.tool.is_some() || app.dialog.is_some() || app.session.active_sketch.is_some()) {
            app.viewport.pen_sketch_stroke = None;
            continue;
        }
        if source != Source::Pen
            || !on_canvas
            || buttons & !1 != 0
            || (phase == Phase::Move && buttons != 1)
            || matches!(phase, Phase::Cancel | Phase::Leave)
            || (phase == Phase::Up && (!app.viewport.rect.is_some_and(|rect| rect.contains(pos)) || crate::shell::covered(app, pos)))
        {
            cancel_sketch_stroke(app);
            started = None;
            continue;
        }
        if deferred {
            if phase == Phase::Up
                && let Some(stroke) = app.viewport.pen_sketch_stroke.as_mut()
            {
                stroke.held_release = Some(pos);
            }
            continue;
        }
        if stroke.facing.is_none()
            && matches!(phase, Phase::Move | Phase::Up)
            && !ctx.input(|i| i.pointer.could_any_button_be_click())
            && pos != stroke.from
            && in_view(app, ctx, pos)
        {
            let from = stroke.from;
            let plane = stroke.plane.clone();
            let before = app.cam;
            if let Err(why) = crate::dialogs::start_sketch_in_view(app, &plane, Some(view)) {
                app.set_status(why, true);
                app.viewport.pen_sketch_stroke = None;
                return None;
            }
            let facing = app.settled_cam();
            app.cancel_view_animation();
            app.cam = before;
            if let Some(stroke) = app.viewport.pen_sketch_stroke.as_mut() {
                stroke.facing = Some(facing);
                stroke.lifted = phase == Phase::Up;
            }
            app.start("sketch.line");
            app.viewport.boxsel = None;
            started = Some(from);
            continue;
        }
        if phase == Phase::Up {
            if stroke.facing.is_none() {
                app.viewport.pen_sketch_stroke = None;
            } else if let Some(stroke) = app.viewport.pen_sketch_stroke.as_mut() {
                stroke.lifted = true;
            }
        }
    }
    if app.viewport.pen_sketch_stroke.as_ref().is_some_and(|s| s.facing.is_some())
        && !ctx.input(|i| i.pointer.primary_down())
        && app.pen_release.is_none()
    {
        cancel_sketch_stroke(app);
        return None;
    }
    started
}

pub(crate) fn cancel_sketch_stroke(app: &mut SolveApp) {
    if app.viewport.pen_sketch_stroke.as_ref().is_some_and(|s| s.facing.is_some()) {
        app.viewport.draw_drag = None;
        if let Some(tool) = app.tool.as_mut().filter(|tool| tool.cmd == "sketch.line") {
            tool.pts.clear();
            crate::sketch_dims::reset(tool);
        }
    }
    app.viewport.pen_sketch_stroke = None;
}

/// The view faces the sketch after lift, so moving the view cannot move the stroke's endpoints.
pub(crate) fn finish_sketch_stroke(app: &mut SolveApp) {
    // The queued pointer events, including a press with no release yet, own the next frame.
    if !app.held_click.is_empty() {
        return;
    }
    let view = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    if app.viewport.pen_sketch_stroke.as_ref().is_some_and(|stroke| stroke.view != view) {
        return;
    }
    if let Some(stroke) = app.viewport.pen_sketch_stroke.take()
        && let Some(facing) = stroke.facing
    {
        app.animate_to(facing);
    }
}

/// What a pen double-tap on `hit` selects: the whole body of a face, edge or vertex; the whole
/// sketch of a sketch curve, point or profile (every curve of the sketch being edited, or the
/// sketch itself for another one). Nothing for anything else.
pub(crate) fn whole(app: &SolveApp, hit: &Hit) -> Option<Vec<Sel>> {
    match hit {
        Hit::Face { body, .. } | Hit::Edge { body, .. } | Hit::Vertex { body, .. } => Some(vec![Sel::Body { name: body.clone() }]),
        Hit::SketchCurve { sketch, .. }
        | Hit::SketchPoint { sketch, .. }
        | Hit::SketchPoint3d { sketch, .. }
        | Hit::SketchMidpoint { sketch, .. }
        | Hit::Profile { sketch, .. } => {
            if app.session.active_sketch == Some(*sketch) {
                let state = crate::open_meshing::session_world(&app.session);
                let ss = state.sketch(*sketch)?;
                let curves: Vec<Sel> = ss
                    .sketch
                    .curves
                    .iter()
                    .map(|c| &c.id)
                    .chain(ss.sketch.wires.iter().map(|w| &w.id))
                    .map(|id| Sel::SketchCurve { id: id.clone(), sketch: None })
                    .collect();
                (!curves.is_empty()).then_some(curves)
            } else {
                Some(vec![Sel::Feature { id: *sketch }])
            }
        }
        _ => None,
    }
}
