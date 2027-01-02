//! The Line tool's tangent arcs. Press on the chain's last point and drag: a tangent arc follows
//! the pointer, the release places it and the chain goes on as lines. With Preferences › Sketch
//! asking for it (#9489), a rest also switches: leave the chain's last point, come back and hold
//! the pointer still on it, and the chain draws arcs until the same again. While switched
//! the tool is `sketch.arc.tangent`, so the arc is that command's and whatever asks which tool is
//! out gets the true answer; [`LineChain`] is what makes it part of the chain.
//!
//! With the Line tool's option for it on (#41399), the way the pointer leaves the chain's last
//! point says how an arc starts: straight on is tangent to the last line, sideways is square to
//! it. Coming back onto the point drops that choice. Until the pointer has been on the point (a
//! click snapped to the grid lands beside it, and the palette is far off), the start follows the
//! pointer instead. `sketch.line.segment_kind` and the Sketch Palette's Draw row switch between
//! arcs and lines, until switched again or the chain ends. A deliberate pen shake, where its own
//! option is on, does the same as the Draw row, and works without that row too.

use cad_geom::arc_start::ArcStart;
use cad_values::Vec2;
use egui::{Pos2, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::Sketch;

use crate::SolveApp;
use crate::selection::SelInput;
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

#[derive(Clone, Debug, Default)]
pub(crate) struct PenWiggle {
    pub(crate) switched: bool,
    contact: Option<i64>,
    motion: solidcraft_pen_input::Wiggle,
    /// A pen hovering between taps: placing points by tapping, the shake comes in the air.
    hover: solidcraft_pen_input::Wiggle,
}

impl PenWiggle {
    pub(crate) fn switches(&mut self, e: &crate::input_sources::PointerEvent) -> usize {
        use crate::input_sources::{Phase, Source};
        if e.source != Source::Pen {
            return 0;
        }
        if e.phase == Phase::Down {
            // egui can paint another pass with the same platform frame.
            if self.contact == Some(e.id) && self.motion.latest_time().is_some_and(|last| e.sample.time <= last) {
                return 0;
            }
            *self = Self::default();
            self.contact = (e.on_canvas && e.buttons == 1 && e.button == Some(0)).then_some(e.id);
            // A press starts contact at its own sample; earlier history can be hovering.
            if self.contact.is_some() {
                self.motion.sample(e.sample.pos, e.sample.time);
            }
            return 0;
        }
        if self.contact.is_none() {
            if e.phase != Phase::Move || e.buttons != 0 || !e.on_canvas {
                self.hover = Default::default();
                return 0;
            }
            return e.coalesced.iter().chain(std::iter::once(&e.sample)).filter(|s| self.hover.sample(s.pos, s.time)).count();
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
            detected += usize::from(self.motion.sample(s.pos, s.time));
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

/// Whether the pen now moving is still finishing the shake that switched the chain.
fn finishing_shake(app: &SolveApp) -> bool {
    let wiggle = &app.viewport.pen_line_wiggle;
    app.pointers.frame().events.iter().any(|e| e.source == crate::input_sources::Source::Pen) && (wiggle.motion.settling() || wiggle.hover.settling())
}

/// Read the reported pen samples while the viewport owns a pen stroke, or while the pen hovers
/// between taps. A shake is the Draw row's switch where that row is offered, and the hold trigger's
/// otherwise, without needing the mouse hover preference.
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
        if can_choose_next(app) {
            choose_next(app, None);
        } else {
            switch(app);
        }
        // Nothing was pressed, so the label by the pen says that it is lines again.
        if let Some(t) = app.tool.as_mut() {
            t.chain.back_to_lines = t.cmd == LINE;
        }
        app.viewport.pen_line_wiggle.switched = true;
    }
    // A small shake stays inside the hold slop, and a pause after it must not end the stroke.
    if detected > 0 {
        crate::select_other::forget_hold(app);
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
    /// A press on the last point is being dragged into an arc.
    drag: Option<ArcDrag>,
    /// How the next arc leaves the last point.
    leaving: Leaving,
    /// The pointer and the view when `leaving` was last worked out.
    seen: Option<Seen>,
    /// The arcs were asked for by the Draw row or its command: they stay until that says lines, or
    /// the option that shows the row is turned off.
    asked: bool,
}

/// Where the pointer was (screen points), and in which view of the sketch.
#[derive(Clone, Copy, Debug)]
struct Seen {
    pointer: Pos2,
    cam: crate::Camera,
    rect: egui::Rect,
}

impl Seen {
    fn new(proj: &Proj, pointer: Pos2) -> Self {
        Seen { pointer, cam: proj.cam, rect: proj.rect }
    }
}

/// How the next arc leaves the chain's last point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaving {
    /// The pointer is on the point, and the way it leaves will say.
    OnPoint,
    /// The pointer hasn't been on the point: the start its place now gives, which moves with it.
    Following(ArcStart),
    /// The way the pointer left the point: it stays until the pointer comes back.
    Chosen(ArcStart),
}

impl Default for Leaving {
    /// Without the option this never changes: every arc is tangent.
    fn default() -> Self {
        Leaving::Following(ArcStart::Tangent)
    }
}

impl Leaving {
    /// The start an arc drawn now has. `None` on the point, where there is no arc.
    fn start(self) -> Option<ArcStart> {
        match self {
            Leaving::OnPoint => None,
            Leaving::Following(start) | Leaving::Chosen(start) => Some(start),
        }
    }
}

/// A press on the chain's last point that became a drag: the arc follows the pointer until the
/// release places it.
#[derive(Clone, Copy, Debug)]
struct ArcDrag {
    /// Where the press was (screen points).
    from: Pos2,
    /// The chain was drawing lines, and goes back to them once the arc is placed or dropped.
    lines: bool,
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
        *self = LineChain { curve: Some(id.to_string()), back, asked: self.asked, ..LineChain::default() };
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
    let (drag, asked) = (t.chain.drag, t.chain.asked);
    t.chain = LineChain { curve, back, drag, asked, ..LineChain::default() };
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
        id.starts_with("vertex:") || id.starts_with("sketch:")
    };
    exists.then_some(picked)
}

/// Whether the tool is a Line tool's chain drawing tangent arcs, not the Tangent Arc tool itself.
pub fn in_arc_mode(t: &Tool) -> bool {
    t.cmd == TANGENT_ARC && t.chain.curve.is_some()
}

/// Whether the one-segment pen stroke may draw with this tool: lines, and with the pen shake on the
/// chain's arcs too. With it off, a press on the last point drags an arc out ([`start_drag`]).
pub(crate) fn takes_pen_stroke(app: &SolveApp, t: &Tool) -> bool {
    t.cmd == LINE || (app.preferences.line_pen_shake_tangent_arc && in_arc_mode(t))
}

/// Whether the tool has a chain to switch: a segment drawn, and nothing typed for the next one.
pub(crate) fn can_switch(t: &Tool) -> bool {
    (t.cmd == LINE || in_arc_mode(t)) && t.chain.curve.is_some() && t.pts.len() == 1 && !t.dims.iter().any(|b| b.locked)
}

/// Only the last two segments of this chain count. A new line can also start
/// on the end of an older line in the sketch.
fn last_lines<'a>(t: &'a Tool, sk: &Sketch) -> Option<[&'a str; 2]> {
    use solidcraft_engine::sketch::CurveKind;
    let first = t.chain.back.last()?.1.as_deref()?;
    let last = t.chain.curve.as_deref()?;
    let line = |id: &str| {
        let c = sk.curves.get(sk.curve_index(id)?)?;
        if c.construction || c.centerline || c.infinite {
            return None;
        }
        let CurveKind::Line { a, b } = c.kind else { return None };
        Some(if c.reversed { (b, a) } else { (a, b) })
    };
    let (start, corner) = line(first)?;
    let (next, end) = line(last)?;
    let current = t.pts.last()?.1.as_deref()?;
    (corner == next && start != end && sk.resolve_point(current) == Some(end)).then_some([first, last])
}

pub(crate) fn can_round(app: &SolveApp) -> bool {
    let Some(t) = app.tool.as_ref().filter(|t| t.cmd == LINE && can_switch(t)) else { return false };
    if app.dialog.is_some() || dragging(app) || crate::sketch3d::active(app) || crate::dim_view::editing() {
        return false;
    }
    let state = crate::open_meshing::session_world(&app.session);
    app.session.active_sketch.and_then(|id| state.sketch(id)).and_then(|s| last_lines(t, &s.sketch)).is_some()
}

/// The Fillet window owns the paused Line tool. The fixed pair cannot be
/// replaced by a viewport pick, and neither a preview nor a trim adds a
/// segment to the chain's history.
#[derive(Clone, Debug)]
pub(crate) struct LineCorner {
    tool: Tool,
    inputs: [SelInput; 1],
    document: u64,
    sketch: u64,
    language: &'static str,
}

pub(crate) fn round_last(app: &mut SolveApp) {
    if !can_round(app) {
        return;
    }
    let Some(sketch) = app.session.active_sketch else { return };
    let Some(mut d) = crate::dialogs::Dialog::for_command(app, "sketch.fillet") else { return };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(lines) = app.tool.as_ref().and_then(|t| last_lines(t, &state.sketch(sketch)?.sketch)) else { return };
    let Some(mut input) = d.inputs.pop() else { return };
    input.items = lines.map(|id| solidcraft_engine::Sel::SketchCurve { id: id.to_string(), sketch: Some(sketch) }).into();
    let Some(tool) = app.tool.take() else { return };
    d.line_corner =
        Some(std::sync::Arc::new(LineCorner { tool, inputs: [input], document: app.session.uid, sketch, language: solidcraft_ui_text::language() }));
    crate::sketch_tools::clear_snap();
    crate::inference::clear();
    app.view_windows.start_tool_panel(app.docs.current_tab());
    app.dialog = Some(d);
}

impl LineCorner {
    fn current(&self, app: &SolveApp) -> bool {
        self.document == app.session.uid && Some(self.sketch) == app.session.active_sketch
    }

    pub(crate) fn inputs(&self, app: &SolveApp) -> Result<&[SelInput], String> {
        let state = crate::open_meshing::session_world(&app.session);
        if !self.current(app) || state.sketch(self.sketch).and_then(|s| last_lines(&self.tool, &s.sketch)).is_none() {
            return Err(tr!(app, "ui.line_round_changed").to_string());
        }
        if crate::sketch_modify_ui::picks_two_parallel_lines(app, &self.inputs) {
            return Err(tr!(app, "ui.line_round_straight").to_string());
        }
        Ok(&self.inputs)
    }

    /// Standalone Fillet can use up a whole leg or release its constraints.
    /// Check the actual transaction before it can replace the live sketch.
    pub(crate) fn check(&self, preview: &solidcraft_engine::Preview) -> Result<(), String> {
        let _language = solidcraft_ui_text::scope(self.language);
        let [reply] = preview.replies.as_slice() else { return Err(tr!("ui.line_round_changed").to_string()) };
        if reply.get("used_up_lines").is_some() {
            return Err(tr!("ui.line_round_smaller").to_string());
        }
        let end = self.tool.pts.last().and_then(|p| p.1.as_deref()).ok_or_else(|| tr!("ui.line_round_changed").to_string())?;
        let point = |state: &solidcraft_engine::doc::ModelState| state.sketch(self.sketch)?.sketch.point_by_ref(end).map(|p| p.pos);
        let unchanged =
            point(&preview.before).zip(point(&preview.after)).is_some_and(|(a, b)| a.dist(b) <= solidcraft_engine::sketch::ENDPOINT_JOIN_TOL);
        if !unchanged
            || reply.get("released").is_some()
            || reply.get("offset_released").is_some()
            || !matches!(reply.get("curves").and_then(Value::as_array).map(Vec::as_slice), Some([_]))
            || reply.pointer("/sketch/solved").and_then(Value::as_bool) != Some(true)
        {
            return Err(tr!("ui.line_round_preserve").to_string());
        }
        Ok(())
    }

    /// The regular preview shows the new arc and the two tangency points.
    /// Mark just the two pieces between those points and the old corner.
    pub(crate) fn paint_trim(&self, app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
        let Some(after) = app.preview.sketches.iter().find(|s| s.sketch.feature == self.sketch) else { return };
        let state = crate::open_meshing::session_world(&app.session);
        let Some(before) = state.sketch(self.sketch) else { return };
        let Some([first, last]) = last_lines(&self.tool, &before.sketch) else { return };
        let end = format!("{first}.end");
        let Some(corner) = before.sketch.point_by_ref(&end).and_then(|p| proj.to_screen(before.plane.to_world(p.pos))) else { return };
        let stroke = Stroke::new(2.5, solidcraft_theme::Tokens::get().preview_cut);
        for id in [end, format!("{last}.start")] {
            if let Some(to) = after.sketch.sketch.point_by_ref(&id).and_then(|p| proj.to_screen(after.sketch.plane.to_world(p.pos))) {
                painter.line_segment([corner, to], stroke);
            }
        }
    }

    pub(crate) fn resume(self: std::sync::Arc<Self>, app: &mut SolveApp) {
        if !self.current(app) || app.tool.is_some() {
            return;
        }
        let mut t = std::sync::Arc::unwrap_or_clone(self).tool;
        rejoin(app, &mut t);
        t.hover = None;
        t.lined.clear();
        t.chain.left = false;
        t.chain.rest = None;
        crate::sketch_dims::reset(&mut t);
        app.tool = Some(t);
        app.set_tool_hint(crate::tools::hint(LINE));
    }
}

/// Whether the chain can be switched between lines and arcs now: the option is on, and there is a
/// segment to go on from.
pub fn can_choose_next(app: &SolveApp) -> bool {
    app.preferences.line_arc_by_direction
        && app.session.active_sketch.is_some()
        && app.tool.as_ref().is_some_and(can_switch)
        && !dragging(app)
        && !crate::sketch3d::active(app)
        && app.dialog.is_none()
        && !crate::dim_view::editing()
}

/// `sketch.line.segment_kind` has run: switches the tool, and its reply says whether it did.
pub fn command_ran(app: &mut SolveApp, mut reply: Value) -> Value {
    let arc = reply.get("kind").and_then(Value::as_str).map(|kind| kind == "arc");
    let switched = choose_next(app, arc);
    if let Some(reply) = reply.as_object_mut() {
        reply.insert("switched".into(), json!(switched));
    }
    reply
}

/// The chain goes on with arcs, lines, or (`None`) the other of the two, until switched again.
/// Whether that changed anything.
fn choose_next(app: &mut SolveApp, arc: Option<bool>) -> bool {
    if !can_choose_next(app) {
        app.set_status(tr!(app, "ui.line_draw_none").to_string(), false);
        return false;
    }
    let arcs = app.tool.as_ref().is_some_and(in_arc_mode);
    let switched = arc != Some(arcs);
    if switched {
        switch(app);
    }
    // Arcs a rest or a drag began stay too, once asked for.
    if let Some(t) = app.tool.as_mut() {
        t.chain.back_to_lines = false;
        t.chain.asked = arc.unwrap_or(!arcs);
    }
    switched
}

/// The pointer is at `p`: going from the last point to off it chooses how the next arc starts,
/// and coming back drops that. Where the pointer hasn't been on the point, the start follows it.
/// Only the pointer's own moves in a view that stays as it is count: a zoom, a pan or an orbit
/// that takes the point away from the pointer, or brings it there, neither chooses nor drops.
pub fn follow_direction(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    let Some((before, last)) = app.tool.as_ref().filter(|t| in_arc_mode(t)).map(|t| (t.chain.leaving, t.chain.seen)) else { return };
    let by_direction = app.preferences.line_arc_by_direction;
    let on = last_point_on_screen(app, proj).is_some_and(|point| on_point(point, p));
    let still = last.is_some_and(|last| last.pointer == p);
    let same_view = last.is_some_and(|last| last.cam == proj.cam && last.rect == proj.rect);
    let start = || start_toward(app, proj, p).unwrap_or_default();
    let leaving = match before {
        _ if !by_direction => Leaving::default(),
        // The last swings of a shake go over the point and off it, and say nothing about the arc.
        _ if finishing_shake(app) => Leaving::Following(start()),
        Leaving::OnPoint if on => before,
        // The view took the point away: `seen` keeps the old view, so the next move is no way off.
        Leaving::OnPoint if still => return,
        _ if still => before,
        Leaving::Chosen(_) if !same_view => before,
        _ if on => Leaving::OnPoint,
        Leaving::Chosen(_) => before,
        Leaving::OnPoint if same_view => Leaving::Chosen(start()),
        Leaving::OnPoint | Leaving::Following(_) => Leaving::Following(start()),
    };
    if let Some(t) = app.tool.as_mut() {
        t.chain.leaving = leaving;
        t.chain.seen = by_direction.then(|| Seen::new(proj, p));
    }
}

/// The arc start nearest to the way from the chain's last point to the pointer at `p`.
fn start_toward(app: &SolveApp, proj: &Proj, p: Pos2) -> Option<ArcStart> {
    let to = crate::viewport::sketch_plane_cursor(app, proj, p)?;
    let t = app.tool.as_ref()?;
    let (start, curve) = (t.pts.first()?.1.as_deref()?, t.chain.curve.as_deref()?);
    let state = crate::open_meshing::session_world(&app.session);
    let ss = app.session.active_sketch.and_then(|s| state.sketch(s))?;
    solidcraft_engine::cmd::arc_start_toward(&ss.sketch, curve, start, to)
}

/// Per frame, with `pointer` free over the view (nothing held, no camera move): notes where it has
/// been against the chain's last point, and switches after a rest there. Arcs asked for by the Draw
/// row take no notice of a rest, and end when the option that shows the row is turned off, which
/// would leave nothing to go back to lines with.
pub fn follow_pointer(app: &mut SolveApp, ctx: &egui::Context, proj: &Proj, pointer: Option<Pos2>) {
    if app.tool.as_ref().is_some_and(|t| in_arc_mode(t) && t.chain.asked) {
        if !app.preferences.line_arc_by_direction && !dragging(app) {
            switch(app);
        }
        return;
    }
    if !app.preferences.line_hover_tangent_arc || !app.tool.as_ref().is_some_and(can_switch) {
        return;
    }
    if crate::sketch3d::active(app) || app.dialog.is_some() || crate::dim_view::editing() {
        return;
    }
    let screen = last_point_on_screen(app, proj);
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

/// Whether the pointer at `p` is on the point drawn at `point` (screen points).
fn on_point(point: Pos2, p: Pos2) -> bool {
    egui::Rect::from_center_size(point, egui::Vec2::splat(2.0 * ON_POINT)).contains(p)
}

/// Where the chain's last point is on screen.
fn last_point_on_screen(app: &SolveApp, proj: &Proj) -> Option<Pos2> {
    let state = crate::open_meshing::session_world(&app.session);
    let plane = app.session.active_sketch.and_then(|s| state.sketch(s)).map(|ss| ss.plane);
    let last = app.tool.as_ref().and_then(|t| t.pts.first()).map(|p| p.0);
    plane.zip(last).and_then(|(plane, last)| proj.to_screen(plane.to_world(last)))
}

/// A press of the tool at `press` has become a drag. On the chain's last point, with a segment
/// to be tangent to, it draws a tangent arc: true, and the drag is the arc's. Anywhere else it is
/// the click that moved on the way it always was (#2448): false.
pub fn start_drag(app: &mut SolveApp, proj: &Proj, press: Pos2) -> bool {
    if !app.tool.as_ref().is_some_and(can_switch) || crate::sketch3d::active(app) || app.dialog.is_some() || crate::dim_view::editing() {
        return false;
    }
    if !last_point_on_screen(app, proj).is_some_and(|point| on_point(point, press)) {
        return false;
    }
    let lines = app.tool.as_ref().is_some_and(|t| t.cmd == LINE);
    if lines {
        switch(app);
    }
    if let Some(t) = app.tool.as_mut() {
        t.chain.drag = Some(ArcDrag { from: press, lines });
        t.chain.back_to_lines = false;
    }
    leave_from_press(app, proj, press);
    let hint = if app.preferences.line_arc_by_direction { tr!(app, "ui.line_arc_direction_hint") } else { tr!(app, "ui.line_arc_drag_hint") };
    app.set_tool_hint(hint.to_string());
    true
}

/// The press at `press` was on the chain's last point, so an arc by direction leaves from it.
pub(crate) fn leave_from_press(app: &mut SolveApp, proj: &Proj, press: Pos2) {
    if app.preferences.line_arc_by_direction
        && let Some(t) = app.tool.as_mut().filter(|t| in_arc_mode(t))
    {
        t.chain.leaving = Leaving::OnPoint;
        t.chain.seen = Some(Seen::new(proj, press));
    }
}

/// Whether a press on the last point is being dragged into an arc.
pub fn dragging(app: &SolveApp) -> bool {
    app.tool.as_ref().is_some_and(|t| t.chain.drag.is_some())
}

/// The drag has reached `p`: the arc's end follows it. The arc carries on from the chain's last
/// segment, tangent to it, and bends toward the pointer's side.
pub fn drag_to(app: &mut SolveApp, proj: &Proj, p: Pos2, shift: bool) {
    crate::tools::on_hover(app, proj, p, shift);
}

/// The drag let go at `at` (`None`: outside the view): the arc ends there, unless the pointer came
/// back onto the point. A chain that was drawing lines goes back to them.
pub fn end_drag(app: &mut SolveApp, proj: &Proj, at: Option<Pos2>, shift: bool) {
    let Some(drag) = app.tool.as_mut().and_then(|t| t.chain.drag.take()) else { return };
    let before = app.status.clone();
    if let Some(p) = at.filter(|p| !on_point(drag.from, *p)) {
        crate::tools::on_hover(app, proj, p, shift);
        crate::tools::on_click(app, proj, p, shift);
    }
    // A refused arc (its end straight ahead) has said why: that stays in the status line.
    let refused = app.status.clone().filter(|s| s.2 && app.status != before);
    after_drag(app, drag);
    if let Some((text, _, _)) = refused {
        app.set_status(text, true);
    }
}

/// Back to the mode the drag started in, with the pointer counted as on the point.
fn after_drag(app: &mut SolveApp, drag: ArcDrag) {
    if drag.lines && app.tool.as_ref().is_some_and(in_arc_mode) {
        switch(app);
        if let Some(t) = app.tool.as_mut() {
            t.chain.back_to_lines = false;
        }
    } else if let Some(t) = app.tool.as_ref() {
        let hint = if in_arc_mode(t) { arc_hint(app) } else { crate::tools::hint(LINE) };
        app.set_tool_hint(hint);
    }
}

/// The status line's hint while the chain draws arcs.
fn arc_hint(app: &SolveApp) -> String {
    if app.preferences.line_arc_by_direction { tr!(app, "ui.line_arc_direction_hint").to_string() } else { tr!(app, "ui.line_arc_hint").to_string() }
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
    let hint = if to_arc { arc_hint(app) } else { crate::tools::hint(LINE) };
    app.set_tool_hint(hint);
}

/// Right-click or Esc while drawing tangent arcs: the chain ends as a line chain does, and the Line
/// tool stays out. False when the tool isn't that.
pub fn finish(app: &mut SolveApp) -> bool {
    // Dragging an arc out: Esc drops that arc only, and the chain goes on from its point.
    if let Some(drag) = app.tool.as_mut().and_then(|t| t.chain.drag.take()) {
        after_drag(app, drag);
        return true;
    }
    if !app.tool.as_ref().is_some_and(in_arc_mode) {
        return false;
    }
    app.tool = Tool::for_command(LINE);
    app.set_tool_hint(crate::tools::hint(LINE));
    true
}

/// The chain's last segment ends on the point its first began at: the outline is closed, and the
/// chain ends.
pub fn closed(app: &SolveApp, t: &Tool) -> bool {
    if t.cmd != LINE && !in_arc_mode(t) {
        return false;
    }
    let (Some(first), Some(last)) = (t.chain.back.get(1).and_then(|b| b.1.as_deref()), t.chain.curve.as_deref()) else { return false };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(sketch) = app.session.active_sketch.and_then(|s| state.sketch(s)).map(|ss| &ss.sketch) else { return false };
    let (Some(start), Some(end)) = (sketch.resolve_point(&format!("{first}.start")), sketch.resolve_point(&format!("{last}.end"))) else {
        return false;
    };
    // Two lines back onto the start only retrace the first: an outline of lines takes three.
    let segments = t.chain.back.iter().skip(1).filter_map(|b| b.1.as_deref()).chain([last]);
    let arc = segments.clone().any(|id| {
        sketch
            .curve_index(id)
            .and_then(|i| sketch.curves.get(i))
            .is_some_and(|c| !matches!(c.kind, solidcraft_engine::sketch::CurveKind::Line { .. }))
    });
    start == end && (arc || segments.count() >= 3)
}

/// A click while drawing tangent arcs: the arc, by the tangent arc command, tangent (or, by
/// direction, square) to the chain's last curve, its end the chain's new last point.
pub fn place_arc(app: &mut SolveApp, tool: &mut Tool, end: &(Vec2, Option<String>)) {
    let (Some(start), Some(curve)) = (tool.pts.first().and_then(|p| p.1.clone()), tool.chain.curve.clone()) else { return };
    // Still on the point: there is no arc yet, and the click draws nothing.
    let Some(leaves) = tool.chain.leaving.start() else { return };
    // On an existing point the arc ends on that point, so an outline closes. The other snaps
    // (a midpoint, a place on a curve) name no point: their coordinates.
    let on_point = |id: &&String| {
        let state = crate::open_meshing::session_world(&app.session);
        app.session.active_sketch.and_then(|s| state.sketch(s)).is_some_and(|ss| ss.sketch.resolve_point(id).is_some())
    };
    let to = end.1.as_ref().filter(on_point).map_or_else(|| json!([end.0.x, end.0.y]), |id| json!(id));
    // A failure (the end straight ahead) has said why in the status line; the chain stays as it is.
    let mut params = json!({"start": start, "curve": curve, "end": to});
    match leaves {
        ArcStart::Tangent => {}
        ArcStart::Left => params["direction"] = json!("left"),
        ArcStart::Right => params["direction"] = json!("right"),
    }
    let made = crate::tools::draw(app, tool, params);
    if let Some(id) = made.as_ref().ok().and_then(|v| v["curves"].get(0)).and_then(Value::as_str) {
        let drawn_from = tool.pts.first().cloned();
        tool.pts = vec![(end.0, Some(format!("{id}.end")))];
        if let Some(start) = drawn_from {
            tool.chain.placed(id, start);
        }
        // The outline is closed: the chain ends, and the Line tool waits for a new one.
        if closed(app, tool)
            && let Some(line) = Tool::for_command(LINE)
        {
            *tool = line;
            app.set_tool_hint(crate::tools::hint(LINE));
        }
    }
}

/// The arc a click would make with the pointer at `hover`, for the preview.
pub fn preview_arc(sketch: &Sketch, t: &Tool, hover: Vec2) -> Option<Sketch> {
    let start = t.pts.first()?.1.as_deref()?;
    let leaves = t.chain.leaving.start()?;
    solidcraft_engine::cmd::tangent_arc_preview(sketch, t.chain.curve.as_deref()?, start, leaves, hover)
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
    let (command, _) = shown_mode(t)?;
    Some(match t.chain.leaving.start() {
        None if command == TANGENT_ARC => tr!("ui.arc"),
        Some(ArcStart::Left | ArcStart::Right) if command == TANGENT_ARC => tr!("ui.line_arc_square"),
        _ => solidcraft_ui_text::tr_command(command, crate::command_label(command)),
    })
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
