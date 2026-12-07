//! The Line tool's switch to tangent arcs and back (#9489), with Preferences › Sketch asking for
//! it: leave the chain's last point, come back and hold the pointer still on it. While switched
//! the tool is `sketch.arc.tangent`, so the arc is that command's and whatever asks which tool is
//! out gets the true answer; [`LineChain`] is what makes it part of the chain. A deliberate pen
//! shake during a stroke uses the same switch, independently of the hover preference.

use egui::{Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::Sketch;
use solidcraft_kernel::api::record::Vec2;

use crate::SolveApp;
use crate::tools::Tool;
use crate::viewport::Proj;

const LINE: &str = "sketch.line";
const TANGENT_ARC: &str = "sketch.arc.tangent";
/// How long the pointer rests on the point before the mode switches (seconds).
const REST_SECONDS: f64 = 0.35;
/// How near the point counts as on it (screen points).
const ON_POINT: f32 = 8.0;
/// How far the pointer must go from the point first (screen points). A click leaves the pointer on
/// the point it placed, and a pause there to think must not switch anything.
const AWAY: f32 = 20.0;
/// How far a resting pointer may drift, as a hand does (screen points).
const STILL: f32 = 2.0;

/// A deliberate shake stays local and backtracks at least five points on each reversal,
/// twice within 300 ms. The dead band ignores ordinary pen jitter; the corridor rejects loops.
const WIGGLE_SECONDS: f64 = 0.30;
const WIGGLE_LEG: f32 = 5.0;
/// Establish direction before a full leg, so a small incoming move does not skew the shake.
const WIGGLE_DIRECTION: f32 = 2.0;
const WIGGLE_RADIUS: f32 = 12.0;
const WIGGLE_CORRIDOR: f32 = 3.0;
const WIGGLE_COOLDOWN: f64 = 0.45;

#[derive(Clone, Debug, Default)]
pub(crate) struct PenWiggle {
    pub(crate) switched: bool,
    contact: Option<i64>,
    origin: Option<(Pos2, f64)>,
    axis: Option<egui::Vec2>,
    extreme: Pos2,
    reversals: u8,
    latest: Option<(Pos2, f64)>,
    quiet_until: f64,
}

impl PenWiggle {
    fn seed(&mut self, p: Pos2, time: f64) {
        self.origin = Some((p, time));
        self.axis = None;
        self.extreme = p;
        self.reversals = 0;
    }

    fn sample(&mut self, p: Pos2, time: f64) -> bool {
        if !p.is_finite() || !time.is_finite() || self.latest.is_some_and(|(_, last)| time <= last) {
            return false;
        }
        let previous = self.latest;
        self.latest = Some((p, time));
        if time < self.quiet_until {
            self.seed(p, time);
            return false;
        }
        let Some((origin, since)) = self.origin else {
            self.seed(p, time);
            return false;
        };
        let delta = p - origin;
        if (self.reversals > 0 && time - since > WIGGLE_SECONDS) || delta.length() > WIGGLE_RADIUS {
            self.seed(p, time);
            return false;
        }
        let Some(mut axis) = self.axis else {
            if delta.length() >= WIGGLE_DIRECTION {
                self.axis = Some(delta);
                self.origin = Some((p, time));
                self.extreme = p;
            }
            return false;
        };
        // Follow signed travel on both screen axes. A direction seeded during a corner can
        // include the incoming axis, so a stationary coordinate must not mask a reversal.
        let signed_travel = |step: egui::Vec2, axis: egui::Vec2| {
            let x = if axis.x > 0.0 {
                step.x
            } else if axis.x < 0.0 {
                -step.x
            } else {
                0.0
            };
            let y = if axis.y > 0.0 {
                step.y
            } else if axis.y < 0.0 {
                -step.y
            } else {
                0.0
            };
            [x, y]
        };
        let [dx, dy] = signed_travel(delta, axis);
        let corridor = delta.x * axis.y - delta.y * axis.x;
        if corridor * corridor > WIGGLE_CORRIDOR * WIGGLE_CORRIDOR * axis.length_sq() {
            if self.reversals == 0 && dx + dy < 0.0 {
                axis = -delta;
                self.axis = Some(axis);
            } else {
                let step = previous.map(|(at, _)| p - at);
                self.seed(p, time);
                if let Some(step) = step.filter(|step| step.length() > 0.0 && step.length() <= WIGGLE_RADIUS) {
                    self.axis = Some(step);
                }
                return false;
            }
        }
        let [dx, dy] = signed_travel(delta, axis);
        let travel = p - self.extreme;
        let [tx, ty] = signed_travel(travel, axis);
        let backtrack = egui::vec2((-tx).max(0.0), (-ty).max(0.0));
        if tx + ty >= 0.0 {
            self.extreme = p;
            if self.reversals == 0 && dx + dy > 0.0 {
                self.origin = Some((p, time));
            }
        } else if backtrack.length() >= WIGGLE_LEG {
            self.axis = Some(-axis);
            self.extreme = p;
            self.reversals += 1;
            if self.reversals == 1 {
                self.origin = Some((origin, time));
            }
            if self.reversals >= 2 {
                self.quiet_until = time + WIGGLE_COOLDOWN;
                self.seed(p, time);
                return true;
            }
        }
        false
    }

    pub(crate) fn switches(&mut self, e: &crate::input_sources::PointerEvent) -> usize {
        use crate::input_sources::{Phase, Source};
        if e.source != Source::Pen {
            return 0;
        }
        if e.phase == Phase::Down {
            // egui can paint another pass with the same platform frame.
            if self.contact == Some(e.id) && self.latest.is_some_and(|(_, last)| e.sample.time <= last) {
                return 0;
            }
            *self = Self::default();
            self.contact = (e.on_canvas && e.buttons == 1 && e.button == Some(0)).then_some(e.id);
            // A press starts contact at its own sample; earlier history can be hovering.
            if self.contact.is_some() {
                self.sample(e.sample.pos, e.sample.time);
            }
            return 0;
        }
        if self.contact != Some(e.id) {
            return 0;
        }
        let lift = e.phase == Phase::Up && e.buttons == 0;
        if !e.on_canvas || (e.buttons != 1 && !lift) || matches!(e.phase, Phase::Cancel | Phase::Leave) {
            let switched = self.switched;
            *self = Self { switched, ..Self::default() };
            return 0;
        }
        let mut detected = 0;
        // Predicted positions never count as travel. Duplicate coalesced timestamps count once.
        for s in e.coalesced.iter().chain(std::iter::once(&e.sample)) {
            detected += usize::from(self.sample(s.pos, s.time));
        }
        if lift {
            let switched = self.switched;
            *self = Self { switched, ..Self::default() };
        }
        detected
    }

    #[cfg(test)]
    pub(crate) fn event(&mut self, e: &crate::input_sources::PointerEvent) -> bool {
        self.switches(e) > 0
    }
}

/// Read the reported tip samples while the viewport owns a pen stroke. This shares the hold
/// trigger's switch and chip, but does not require the mouse hover preference.
pub(crate) fn follow_pen(app: &mut SolveApp, replay: &[crate::input_sources::PointerEvent]) {
    if !app.tool.as_ref().is_some_and(can_switch) || app.dialog.is_some() || crate::dim_view::editing() {
        let switched = app.viewport.pen_line_wiggle.switched;
        app.viewport.pen_line_wiggle = PenWiggle { switched, ..PenWiggle::default() };
        return;
    }
    let mut detected = 0;
    for e in replay.iter().chain(&app.pointers.frame().events) {
        detected += app.viewport.pen_line_wiggle.switches(e);
    }
    for _ in 0..detected {
        switch(app);
        app.viewport.pen_line_wiggle.switched = true;
    }
}

/// Where a Line tool's chain has got to.
#[derive(Clone, Debug, Default)]
pub struct LineChain {
    /// The curve the chain's last point ends. `None` until the chain has drawn one.
    curve: Option<String>,
    /// The pointer has been away from that point since it was placed or the mode last switched.
    left: bool,
    /// Where the pointer came to rest on the point, and when (the frame clock).
    rest: Option<(Pos2, f64)>,
    /// Just switched back to lines: says so until the pointer leaves.
    back_to_lines: bool,
    /// Where each segment started and the curve the chain was on there, oldest first: where it
    /// goes back to when Undo takes that segment away (#10016).
    back: Vec<((Vec2, Option<String>), Option<String>)>,
}

impl LineChain {
    /// The chain has drawn a segment since it started.
    pub fn drawn(&self) -> bool {
        self.curve.is_some()
    }

    /// Curve `id`, drawn from `start`, now ends the chain, with the pointer still on its end.
    pub fn placed(&mut self, id: &str, start: (Vec2, Option<String>)) {
        let mut back = std::mem::take(&mut self.back);
        back.push((start, self.curve.take()));
        *self = LineChain { curve: Some(id.to_string()), back, ..LineChain::default() };
    }
}

/// Undo can take away the segment a chain is drawing on from (#10016). The chain then goes back to
/// the end of the last segment still there, or to where it began (as lines: there is nothing to
/// be tangent to), and ends if that point has gone too. Clicking on from a point that no longer
/// exists would only be refused.
pub fn rejoin(app: &SolveApp, t: &mut Tool) {
    if t.cmd != LINE && !in_arc_mode(t) {
        return;
    }
    let Some((point, Some(current))) = t.pts.last().cloned() else { return };
    let Ok(state) = app.session.world_state() else { return };
    let Some(ss) = app.session.active_sketch.and_then(|id| state.sketch(id)) else { return };
    let at = |id: &str, point| chain_point(&ss.sketch, id, point);
    if at(&current, point).is_some() {
        return;
    }
    let mut back = std::mem::take(&mut t.chain.back);
    let mut to = None;
    while let Some(((point, id), curve)) = back.pop() {
        match id {
            None => to = Some(((point, None), curve)),
            Some(id) => match at(&id, point) {
                Some(point) => to = Some(((point, Some(id)), curve)),
                None => continue,
            },
        }
        break;
    }
    let (pts, curve) = to.map_or((Vec::new(), None), |(point, curve)| (vec![point], curve));
    if curve.is_none()
        && t.cmd != LINE
        && let Some(line) = Tool::for_command(LINE)
    {
        *t = line;
    }
    t.pts = pts;
    t.lined.clear();
    crate::sketch_dims::reset(t);
    t.chain = LineChain { curve, back, ..LineChain::default() };
}

/// A drawing snap has no point id until the command materializes it. Keep its picked position
/// while its source curves remain, including when Undo returns to the start of the chain.
/// Model-vertex snaps are resolved by the drawing command, not by the sketch's point lookup.
pub(crate) fn chain_point(sketch: &Sketch, id: &str, picked: Vec2) -> Option<Vec2> {
    if let Some(point) = sketch.resolve_point(id).and_then(|p| sketch.point(p)) {
        return Some(point);
    }
    let exists = if let Some(curve) = id.strip_prefix("mid:") {
        sketch.curve_index(curve).is_some()
    } else if let Some(snap) = id.strip_prefix("on:") {
        let (curve, _) = snap.rsplit_once(':')?;
        sketch.curve_index(curve).is_some()
    } else if let Some(snap) = id.strip_prefix("x:") {
        let (curves, _) = snap.rsplit_once(':')?;
        let (a, b) = curves.split_once('+')?;
        sketch.curve_index(a).is_some() && sketch.curve_index(b).is_some()
    } else {
        id.starts_with("vertex:")
    };
    exists.then_some(picked)
}

/// Whether the tool is a Line tool's chain drawing tangent arcs, not the Tangent Arc tool itself.
pub fn in_arc_mode(t: &Tool) -> bool {
    t.cmd == TANGENT_ARC && t.chain.curve.is_some()
}

/// Whether the tool has a chain to switch: a segment drawn, and nothing typed for the next one.
fn can_switch(t: &Tool) -> bool {
    (t.cmd == LINE || in_arc_mode(t)) && t.chain.curve.is_some() && t.pts.len() == 1 && !t.dims.iter().any(|b| b.locked)
}

/// Per frame, with `pointer` free over the view (nothing held, no camera move): notes where it has
/// been against the chain's last point, and switches after a rest there.
pub fn follow_pointer(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, pointer: Option<Pos2>) {
    if !app.preferences.line_hover_tangent_arc || !app.tool.as_ref().is_some_and(can_switch) {
        return;
    }
    if crate::sketch3d::active(app) || app.dialog.is_some() || crate::dim_view::editing() {
        return;
    }
    let screen = {
        let state = crate::open_meshing::session_world(&app.session);
        let plane = app.session.active_sketch.and_then(|s| state.sketch(s)).map(|ss| ss.plane);
        let last = app.tool.as_ref().and_then(|t| t.pts.first()).map(|p| p.0);
        plane.zip(last).and_then(|(plane, last)| proj.to_screen(plane.to_world(last)))
    };
    let now = ctx.input(|i| i.time);
    let Some(chain) = app.tool.as_mut().map(|t| &mut t.chain) else { return };
    let (Some(p), Some(point)) = (pointer, screen) else {
        chain.rest = None;
        return;
    };
    let off = p.distance(point);
    if off >= AWAY {
        chain.left = true;
        chain.back_to_lines = false;
    }
    if off > ON_POINT || !chain.left {
        chain.rest = None;
        return;
    }
    match chain.rest {
        Some((at, since)) if at.distance(p) <= STILL => {
            if now - since >= REST_SECONDS {
                switch(app);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(REST_SECONDS - (now - since) + 0.01));
            }
        }
        _ => {
            chain.rest = Some((p, now));
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(REST_SECONDS + 0.01));
        }
    }
}

/// Lines to tangent arcs, or back. The chain's point and curve go across; the pointer has to leave
/// the point before it can switch again.
fn switch(app: &mut SolveApp) {
    let Some(old) = app.tool.as_ref() else { return };
    let to_arc = old.cmd == LINE;
    let next = if to_arc { crate::sketch_tools::tool_for(TANGENT_ARC) } else { Tool::for_command(LINE) };
    let Some(mut next) = next else { return };
    next.pts = old.pts.clone();
    next.hover = old.hover.clone();
    next.chain = LineChain { curve: old.chain.curve.clone(), back_to_lines: !to_arc, back: old.chain.back.clone(), ..LineChain::default() };
    app.tool = Some(next);
    let hint = if to_arc { tr!(app, "ui.line_arc_hint").to_string() } else { crate::tools::hint(LINE) };
    app.set_tool_hint(hint);
}

/// Right-click or Esc while drawing tangent arcs: the chain ends as a line chain does, and the Line
/// tool stays out. False when the tool isn't that.
pub fn finish(app: &mut SolveApp) -> bool {
    if !app.tool.as_ref().is_some_and(in_arc_mode) {
        return false;
    }
    app.tool = Tool::for_command(LINE);
    app.set_tool_hint(crate::tools::hint(LINE));
    true
}

/// A click while drawing tangent arcs: the arc, by the tangent arc command, tangent to the chain's
/// last curve, its end the chain's new last point.
pub fn place_arc(app: &mut SolveApp, tool: &mut Tool, end: &(Vec2, Option<String>)) {
    let (Some(start), Some(curve)) = (tool.pts.first().and_then(|p| p.1.clone()), tool.chain.curve.clone()) else { return };
    // On an existing point the arc ends on that point, so an outline closes. The other snaps
    // (a midpoint, a place on a curve) name no point: their coordinates.
    let on_point = |id: &&String| {
        let state = crate::open_meshing::session_world(&app.session);
        app.session.active_sketch.and_then(|s| state.sketch(s)).is_some_and(|ss| ss.sketch.resolve_point(id).is_some())
    };
    let to = end.1.as_ref().filter(on_point).map_or_else(|| json!([end.0.x, end.0.y]), |id| json!(id));
    // A failure (the end straight ahead) has said why in the status line; the chain stays as it is.
    let made = crate::tools::draw(app, tool, json!({"start": start, "curve": curve, "end": to}));
    if let Some(id) = made.as_ref().ok().and_then(|v| v["curves"].get(0)).and_then(Value::as_str) {
        let drawn_from = tool.pts.first().cloned();
        tool.pts = vec![(end.0, Some(format!("{id}.end")))];
        if let Some(start) = drawn_from {
            tool.chain.placed(id, start);
        }
    }
}

/// The arc a click would make with the pointer at `hover`, for the preview.
pub fn preview_arc(sketch: &Sketch, t: &Tool, hover: Vec2) -> Option<Sketch> {
    let start = t.pts.first()?.1.as_deref()?;
    solidcraft_engine::cmd::tangent_arc_preview(sketch, t.chain.curve.as_deref()?, start, hover)
}

/// What the cursor says the next click makes (command, icon): while drawing tangent arcs, and just
/// after switching back to lines.
fn shown_mode(t: &Tool) -> Option<(&'static str, &'static str)> {
    if in_arc_mode(t) {
        Some((TANGENT_ARC, "arc_tangent"))
    } else if t.cmd == LINE && t.chain.back_to_lines {
        Some((LINE, "line"))
    } else {
        None
    }
}

/// The words next to the cursor, in the interface language.
pub(crate) fn shown_label(t: &Tool) -> Option<&'static str> {
    shown_mode(t).map(|(command, _)| solidcraft_ui_text::tr_command(command, crate::command_label(command)))
}

/// The label next to the cursor (below the point's coordinates).
pub fn paint_mode(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj) {
    let Some((command, icon)) = app.tool.as_ref().and_then(shown_mode) else { return };
    let Some(pointer) = ui.input(|i| i.pointer.hover_pos()).filter(|p| proj.rect.contains(*p)) else { return };
    let tk = solidcraft_theme::Tokens::view();
    let Some(label) = app.tool.as_ref().and_then(shown_label) else { return };
    let galley = painter.layout_no_wrap(label.to_string(), egui::FontId::proportional(tk.font_small), tk.text);
    let side = galley.size().y.max(14.0);
    let at = pointer + egui::vec2(16.0, 40.0);
    let icon_rect = egui::Rect::from_min_size(at, egui::vec2(side, side));
    let text_at = at + egui::vec2(side + 4.0, (side - galley.size().y) * 0.5);
    let chip = egui::Rect::from_min_max(at, at + egui::vec2(side + 4.0 + galley.size().x, side)).expand(3.0);
    painter.rect_filled(chip, tk.radius_sm, tk.panel);
    painter.rect_stroke(chip, tk.radius_sm, Stroke::new(1.0, tk.sketch_accent), egui::StrokeKind::Inside);
    crate::icons::paint_icon(painter, icon_rect, icon, 1.0);
    painter.galley(text_at, galley, tk.text);
    crate::scenario::publish_count("line_arc_mode_chip", if command == TANGENT_ARC { 1.0 } else { 2.0 });
}
