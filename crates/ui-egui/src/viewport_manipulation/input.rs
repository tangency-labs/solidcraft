//! Route a single view after the host's raw input hook and navigation::handle.
//! The router never claims focus, opens menus or dispatches tool commands.
use super::picking;
pub use super::picking::Choices;
use super::{Drag, Index, Key, Owner, Press};
use crate::SolveApp;
use crate::input_sources::{Phase, Source};
use egui::{Id, PointerButton, Pos2, Response, Ui};
use solidcraft_manipulation::Snap;
use solidcraft_ui_intent::{IntentSink, PointerPrecision, manipulation::Candidate};

/// A read-only summary of this viewport's existing camera pass.
pub struct Navigation {
    owner: Owner,
    axes: egui::Rect,
    down: bool,
    pressed: bool,
    mods: egui::Modifiers,
    scroll: f32,
    pinch: f32,
    pan: egui::Vec2,
}

impl From<&crate::navigation::CameraInput> for Navigation {
    fn from(input: &crate::navigation::CameraInput) -> Self {
        Self {
            owner: Owner::from(input),
            axes: input.axes,
            down: input.primary_down,
            pressed: input.primary_pressed,
            mods: input.mods,
            scroll: input.scroll,
            pinch: input.pinch,
            pan: input.pan,
        }
    }
}

pub struct Input<'a> {
    pub app: &'a SolveApp,
    pub ui: &'a Ui,
    pub surface: &'a Response,
    pub camera: Navigation,
    pub sink: &'a IntentSink,
    pub snap: Snap<'a>,
}

/// Only Pass allows a new selection or tool press at the same point.
/// The host displays ambiguous hits with its existing Select Other list.
pub enum Route {
    Pass,
    Pending,
    Choose(Choices),
    Exact(Key),
    Live(Candidate),
    Commit(Candidate),
    Cancelled,
}

struct Pending {
    press: Press,
    key: Key,
    serial: u64,
    winding: Vec<Pos2>,
    release: Option<(Pos2, bool)>,
}

impl Pending {
    // Before the host opens the transaction there is no sink for Begin.
    // Keep at most one full raw-input budget and never guess a lost turn.
    fn retain_moves(&mut self, index: &Index, input: &Input<'_>, contact: Option<Contact>, fresh: bool) -> bool {
        !matches!(index.motion(&self.key), Some(super::Motion::Turn { .. })) || retain_path(&mut self.winding, input, contact, fresh)
    }

    fn begin(self, index: &Index, sink: &IntentSink, visible: impl Fn(&Key) -> bool, snap: Snap<'_>) -> Result<Drag, String> {
        let mut drag = index.begin(self.press, &self.key, self.serial, sink, visible)?;
        for point in self.winding {
            advance(&mut drag, point, snap);
        }
        Ok(drag)
    }
}

fn retain_path(path: &mut Vec<Pos2>, input: &Input<'_>, contact: Option<Contact>, fresh: bool) -> bool {
    use crate::input_sources::{MAX_EVENTS, MAX_SAMPLES, MAX_STATE_EVENTS};
    let mut complete = true;
    moves(input.ui.ctx(), &input.app.pointers, contact, fresh, |point| {
        if path.len() < (MAX_EVENTS + MAX_STATE_EVENTS) * (MAX_SAMPLES + 1) {
            path.push(point);
        } else {
            complete = false;
        }
    });
    complete
}

struct NextPress {
    press: Press,
    contact: Option<Contact>,
    serial: u64,
    path: Vec<Pos2>,
}

fn advance(drag: &mut Drag, point: Pos2, snap: Snap<'_>) {
    if point != drag.mark.pivot() {
        let _ = drag.resolve_sample(super::sample(&drag.proj, point), snap);
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Contact {
    source: Source,
    id: i64,
}

impl Contact {
    pub(crate) fn owns(self, e: &crate::input_sources::PointerEvent) -> bool {
        self.source == e.source && self.id == e.id
    }
}

fn contact_from_press(pointers: &crate::input_sources::Pointers) -> Option<Contact> {
    let pen = pointers.pen_down();
    pointers
        .frame()
        .events
        .iter()
        .filter(|e| e.phase == Phase::Down && e.is_primary && e.on_canvas)
        // Primary is per device kind. A palm arriving after the tip
        // cannot replace it, but a touch alone still goes through
        // the normal pencil-mode and palm rejection checks.
        .max_by_key(|e| pen && e.source == Source::Pen)
        .map(|e| Contact { source: e.source, id: e.id })
}

/// Navigation and admission must reserve the same target radius.
pub(crate) fn press_precision(app: &SolveApp, ui: &Ui, point: Pos2) -> PointerPrecision {
    if contact_from_press(&app.pointers).is_some_and(|c| c.source == Source::Touch)
        || (ui.input(|i| i.pointer.button_released(PointerButton::Primary)) && app.viewport.fingers.replayed_tap == Some(point))
        || (ui.input(|i| i.any_touches()) && !app.pointers.pen_down())
    {
        PointerPrecision::Coarse
    } else {
        PointerPrecision::Fine
    }
}

/// A drag can start a frame after the press has been dispatched.
pub(crate) fn grabbed(pointers: &crate::input_sources::Pointers, from: Pos2) -> Option<Contact> {
    pointers
        .contacts()
        .iter()
        .find(|c| c.on_canvas && c.start == from)
        .map(|c| Contact { source: c.source, id: c.id })
        .or_else(|| contact_from_press(pointers))
}

/// Feed only intermediate motion to winding accumulators. The caller
/// resolves and posts the final point once, with its normal snap policy.
pub(crate) fn wind(
    ctx: &egui::Context,
    pointers: &crate::input_sources::Pointers,
    contact: Option<Contact>,
    end: Pos2,
    mut advance: impl FnMut(Pos2),
) {
    let mut previous = None;
    moves(ctx, pointers, contact, false, |p| {
        if let Some(last) = previous.replace(p) {
            advance(last);
        }
    });
    if let Some(last) = previous.filter(|p| *p != end) {
        advance(last);
    }
}

fn moves(ctx: &egui::Context, pointers: &crate::input_sources::Pointers, contact: Option<Contact>, fresh: bool, mut advance: impl FnMut(Pos2)) {
    if let Some(c) = contact {
        let mut moved = false;
        let events = &pointers.frame().events;
        let own = |e: &crate::input_sources::PointerEvent| c.owns(e);
        let start = events
            .iter()
            .enumerate()
            .find_map(|(i, e)| match e.phase {
                Phase::Down if own(e) => Some(i + 1),
                Phase::Up if own(e) && !fresh => Some(0),
                _ => None,
            })
            .unwrap_or(0);
        for e in events[start..].iter().filter(|e| own(e)) {
            if matches!(e.phase, Phase::Move | Phase::Up) {
                for sample in &e.coalesced {
                    advance(sample.pos);
                    moved = true;
                }
            }
            if e.phase == Phase::Up {
                break;
            }
            if e.phase == Phase::Move {
                advance(e.sample.pos);
                moved = true;
            }
        }
        if moved || matches!(c.source, Source::Pen | Source::Touch) {
            return;
        }
    }
    ctx.input(|i| {
        let start = i
            .events
            .iter()
            .enumerate()
            .find_map(|(i, e)| match e {
                egui::Event::PointerButton { button: PointerButton::Primary, pressed, .. } if *pressed || !fresh => {
                    Some(if *pressed { i + 1 } else { 0 })
                }
                _ => None,
            })
            .unwrap_or(0);
        for event in &i.events[start..] {
            match event {
                egui::Event::PointerMoved(pos) if pos.is_finite() => advance(*pos),
                egui::Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } => break,
                _ => {}
            }
        }
    });
}

/// The same filtered primary edge reserves a grip and admits its capture.
pub(crate) fn primary_press(ui: &Ui) -> Option<Pos2> {
    ui.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton { button: PointerButton::Primary, pressed: true, pos, .. } => Some(*pos),
            _ => None,
        })
    })
}

impl Input<'_> {
    fn blocked(&self, design_view: u64) -> bool {
        let app = self.app;
        let ctx = self.ui.ctx();
        let pointers = app.pointers.frame();
        if !self.ui.is_enabled()
            || !self.surface.enabled()
            || !ctx.input(|i| i.focused)
            || crate::view_windows::focused_view(app) != design_view
            || app.viewport.pending_tile_focus.is_some_and(|id| id != design_view)
            || pointers.lost
            || pointers.dropped != 0
            || self.camera.owner == Owner::Navigation
            || app.viewport.touch.owned()
            || crate::navigation::view_moving(app, self.camera.scroll, self.camera.pinch, self.camera.pan)
            || app.pen_buttons.orbit_from().is_some()
            || crate::mouse_gesture::took_press(app)
            || crate::mouse_gesture::is_open(app)
            || crate::pen_wheel::is_open(app)
            || app.viewport.context_menu.is_some()
            || app.viewport.menu_press
            || app.viewport.boxsel.is_some()
            || crate::select_other::is_open(app)
            || app.applying.is_some()
            || app.dialog.as_ref().is_some_and(|d| d.awaiting_pick)
            || app.tool.as_ref().is_some_and(crate::tools::is_constraint_pick_tool)
            || app.viewport.draw_drag.is_some()
            || app.viewport.trim_drag
            || app.viewport.pen_sketch_stroke.is_some()
            || crate::dim_view::editing()
            || crate::ui_kit::focused_value_field(ctx).is_some()
            || ctx.dragged_id().is_some_and(|id| id != self.surface.id)
        {
            return true;
        }
        // Observe the remapped chord without consuming events or running it
        // a second time. Global actions remain with the host's key handler.
        ctx.input(|i| crate::keymap::drag_zoom_held(app, i))
            || ctx.input(crate::keymap::chord_keys).iter().filter(|k| k.pressed).any(|k| {
                let name = crate::keymap::key_name(k.key, k.modifiers);
                crate::keymap::RESERVED.contains(&name.as_str()) || crate::keymap::command_for(app, &name).is_some()
            })
    }

    fn uncovered(&self, point: Pos2) -> bool {
        let app = self.app;
        self.surface.rect.contains(point)
            && !crate::shell::covered(app, point)
            && !app.viewport.host_confirm.or_else(|| crate::view_confirm::rect(app)).is_some_and(|rect| rect.contains(point))
            && !app.viewport.layout.as_ref().is_some_and(|layout| layout.navigation.contains(point) || layout.axis_view.contains(point))
    }

    /// Align Up with this gesture. An idle router can observe the tail
    /// of an unrelated click before the new Down in the same frame.
    fn release(&self, fresh: bool) -> Option<Pos2> {
        self.ui.input(|i| {
            let mut started = !fresh;
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton { button: PointerButton::Primary, pressed: true, .. } => {
                    started = true;
                    None
                }
                egui::Event::PointerButton { button: PointerButton::Primary, pressed: false, pos, .. } if started => Some(*pos),
                _ => None,
            })
        })
    }

    /// Releasing and pressing again can land in one frame. Only the
    /// first primary edge belongs to an already captured gesture.
    fn release_first(&self) -> bool {
        self.ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton { button: PointerButton::Primary, pressed, .. } => Some(!pressed),
                _ => None,
            }) == Some(true)
        })
    }

    /// A turn can travel past half a revolution between frames. Advance
    /// its winding in contact order without posting intermediate edits.
    /// The ordinary update/release path owns snapping the final sample.
    fn wind(&self, drag: &mut Drag, contact: Option<Contact>, end: Pos2, snap: Snap<'_>) {
        if !matches!(drag.operation.motion, super::Motion::Turn { .. }) {
            return;
        }
        wind(self.ui.ctx(), &self.app.pointers, contact, end, |p| advance(drag, p, snap));
    }

    /// The filtered egui button owns admission and release. A tracked stylus
    /// keeps its own coordinates when a palm moves the merged pointer.
    fn point(&self, contact: Option<Contact>, release: Option<Pos2>, fresh: bool) -> Option<Pos2> {
        let merged = self.ui.input(|i| i.pointer.interact_pos());
        tracked_point(&self.app.pointers, contact, release, merged, fresh)
    }
}

/// Read the captured device, even when a different finger moved egui's
/// merged pointer. The caller still owns button and focus admission.
pub(crate) fn tracked_point(
    pointers: &crate::input_sources::Pointers,
    contact: Option<Contact>,
    release: Option<Pos2>,
    merged: Option<Pos2>,
    fresh: bool,
) -> Option<Pos2> {
    let Some(contact) = contact else { return release.or(merged) };
    let own = |source, id| source == contact.source && id == contact.id;
    let mut up = None;
    let mut started = !fresh;
    for event in &pointers.frame().events {
        if own(event.source, event.id) {
            started |= event.phase == Phase::Down;
            if !started {
                continue;
            }
            if event.phase == Phase::Cancel || event.buttons & !1 != 0 {
                return None;
            }
            if event.phase == Phase::Up && event.is_primary && event.button.is_none_or(|button| button == 0) {
                up = Some(event.sample.pos);
                break;
            }
        }
    }
    if release.is_some() {
        return up;
    }
    if matches!(contact.source, Source::Pen | Source::Touch) {
        return pointers.contacts().iter().find(|c| own(c.source, c.id)).map(|c| c.last.pos);
    }
    merged
}

/// Keep one router for each viewport response across frames. Drop it when
/// the view closes. Its Drag then cancels on the original queue and epoch.
pub struct Router {
    view: Id,
    design_view: u64,
    // A Down after the release belongs to the next declaration. Do
    // not choose an operation against a frozen, pre-commit index.
    next: Option<NextPress>,
    pending: Option<Pending>,
    drag: Option<Drag>,
    contact: Option<Contact>,
    last_frame: Option<(u64, bool)>,
}

impl Router {
    pub fn new(view: Id, design_view: u64) -> Self {
        Self { view, design_view, next: None, pending: None, drag: None, contact: None, last_frame: None }
    }

    /// A frame may commit directly from the pending press if movement and
    /// release arrived together. Hosts can retain that operation for focus.
    pub fn pending_key(&self) -> Option<&Key> {
        self.pending.as_ref().map(|p| &p.key)
    }

    /// After opening a fresh host session on Pending, settle any Up already
    /// in this frame. A held press stays pending until the drag threshold.
    pub(crate) fn finish_pending(
        &mut self,
        index: &Index,
        app: &SolveApp,
        sink: &IntentSink,
        snap: Snap<'_>,
        visible: impl Fn(&Key) -> bool,
    ) -> Result<Route, String> {
        let Some((point, free)) = self.pending.as_ref().and_then(|p| p.release) else { return Ok(Route::Pending) };
        let pending = self.pending.take().ok_or("missing gesture")?;
        let drag = pending.begin(index, sink, visible, if free { Snap::Free } else { snap })?;
        let value = if free { drag.release(index, point, Snap::Free) } else { drag.release_with_hover(index, app, point, snap) }?;
        Ok(Route::Commit(value))
    }

    pub(crate) fn has_next_press(&self) -> bool {
        self.next.is_some()
    }

    pub fn drag(&self) -> Option<&Drag> {
        self.drag.as_ref()
    }

    /// Also used by the host's cancel action and loss-of-capture handlers.
    pub fn cancel(&mut self) -> Result<Route, String> {
        self.contact = None;
        let queued = self.next.take().is_some();
        let pending = self.pending.take().is_some() || queued;
        if let Some(drag) = self.drag.take() {
            drag.cancel()?;
            Ok(Route::Cancelled)
        } else if pending {
            Ok(Route::Cancelled)
        } else {
            Ok(Route::Pass)
        }
    }

    /// Pass the serial allocated by the host for this press. Subsequent
    /// samples retain that serial and cannot transfer the drag to a new view.
    pub fn route(&mut self, index: &Index, input: &Input<'_>, serial: u64, visible: impl Fn(&Key) -> bool) -> Result<Route, String> {
        if self.view != index.view {
            return Ok(Route::Pass);
        }
        let frame = input.ui.ctx().cumulative_frame_nr();
        if let Some((last, used)) = self.last_frame
            && last == frame
        {
            return Ok(if used { Route::Pending } else { Route::Pass });
        }
        let result = self.route_once(index, input, serial, visible);
        self.last_frame = Some((frame, !matches!(result, Ok(Route::Pass))));
        result
    }

    fn route_once(&mut self, index: &Index, input: &Input<'_>, serial: u64, visible: impl Fn(&Key) -> bool) -> Result<Route, String> {
        if !input.camera.pressed && self.next.is_none() && self.pending.is_none() && self.drag.is_none() {
            return Ok(Route::Pass);
        }
        if input.blocked(self.design_view) {
            return self.cancel();
        }
        let app = input.app;
        let next = self.next.take().filter(|_| !input.camera.pressed);
        let queued = next.is_some();
        let active = self.pending.is_some() || self.drag.is_some();
        let fresh = input.camera.pressed && !active;
        let release = input.release(fresh);
        let released = release.is_some();
        let finishing = input.camera.pressed && released && active && input.release_first();
        let ctx = input.ui.ctx();
        // egui clears Response's down flag on any Up in a batch, even
        // when a later Down has already acquired this same surface. Keep
        // the new press pending only while the surface still owns it.
        let on_surface = input.surface.is_pointer_button_down_on()
            || (fresh
                && !released
                && input.camera.down
                && input.release_first()
                && input.camera.owner == Owner::Primary
                && input.surface.contains_pointer()
                && ctx.interaction_snapshot(|s| s.hovered.contains(&input.surface.id) && s.drag_stopped.is_none_or(|id| id == input.surface.id)));
        // Navigation sees the last hover, which can be outside the pane after Up.
        // Recover only verified button edges, never an intervening widget drag.
        let departed_click = input.camera.owner == Owner::Overlay
            && released
            && input.camera.pressed
            && !input.release_first()
            && input.ui.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()).is_some_and(|p| !input.surface.rect.contains(p)))
            && !ctx.egui_is_using_pointer()
            && ctx.drag_stopped_id().is_none_or(|id| id == input.surface.id)
            && release.is_some_and(|p| input.uncovered(p) && !input.camera.axes.contains(p));
        if let Some(NextPress { press, contact, serial, path }) = next {
            if !input.uncovered(press.point)
                || input.camera.axes.contains(press.point)
                || (!released && (!input.camera.down || !on_surface))
                || (released && ctx.drag_stopped_id().is_some_and(|id| id != input.surface.id))
            {
                return Ok(Route::Pass);
            }
            let Some(choices) = index.choices(app, press, &visible) else { return Ok(Route::Pass) };
            let [key] = choices.marks.as_slice() else { return Ok(Route::Choose(choices)) };
            let winding = if matches!(index.motion(key), Some(super::Motion::Turn { .. })) { path } else { Vec::new() };
            self.pending = Some(Pending { press, key: key.clone(), serial, winding, release: None });
            self.contact = contact;
        } else if input.camera.pressed && !finishing {
            if self.pending.is_some() || self.drag.is_some() {
                return self.cancel();
            }
            // Egui hit-tests the final location in a batch. When a press
            // leaves this view in the same frame the response may never
            // see Down. Only recover a press on a verified, uncovered grip
            // when no other widget owns that gesture.
            let departed = input.camera.owner == Owner::Overlay
                && !released
                && input.camera.down
                && input.ui.input(|i| i.pointer.interact_pos().is_some_and(|p| !input.surface.rect.contains(p)))
                && (input.surface.is_pointer_button_down_on() || !input.ui.ctx().egui_is_using_pointer());
            if !picking::available(app) || !departed && !departed_click && (input.camera.owner != Owner::Primary || (!released && !on_surface)) {
                return Ok(Route::Pass);
            }
            let contact = contact_from_press(&app.pointers);
            let source = contact.map(|c| c.source);
            if app.pointers.frame().events.iter().any(|e| e.phase == Phase::Cancel)
                || source == Some(Source::Eraser)
                || (source == Some(Source::Touch) && (app.pointers.pen_down() || app.preferences.pencil_mode && !released))
            {
                return Ok(Route::Pass);
            }
            let point = primary_press(input.ui);
            let Some(point) = point.filter(|p| input.uncovered(*p) && !input.camera.axes.contains(*p)) else { return Ok(Route::Pass) };
            let precision = press_precision(app, input.ui, point);
            let press = Press { view: self.view, point, owner: Owner::Primary, precision };
            let Some(choices) = index.choices(app, press, &visible) else { return Ok(Route::Pass) };
            if departed_click
                && !release.is_some_and(|up| index.hits(Press { point: up, ..press }, &visible).into_iter().any(|k| choices.marks.contains(k)))
            {
                return Ok(Route::Pass);
            }
            let [key] = choices.marks.as_slice() else { return Ok(Route::Choose(choices)) };
            let mut pending = Pending { press, key: key.clone(), serial, winding: Vec::new(), release: None };
            if departed {
                if !pending.retain_moves(index, input, contact, fresh) {
                    return Ok(Route::Cancelled);
                }
                ctx.set_dragged_id(input.surface.id);
            }
            self.pending = Some(pending);
            self.contact = contact;
            if departed {
                return Ok(Route::Pending);
            }
        }
        let Some(point) = input.point(self.contact, release, fresh).filter(|p| p.is_finite()) else { return self.cancel() };
        let free = crate::prefs::manipulator_free_held(app, input.camera.mods);
        let contact = self.contact;
        let mut crossed_on_release = false;
        if let Some(mut pending) = self.pending.take() {
            // The press owns the gesture. A drag can cross a floating
            // panel on the very sample that clears the drag threshold.
            // Recheck the origin and keep both ends guarded for clicks.
            if !input.uncovered(pending.press.point)
                || !picking::available(app)
                || crate::canvas::owns_pointer(app, &index.proj, pending.press.point)
                || !index.hits(pending.press, &visible).contains(&&pending.key)
            {
                self.contact = None;
                return Ok(Route::Cancelled);
            }
            // Judge travel from the tracked point. A moving palm does not
            // promote a stationary tip, including on the release frame.
            let origin = pending.press.point;
            let distance = |p: Pos2| {
                let delta = p - origin;
                cad_geom::vector::length([delta.x.into(), delta.y.into(), 0.0]) as f32
            };
            let mut travel = distance(point);
            if released {
                // A whole revolution can end exactly at the grab. Judge
                // the owned path before deciding this was a click.
                if !pending.retain_moves(index, input, contact, fresh) {
                    self.contact = None;
                    return Ok(Route::Cancelled);
                }
                travel = pending.winding.iter().copied().map(distance).fold(travel, f32::max);
                if pending.winding.last() == Some(&point) {
                    pending.winding.pop();
                }
            }
            let still_pen = self.contact.is_some_and(|c| c.source == Source::Pen) && travel <= crate::input_sources::PEN_CLICK_DIST;
            if released {
                self.contact = None;
                let tap = app.pointers.tool_tap(input.ui.input(|i| i.pointer.could_any_button_be_click()));
                let slop = ctx.options(|o| o.input_options.max_click_dist);
                let clicked = input.uncovered(point) && travel <= slop && (input.surface.clicked_by(PointerButton::Primary) || departed_click);
                let tap = tap.is_some_and(|(from, to)| {
                    input.uncovered(from)
                        && input.uncovered(to)
                        && index.hits(Press { point: from, ..pending.press }, &visible).contains(&&pending.key)
                });
                if clicked || (tap && (pending.winding.is_empty() || travel <= slop.max(crate::input_sources::PEN_CLICK_DIST))) {
                    return Ok(Route::Exact(pending.key));
                }
                if still_pen || travel <= slop || ctx.drag_stopped_id().is_some_and(|id| id != input.surface.id) {
                    return Ok(Route::Cancelled);
                }
                if fresh || queued {
                    pending.release = Some((point, free));
                    self.pending = Some(pending);
                    return Ok(Route::Pending);
                }
                crossed_on_release = true;
            } else {
                if !input.camera.down || !on_surface {
                    self.contact = None;
                    return Ok(Route::Cancelled);
                }
                // The host opens the transaction and installs a fresh sink
                // on Pending, even if this press already left the surface.
                if input.camera.pressed || queued || still_pen || !input.surface.dragged_by(PointerButton::Primary) {
                    if !pending.retain_moves(index, input, contact, fresh) {
                        self.contact = None;
                        return Ok(Route::Cancelled);
                    }
                    self.pending = Some(pending);
                    return Ok(Route::Pending);
                }
            }
            self.drag = Some(pending.begin(index, input.sink, &visible, if free { Snap::Free } else { input.snap })?);
        }
        if !crossed_on_release && let Some(drag) = self.drag.as_mut() {
            input.wind(drag, contact, point, if free { Snap::Free } else { input.snap });
        }
        if released {
            self.contact = None;
            let Some(drag) = self.drag.take() else { return Ok(Route::Pass) };
            let repressed = finishing && input.ui.ctx().drag_stopped_id().is_none_or(|id| id == input.surface.id);
            if !crossed_on_release && !repressed && !input.surface.drag_stopped_by(PointerButton::Primary) {
                drag.cancel()?;
                return Ok(Route::Cancelled);
            }
            let value = if free { drag.release(index, point, Snap::Free) } else { drag.release_with_hover(index, app, point, input.snap) }?;
            if repressed
                && input.camera.down
                && input.camera.owner == Owner::Primary
                && input.surface.contains_pointer()
                && let Some(point) = primary_press(input.ui).filter(|p| input.uncovered(*p) && !input.camera.axes.contains(*p))
            {
                let contact = contact_from_press(&app.pointers);
                let source = contact.map(|c| c.source);
                if source != Some(Source::Eraser)
                    && !(source == Some(Source::Touch) && (app.pointers.pen_down() || app.preferences.pencil_mode))
                    && !app.pointers.frame().events.iter().any(|e| e.phase == Phase::Cancel)
                {
                    let precision = press_precision(app, input.ui, point);
                    let press = Press { view: self.view, point, owner: Owner::Primary, precision };
                    let mut path = Vec::new();
                    if retain_path(&mut path, input, contact, true) {
                        self.next = Some(NextPress { press, contact, serial, path });
                        ctx.request_repaint();
                    }
                }
            }
            return Ok(Route::Commit(value));
        }
        if !input.camera.down || !input.surface.dragged_by(PointerButton::Primary) {
            return self.cancel();
        }
        let Some(drag) = self.drag.as_mut() else { return Ok(Route::Pass) };
        let value = if free { drag.update(index, point, Snap::Free) } else { drag.update_with_hover(index, app, point, input.snap) };
        match value {
            Ok(value) => Ok(Route::Live(value)),
            Err(error) => {
                self.cancel()?;
                Err(error)
            }
        }
    }
}
