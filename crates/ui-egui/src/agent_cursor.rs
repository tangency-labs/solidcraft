//! The agent cursor (#35): a second, clearly marked pointer that acts out what an agent does
//! over the control channel or MCP. Before an `engine.execute` runs, the pointer glides to the
//! command's toolbar button (or its panel when the button sits in a drop-down) and clicks it,
//! with the command's name beside the pointer so a closed group still identifies the tool,
//! then glides to each pick in the parameters (faces, edges and points projected to the screen,
//! sketch points, the plane of a new sketch), and only then does the command run. The reply
//! waits for the animation, so an agent's timing stays honest. With "follow camera" on, a new
//! sketch turns the view to face it and finishing the sketch turns back. Pointer input the agent
//! sends itself (`ui.move`, `ui.click`, `ui.drag`, `ui.scroll`) moves the pointer too, as each
//! event reaches the app, and a press leaves a ripple.
//!
//! The show is bounded, whatever the request's size: besides the toolbar button the pointer
//! visits at most [`MAX_PICK_STOPS`] picks (a long point list is summarised by its first, middle
//! and last point on screen), and one request is acted out in at most [`TIME_BUDGET`] seconds
//! (the legs get shorter when there are many). An `engine.batch` is acted out the same way, as
//! one request: the toolbar buttons of a few of its commands, then the whole batch runs.
//!
//! The pointer is drawn by the app, so screen recordings capture it. It is off by default (View
//! settings on the navigation bar, or `ui.agent_cursor {show, speed, follow_camera}`); a call
//! with `"animate": false` skips it. After [`IDLE`] seconds in which the agent did nothing it
//! fades out, so it doesn't sit in the model looking busy (#34396); never while a request of the
//! agent is still running or computing. At the agent's next action it is back where it was.

use solidcraft_engine::geom::prelude::*;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use cad_values::{Vec2, Vec3};
use egui::{Pos2, Stroke, pos2, vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::SolveApp;
use crate::control::ControlResponse;
use crate::control_job::Ticket;

/// How fast the pointer moves: 1× to 5×, or Instant (no animation: the command runs at once
/// and the pointer jumps to where it acted, with a click ripple). Saved and sent as a number,
/// or "instant"; the old "slow" and "normal" read as 1×.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Speed {
    Times(f64),
    Instant,
}

impl Default for Speed {
    fn default() -> Self {
        Speed::Times(1.0)
    }
}

impl Speed {
    /// From a number (1–5) or a name ("instant"; "slow" and "normal" are 1×).
    pub fn from_value(v: &Value) -> Option<Speed> {
        match v {
            Value::Number(n) => n.as_f64().filter(|x| x.is_finite() && (1.0..=5.0).contains(x)).map(Speed::Times),
            Value::String(s) => match s.to_ascii_lowercase().as_str() {
                "instant" => Some(Speed::Instant),
                "slow" | "normal" => Some(Speed::Times(1.0)),
                "fast" => Some(Speed::Times(2.0)),
                _ => None,
            },
            _ => None,
        }
    }
    pub fn label(self) -> String {
        match self {
            Speed::Instant => "Instant".into(),
            Speed::Times(x) => {
                let s = format!("{x:.1}");
                format!("{}×", s.trim_end_matches(".0"))
            }
        }
    }
    /// Seconds to glide to a stop, and to click there.
    pub(crate) fn times(self) -> (f64, f64) {
        match self {
            Speed::Instant => (0.0, 0.0),
            Speed::Times(x) => {
                let x = x.clamp(1.0, 5.0);
                (0.45 / x, 0.25 / x)
            }
        }
    }
}

impl Serialize for Speed {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Speed::Instant => s.serialize_str("instant"),
            Speed::Times(x) => s.serialize_f64(*x),
        }
    }
}

impl<'de> Deserialize<'de> for Speed {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        Ok(Speed::from_value(&v).unwrap_or_default())
    }
}

/// The speed as a slider: 1× to 5× in half steps, and Instant at the far right.
pub fn speed_slider(ui: &mut egui::Ui, speed: &mut Speed) -> egui::Response {
    let mut v = match *speed {
        Speed::Times(x) => x.clamp(1.0, 5.0),
        Speed::Instant => 5.5,
    };
    let r = crate::ui_kit::slider(
        ui,
        &mut v,
        1.0..=5.5,
        crate::ui_kit::Slider {
            step: Some(0.5),
            format: |v| if v > 5.25 { solidcraft_ui_text::tr_label("Instant").into() } else { format!("{v:.2}x") },
            ..Default::default()
        },
    );
    if r.changed() {
        *speed = if v > 5.25 { Speed::Instant } else { Speed::Times(v) };
    }
    r
}

/// The settings (kept with the other view settings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub show: bool,
    pub speed: Speed,
    pub follow_camera: bool,
}

/// A request held back while the pointer acts it out.
pub struct Job {
    method: String,
    params: Value,
    reply: Sender<ControlResponse>,
    /// Screen position, registry label and, for a pick on the model, its place in the world; kept
    /// together even when several commands share a panel.
    stops: VecDeque<(Pos2, &'static str, Option<Vec3>)>,
    chat_turn: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    app_only: bool,
    /// Seconds per glide and per click for this request (within [`TIME_BUDGET`] in all).
    glide: f64,
    click: f64,
    /// The leg under way: where it started and when.
    from: Pos2,
    started: f64,
    /// Clicked at the current stop (waiting out the click).
    clicked: bool,
    /// The command computing ahead off the window thread while the pointer glides (#1989): at
    /// its last stop the pointer waits for it, then the command runs and finds it in the cache.
    ahead: Option<crate::control_job::Ahead>,
    /// Its client may cancel it until it runs (`control.cancel`).
    ticket: Arc<Ticket>,
    /// Original request serial, preserved if handed back to a background tab on tab switch.
    serial: u64,
    /// The design in the window as it began ([`solidcraft_engine::Session::uid`]).
    session: u64,
}

/// An in-flight cursor job extracted when its owning tab moves to the background.
pub(crate) enum ExtractedChatJob {
    /// Already evaluating off-thread ahead of commit: moves into the tab's `chat_jobs.job`.
    Job(Box<crate::control_job::ControlJob>),
    /// Not yet evaluating off-thread: re-queued at the front of the tab's `chat_jobs.held`.
    Held(crate::control::ControlRequest),
}

/// The pointer's state.
#[derive(Default)]
pub struct AgentCursor {
    pub pos: Option<Pos2>,
    /// The pick on the model the pointer rests on: it follows the pick when the view turns.
    anchor: Option<Vec3>,
    job: Option<Job>,
    /// Click ripples: where and when.
    ripples: Vec<(Pos2, f64)>,
    /// The view before a followed sketch (restored when it finishes).
    saved_view: Option<solidcraft_viewport::Camera>,
    /// When the agent last acted or had a request running ([`SolveApp::now`], seconds).
    last_active: f64,
}

/// Seconds without the agent doing anything before the pointer fades out.
pub const IDLE: f64 = 60.0;
/// Seconds the fade takes.
const FADE: f64 = 0.5;

impl AgentCursor {
    /// How much of the pointer shows at `now`: all of it until [`IDLE`] seconds after the agent
    /// last acted, then less and less over [`FADE`] seconds, then none.
    pub fn shown(&self, now: f64) -> f32 {
        (1.0 - (now - self.last_active - IDLE) / FADE).clamp(0.0, 1.0) as f32
    }

    /// A request is being acted out (later requests wait behind it).
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Since when the pointer has waited at its last stop for its command to compute (ms), and
    /// the command.
    pub fn computing(&self) -> Option<(f64, String)> {
        self.job.as_ref().filter(|j| j.stops.is_empty()).and_then(|j| j.ahead.as_ref()).map(|a| (a.started, a.steps.shown()))
    }

    /// The steps of the command [`Self::computing`] reports.
    pub(crate) fn computing_steps(&self) -> Option<std::sync::Arc<crate::control_job::Steps>> {
        self.job.as_ref().filter(|j| j.stops.is_empty()).and_then(|j| j.ahead.as_ref()).map(|a| a.steps.clone())
    }

    /// The agent did something at `now`: a hidden pointer shows again, where it was.
    pub(crate) fn acted(&mut self, now: f64) {
        self.last_active = now;
    }

    /// Follow the pointer input an agent sends itself (`ui.move`, `ui.click`, `ui.drag`,
    /// `ui.scroll`), as it reaches the app: the pointer goes where the input lands, and a press
    /// leaves a ripple. A request being acted out keeps the pointer meanwhile.
    pub(crate) fn follow_input(&mut self, at: Pos2, press: bool, now: f64) {
        if self.job.is_some() {
            return;
        }
        self.pos = Some(at);
        self.anchor = None;
        self.acted(now);
        if press {
            self.ripples.push((at, now));
        }
    }

    /// Stop the request the pointer waits on: answered as stopped, nothing of it applied.
    pub(crate) fn stop(&mut self) -> Option<(Sender<ControlResponse>, String)> {
        self.computing()?;
        let job = self.job.take()?;
        job.ticket.stop();
        Some((job.reply, job.ahead.map(|a| a.label).unwrap_or_default()))
    }

    /// Extract an in-flight cursor job belonging to `turn` when its tab moves to the background,
    /// cancelling the visual glide so it never animates over the incoming tab while allowing the
    /// command itself to finish on the outgoing tab's session.
    pub(crate) fn take_chat_job(&mut self, turn: &Arc<std::sync::atomic::AtomicBool>) -> Option<ExtractedChatJob> {
        let matches = self.job.as_ref().and_then(|j| j.chat_turn.as_ref()).is_some_and(|t| Arc::ptr_eq(t, turn));
        if !matches {
            return None;
        }
        let job = self.job.take()?;
        self.anchor = None;
        self.saved_view = None;
        let mut params = job.params;
        if let Some(obj) = params.as_object_mut() {
            obj.insert("animate".into(), json!(false));
        }
        let req = crate::control::ControlRequest {
            method: job.method,
            params,
            reply: job.reply,
            started: Arc::new(std::sync::atomic::AtomicBool::new(job.ahead.is_some())),
            chat_turn: job.chat_turn,
            design_guard: None,
            // It goes on in the tab it leaves with.
            design: None,
            app_only: job.app_only,
            connection: None,
            ticket: job.ticket,
            serial: job.serial,
        };
        if let Some(ahead) = job.ahead {
            return Some(ExtractedChatJob::Job(Box::new(crate::control_job::ControlJob::from_ahead(req, ahead))));
        }
        if req.ticket.wait_again() {
            Some(ExtractedChatJob::Held(req))
        } else {
            let label = crate::agent_label::name(req.params.get("command").or(req.params.get("id")).and_then(Value::as_str).unwrap_or(&req.method))
                .chars()
                .take(128)
                .collect::<String>();
            let _ = req.reply.send(crate::control_job::stopped_reply(&label, false));
            None
        }
    }
}

/// Most picks the pointer visits for one command, besides its toolbar button. More are
/// summarised by evenly spaced ones (the first, the middle and the last of three).
pub const MAX_PICK_STOPS: usize = 3;

/// Most toolbar buttons the pointer visits for one `engine.batch` (of its distinct commands,
/// evenly spaced).
pub const MAX_BATCH_STOPS: usize = 4;

/// Longest the pointer may take to act out one request (a command or a whole batch), in
/// seconds, whatever its size: the app answers no other control request meanwhile.
pub const TIME_BUDGET: f64 = 1.5;

/// At most `n` of `items`, evenly spaced, keeping the first and (for two or more) the last.
fn summarise<T: Copy>(items: &[T], n: usize) -> Vec<T> {
    if items.len() <= n {
        return items.to_vec();
    }
    if n <= 1 {
        return items.iter().take(n).copied().collect();
    }
    let last = items.len() - 1;
    (0..n).filter_map(|i| items.get(i * last / (n - 1)).copied()).collect()
}

/// Seconds per glide and per click for `stops` stops at `speed`: the speed's own, shortened so
/// the whole request takes at most [`TIME_BUDGET`].
pub fn leg_times(speed: Speed, stops: usize) -> (f64, f64) {
    let (glide, click) = speed.times();
    let total = stops as f64 * (glide + click);
    if total > TIME_BUDGET {
        let k = TIME_BUDGET / total;
        (glide * k, click * k)
    } else {
        (glide, click)
    }
}

/// Keys whose [x, y, z] values are directions or amounts, not places to point at.
const NOT_PLACES: [&str; 14] =
    ["translate", "dir1", "dir2", "axis", "direction", "normal", "pull", "color", "x_dir", "y_dir", "scale", "values", "limits", "size"];

/// A command's toolbar button, or its panel when the button sits in a drop-down.
fn button(command: &str) -> Option<Pos2> {
    let spec = solidcraft_engine::find_command(command)?;
    crate::scenario::handle_at(&format!("toolbar:{}", spec.id))
        .or_else(|| crate::workspace::destination(spec).and_then(|(t, p)| crate::scenario::handle_at(&format!("panel:{t}:{p}"))))
}

/// Where the pointer goes for a command: its toolbar button (or its panel), then its picks on
/// screen, at most [`MAX_PICK_STOPS`] of them (each with its place in the world).
pub fn stops(app: &SolveApp, command: &str, params: &Value) -> Vec<(Pos2, Option<Vec3>)> {
    let mut out: Vec<_> = button(command).into_iter().map(|p| (p, None)).collect();
    let Some(rect) = app.viewport.rect else { return out };
    let proj = crate::viewport::projection(app, rect);
    let on_screen: Vec<_> =
        picks(app, command, params).into_iter().filter_map(|w| proj.to_screen(w).filter(|p| rect.contains(*p)).map(|p| (p, Some(w)))).collect();
    out.extend(summarise(&on_screen, MAX_PICK_STOPS));
    out
}

/// Where the pointer goes for an `engine.batch`: the toolbar buttons of its distinct commands, in
/// the order they first come, at most [`MAX_BATCH_STOPS`] of them.
pub fn batch_stops(steps: &[Value]) -> Vec<Pos2> {
    batch_targets(steps).into_iter().map(|(at, _)| at).collect()
}

fn batch_targets(steps: &[Value]) -> Vec<(Pos2, &'static str)> {
    let mut seen: Vec<&str> = Vec::new();
    for c in steps.iter().filter_map(crate::control::batch_step_command) {
        if !seen.contains(&c) {
            seen.push(c);
        }
    }
    let buttons: Vec<_> = seen.into_iter().filter_map(|c| Some((button(c)?, solidcraft_engine::find_command(c)?.label))).collect();
    summarise(&buttons, MAX_BATCH_STOPS)
}

/// The places a command's parameters pick, in the world: [x, y, z] points (faces, edges,
/// vertices, positions), active-sketch [x, y] points, and a new sketch's plane.
pub fn picks(app: &SolveApp, command: &str, params: &Value) -> Vec<Vec3> {
    if solidcraft_engine::panels::commands::is_command(command) {
        return Vec::new();
    }
    let id = solidcraft_engine::find_command(command).map_or(command, |c| c.id);
    let mut out = Vec::new();
    if id == "sketch.create"
        && let Some(n) = params.get("plane").and_then(Value::as_str)
        && let Some((_, _, q)) = crate::viewport::origin_planes(app).into_iter().find(|(name, _, _)| *name == n)
    {
        out.push((q[0] + q[1] + q[2] + q[3]) / 4.0);
    }
    let st = crate::open_meshing::session_world(&app.session);
    let sketch = app.session.active_sketch.and_then(|s| st.sketch(s)).map(|ss| ss.plane);
    walk(params, None, &mut |key, v| {
        let num = |i: usize| v.get(i).and_then(Value::as_f64).filter(|x| x.is_finite());
        let place = !key.is_some_and(|k| NOT_PLACES.contains(&k));
        match (v.as_array().map(Vec::len), num(0), num(1), num(2)) {
            (Some(3), Some(x), Some(y), Some(z)) if place => out.push(Vec3::new(x, y, z)),
            (Some(2), Some(x), Some(y), None) if place => {
                if let Some(pl) = &sketch {
                    out.push(pl.to_world(Vec2::new(x, y)));
                }
            }
            _ => {}
        }
    });
    // A profile feature without picks takes the profiles of the active (else the last) sketch:
    // point at them.
    if out.is_empty() && matches!(id, "solid.extrude" | "solid.revolve") {
        let ss =
            app.session.active_sketch.and_then(|s| st.sketch(s)).or_else(|| st.sketches.iter().rev().find(|s| !s.profiles.is_empty()).map(|s| &**s));
        if let Some(ss) = ss {
            out.extend(ss.profiles.iter().take(4).map(|p| ss.plane.to_world(p.region.interior_point())));
        }
    }
    out
}

/// Visit every value with the key it sits under (array items inherit their array's key).
fn walk<'a>(v: &'a Value, key: Option<&'a str>, f: &mut dyn FnMut(Option<&'a str>, &'a Value)) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                walk(x, Some(k.as_str()), f);
            }
        }
        Value::Array(a) => {
            // A point is a leaf; a list of points or other values is walked.
            if a.len() >= 2 && a.len() <= 3 && a.iter().all(Value::is_number) {
                f(key, v);
            } else {
                for x in a {
                    walk(x, key, f);
                }
            }
        }
        _ => {}
    }
}

/// Take over a control request when the pointer should act it out first: returns the request
/// back when it should simply run.
pub fn intercept(app: &mut SolveApp, req: &crate::control::ControlRequest) -> bool {
    let (method, params, reply) = (req.method.as_str(), &req.params, &req.reply);
    let ticket = &req.ticket;
    let s = app.ui.agent_cursor;
    // A design change of the agent's brings a hidden pointer back, acted out or not
    // (`"animate": false`, the Assistant's). A Plugins-menu run is the user's own.
    if matches!(method, "engine.execute" | "command" | "engine.batch")
        && !crate::control_job::is_read_only_request(req)
        && !crate::plugin_menu::is_menu_run(app, req.serial)
    {
        app.agent.acted(app.now);
    }
    if !s.show
        || app.agent.busy()
        || crate::control_job::is_read_only_request(req)
        || req.design_guard.is_some()
        || params.get("animate").and_then(Value::as_bool) == Some(false)
        || crate::control::request_scope_for_control(&app.session, req).is_err()
    {
        return false;
    }
    let (stops, off_thread): (VecDeque<_>, bool) = match method {
        "engine.execute" | "command" => {
            let Some(cmd) = params.get("command").or(params.get("id")).and_then(Value::as_str) else { return false };
            // External code is handed to its own transaction worker, never replayed synchronously
            // on the window thread by the cursor.
            if cmd.eq_ignore_ascii_case("plugin.run") {
                return false;
            }
            let spec = solidcraft_engine::find_command(cmd);
            let off_thread = cfg!(not(target_arch = "wasm32"))
                && app.apply_off_thread.is_some()
                && app.preferences.agent_off_thread
                && spec.is_some_and(|spec| crate::control_job::runs_whole(spec.id));
            let inner = params.get("params").cloned().unwrap_or(json!({}));
            let label = spec.map_or("", |c| c.label);
            let stops = stops(app, cmd, &inner).into_iter().map(|(at, world)| (at, label, world)).collect();
            (stops, off_thread)
        }
        // A batch is acted out as one request; one the app refuses is answered at once.
        "engine.batch" => match params.get("commands").and_then(Value::as_array) {
            Some(steps) if crate::control::batch_refusal(steps).is_none() => {
                (batch_targets(steps).into_iter().map(|(at, label)| (at, label, None)).collect(), false)
            }
            _ => return false,
        },
        _ => return false,
    };
    if s.speed == Speed::Instant || off_thread {
        // No animation: the command runs now (or whole on its worker, which is never replayed
        // synchronously on the window thread); the pointer jumps to where it acted.
        if let Some((last, _, world)) = stops.back() {
            app.agent.pos = Some(*last);
            app.agent.anchor = *world;
            app.agent.ripples.push((*last, app.now));
        }
        return false;
    }
    if stops.is_empty() {
        return false;
    }
    let from = app.cursor_start();
    // Computed ahead (a command or a batch's steps) while the pointer glides (#1989).
    let ahead = crate::control_job::Ahead::begin(app, req);
    ticket.computing(false);
    let (glide, click) = leg_times(s.speed, stops.len());
    app.agent.job = Some(Job {
        method: method.to_string(),
        params: params.clone(),
        reply: reply.clone(),
        chat_turn: req.chat_turn.clone(),
        app_only: req.app_only,
        stops,
        glide,
        click,
        from,
        started: app.now,
        clicked: false,
        ahead,
        ticket: ticket.clone(),
        serial: req.serial,
        session: app.session.uid,
    });
    true
}

impl SolveApp {
    /// Where the agent pointer starts: where it was, else the middle of the viewport.
    fn cursor_start(&self) -> Pos2 {
        self.agent.pos.or_else(|| self.viewport.rect.map(|r| r.center())).unwrap_or(pos2(600.0, 400.0))
    }
}

fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where the viewport draws a world point now, if it is projectable and inside the viewport.
fn on_screen(app: &SolveApp, w: Vec3) -> Option<Pos2> {
    let rect = app.viewport.rect?;
    crate::viewport::projection(app, rect).to_screen(w).filter(|p| rect.contains(*p))
}

/// Move the pointer along; when the last stop is clicked, run the held request and reply.
pub fn step(app: &mut SolveApp, ctx: &egui::Context) {
    let now = app.now;
    app.agent.ripples.retain(|(_, t)| now - t < 0.6);
    if !app.agent.ripples.is_empty() {
        ctx.request_repaint();
    }
    // A request of the agent still running or computing, acted out or not, keeps the pointer:
    // over the control channel or from the Assistant.
    if app.agent.job.is_some()
        || app.control_job.is_some()
        || !app.control_answering.is_empty()
        || app.chat_jobs.job.is_some()
        || !app.chat_jobs.answering.is_empty()
    {
        app.agent.acted(now);
    }
    // An idle window draws no frames: one is asked for when the fade is due, and each of the fade.
    if app.ui.agent_cursor.show && app.agent.pos.is_some() {
        let idle = now - app.agent.last_active;
        if idle < IDLE {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(IDLE - idle));
        } else if idle < IDLE + FADE {
            ctx.request_repaint();
        }
    }
    // The pick the pointer rests on or glides to, where the view draws it now (else it keeps its
    // last place).
    let held = match app.agent.job.as_ref().and_then(|j| j.stops.front()) {
        Some(stop) => stop.2,
        None => app.agent.anchor,
    };
    let held = held.and_then(|w| on_screen(app, w));
    let Some(job) = app.agent.job.as_mut() else {
        if let Some(p) = held {
            app.agent.pos = Some(p);
        }
        return;
    };
    if let (Some(p), Some(stop)) = (held, job.stops.front_mut()) {
        stop.0 = p;
    }
    if crate::control::chat_turn_cancelled(job.chat_turn.as_deref()) {
        if let Some(job) = app.agent.job.take() {
            let _ = job.reply.send(crate::control::cancelled_chat_response());
        }
        return;
    }
    // Cancelled by its client before it ran: requests behind it go on.
    if job.ticket.is_cancelled() {
        if let Some(job) = app.agent.job.take() {
            let _ = job.reply.send(crate::control_job::stopped_reply(&command_label(&job), false));
        }
        ctx.request_repaint();
        return;
    }
    // Another design came to the front, which the request is not for. An Assistant turn takes what
    // it does along or leaves it with its tab (`documents::switch`).
    if job.chat_turn.is_none() && job.session != app.session.uid {
        if let Some(job) = app.agent.job.take() {
            job.ticket.stop();
            let _ = job.reply.send(crate::control_job::design_replaced(&command_label(&job)));
        }
        ctx.request_repaint();
        return;
    }
    let (glide, click) = (job.glide, job.click);
    ctx.request_repaint();
    let Some(&(to, _, world)) = job.stops.front() else {
        // Waiting for the command to compute: the pointer stays on its pick.
        if let Some(p) = held {
            app.agent.pos = Some(p);
        }
        if ahead_is_in(app) {
            finish(app, ctx);
        }
        return;
    };
    let t = if glide > 0.0 { (now - job.started) / glide } else { 1.0 };
    if !job.clicked {
        let e = ease(t) as f32;
        app.agent.pos = Some(job.from + (to - job.from) * e);
        app.agent.anchor = None;
        if t >= 1.0 {
            job.clicked = true;
            job.started = now;
            app.agent.ripples.push((to, now));
        }
        return;
    }
    app.agent.pos = Some(to);
    if now - job.started >= click {
        job.stops.pop_front();
        // The pointer rests here once the request is done.
        app.agent.anchor = world;
        job.from = to;
        job.started = now;
        job.clicked = false;
        if job.stops.is_empty() && ahead_is_in(app) {
            finish(app, ctx);
        }
    }
}

/// The command a held request runs, as the toolbar names it (or its method).
fn command_label(job: &Job) -> String {
    match &job.ahead {
        Some(a) => a.label.clone(),
        None => crate::agent_label::name(job.params.get("command").or(job.params.get("id")).and_then(Value::as_str).unwrap_or(&job.method))
            .chars()
            .take(128)
            .collect(),
    }
}

/// The held request's evaluation ahead is in, for the design as it is now. One a person's edit
/// went past is computed again off the window thread (as for a [`crate::control_job::ControlJob`]),
/// so the run for real finds everything computed.
fn ahead_is_in(app: &mut SolveApp) -> bool {
    let Some(job) = app.agent.job.as_ref() else { return false };
    let Some(ahead) = job.ahead.as_ref() else { return true };
    if !ahead.finished() {
        return false;
    }
    if !ahead.stale(app) {
        return true;
    }
    let Some(again) = ahead.restart(app, &job.method, &job.params, job.chat_turn.is_some(), &job.ticket) else { return true };
    if let Some(job) = app.agent.job.as_mut() {
        job.ahead = Some(again);
    }
    false
}

/// Run the held request now (as a call without animation) and send its reply.
fn finish(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(job) = app.agent.job.take() else { return };
    if crate::control::chat_turn_cancelled(job.chat_turn.as_deref()) {
        let _ = job.reply.send(crate::control::cancelled_chat_response());
        return;
    }
    if !job.ticket.back() {
        let _ = job.reply.send(crate::control_job::stopped_reply(&command_label(&job), false));
        return;
    }
    let mut params = job.params;
    params["animate"] = json!(false);
    let cmd = params.get("command").or(params.get("id")).and_then(Value::as_str).unwrap_or_default().to_string();
    let id = solidcraft_engine::find_command(&cmd).map_or(cmd.clone(), |c| c.id.to_string());
    let follow = app.ui.agent_cursor.follow_camera;
    if follow && id == "sketch.create" {
        app.agent.saved_view = Some(app.cam);
    }
    let (mut req, _rx) = crate::control::ControlRequest::new(job.method, params);
    req.chat_turn = job.chat_turn;
    req.app_only = job.app_only;
    // What was computed ahead while the pointer glided is found rather than computed again here,
    // and the readings a batch starts with take the answers computed there.
    let run = |app: &mut SolveApp| match crate::control::handle(app, ctx, &req) {
        crate::control::Outcome::Done(v) => v,
        crate::control::Outcome::Screenshot { .. } | crate::control::Outcome::Deferred => json!({"ok": false, "error": "not a command"}),
    };
    let out = match job.ahead {
        Some(ahead) => app.run_with_ahead(ahead.kept, ahead.evaluated, ahead.answers, run),
        None => run(app),
    };
    let ran = out.get("ok").and_then(Value::as_bool).unwrap_or(false);
    if follow && ran {
        if id == "sketch.create" {
            crate::dialogs::look_at_sketch(app);
        } else if id == "sketch.finish"
            && let Some(cam) = app.agent.saved_view.take()
        {
            app.animate_to(cam);
        }
    }
    let _ = job.reply.send(out);
}

/// The pointer's colour: a violet no part of the UI uses.
use solidcraft_look::pointer::agent;

/// Draw the pointer, its "Agent" tag and the click ripples over everything.
pub fn paint(app: &SolveApp, ctx: &egui::Context) {
    if !app.ui.agent_cursor.show {
        return;
    }
    let Some(p) = app.agent.pos else { return };
    let shown = app.agent.shown(app.now);
    if shown <= 0.0 {
        return;
    }
    let mut painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("sc_agent_cursor")));
    painter.set_opacity(shown);
    for (at, t0) in &app.agent.ripples {
        let k = ((app.now - t0) / 0.6).clamp(0.0, 1.0) as f32;
        painter.circle_stroke(*at, 6.0 + 22.0 * k, Stroke::new(3.0 * (1.0 - k) + 0.5, agent().gamma_multiply(1.0 - k)));
    }
    solidcraft_look::pointer::paint(&painter, p);
    if let Some((_, label, _)) = app.agent.job.as_ref().and_then(|job| job.stops.front()).filter(|(_, label, _)| !label.is_empty()) {
        use crate::ui_kit::{Container, Surface};
        let t = solidcraft_theme::Tokens::get();
        Container::new(ctx, Surface::Popup)
            .area(egui::Id::unique("sc_agent_command"))
            .order(egui::Order::Debug)
            .fixed_pos(p + vec2(15.0, 42.0))
            .constrain(true)
            .interactable(false)
            .fade_in(false)
            .show(ctx, |ui| {
                let frame = Container::popup_frame(ui.style()).fill(t.overlay);
                Container::show_backing(ui, frame, |ui| {
                    ui.label(egui::RichText::new(solidcraft_ui_text::tr_label(label)).size(t.font_label).color(t.text));
                });
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;
    use cad_geom::det::DetMath;

    fn app() -> SolveApp {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let mut a = SolveApp::new(s, Services::default());
        a.viewport.rect = Some(egui::Rect::from_min_size(pos2(250.0, 120.0), vec2(1100.0, 760.0)));
        a.fit_view();
        a
    }

    #[test]
    fn picks_are_the_places_in_the_parameters() {
        let mut a = app();
        a.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
        // Points and lists of points, not directions or colours.
        let p = json!({"edges": [[20, 0, 20], [40, 15, 20]], "position": [5, 5, 20], "translate": [1, 2, 3], "color": [255, 0, 0], "radius": 2});
        let w = picks(&a, "solid.fillet", &p);
        assert_eq!(w.len(), 3, "{w:?}");
        assert!(w.contains(&Vec3::new(20.0, 0.0, 20.0)) && w.contains(&Vec3::new(5.0, 5.0, 20.0)));
        // A new sketch's origin plane is a place too (the middle of its square).
        assert_eq!(picks(&a, "sketch.create", &json!({"plane": "XY"})).len(), 1);
    }

    #[test]
    fn picks_land_where_the_viewport_draws_them() {
        let a = app();
        let rect = a.viewport.rect.unwrap();
        let proj = crate::viewport::projection(&a, rect);
        let at = Vec3::new(20.0, 15.0, 20.0);
        let s = stops(&a, "solid.hole", &json!({"position": [20, 15, 20], "diameter": 5}));
        let want = proj.to_screen(at).unwrap();
        assert!(s.iter().any(|(p, _)| p.distance(want) < 0.01), "{s:?} vs {want:?}");
        assert!(rect.contains(want));
        // Off-screen places are skipped rather than pointed at outside the view.
        assert!(stops(&a, "solid.hole", &json!({"position": [1e6, 0, 0]})).iter().all(|(p, _)| rect.contains(*p)));
    }

    /// A ring of points around the box's top, `n` of them, in active-sketch coordinates.
    fn ring(n: usize) -> Vec<[f64; 2]> {
        (0..n)
            .map(|i| {
                let t = i as f64 / n as f64 * std::f64::consts::TAU;
                [20.0 + 12.0 * t.det_cos(), 15.0 + 12.0 * t.det_sin()]
            })
            .collect()
    }

    /// A 720-point line is not acted out point by point (that took minutes): the pointer visits
    /// at most a few representative points.
    #[test]
    fn long_point_lists_are_summarised() {
        let mut a = app();
        a.session.execute("sketch.create", &json!({"plane": "XY"})).unwrap();
        let p = json!({"points": ring(720), "closed": true});
        assert!(picks(&a, "sketch.line", &p).len() >= 700, "every point is still a pick");
        let s = stops(&a, "sketch.line", &p);
        assert!(s.len() >= MAX_PICK_STOPS && s.len() <= 1 + MAX_PICK_STOPS, "{s:?}");
        // Few points are all visited.
        assert_eq!(stops(&a, "sketch.line", &json!({"points": ring(2)})).iter().filter(|(p, _)| a.viewport.rect.unwrap().contains(*p)).count(), 2);
        assert_eq!(summarise(&[1, 2, 3, 4, 5, 6, 7], 3), vec![1, 4, 7]);
        assert_eq!(summarise(&[1, 2], 3), vec![1, 2]);
        assert_eq!(summarise(&[1, 2, 3], 1), vec![1]);
        assert!(summarise(&[1, 2, 3], 0).is_empty());
    }

    /// However many stops, one request is acted out within the time budget; a short one keeps
    /// the speed's own pace.
    #[test]
    fn one_request_is_acted_out_within_the_time_budget() {
        for speed in [Speed::Times(1.0), Speed::Times(2.5), Speed::Times(5.0), Speed::Instant] {
            for n in 0..=12 {
                let (g, c) = leg_times(speed, n);
                assert!(n as f64 * (g + c) <= TIME_BUDGET + 1e-9, "{speed:?} {n}: {g} {c}");
                assert!(g >= 0.0 && c >= 0.0);
            }
        }
        assert_eq!(leg_times(Speed::Times(1.0), 1), Speed::Times(1.0).times());
        assert_eq!(leg_times(Speed::Times(5.0), 4), Speed::Times(5.0).times());
    }

    /// End to end: with the cursor shown, a 720-point line and a batch are each answered within
    /// the time budget (in frames of 1/60 s), and the batch runs instead of being refused.
    #[test]
    fn big_requests_and_batches_are_acted_out_quickly() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(h.call("ui.agent_cursor", json!({"show": true, "speed": 1}))["ok"], true);
        assert_eq!(h.call("engine.execute", json!({"command": "sketch.create", "params": {"plane": "XY"}}))["ok"], true);
        let most = (TIME_BUDGET * 60.0) as usize + 2 * (2 + MAX_PICK_STOPS) + 8;
        let (r, frames) = h.call_queued("engine.execute", json!({"command": "sketch.line", "params": {"points": ring(720), "closed": true}}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(frames <= most, "{frames} frames (at most {most})");
        assert_eq!(h.call("engine.execute", json!({"command": "sketch.finish"}))["ok"], true);
        let steps = json!([
            {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0]}},
            {"command": "solid.sphere", "params": {"radius": 3, "center": [80, 0, 0]}},
        ]);
        let (r, frames) = h.call_queued("engine.batch", json!({"commands": steps}));
        assert_eq!((&r["ok"], &r["result"]["completed"]), (&json!(true), &json!(2)), "{r}");
        assert!(frames <= most, "{frames} frames (at most {most})");
        // A batch the app refuses is answered at once, without a show.
        let (r, frames) = h.call_queued("engine.batch", json!({"commands": [{"command": "doc.open", "params": {"path": "x.solidcraft"}}]}));
        assert!(r["error"].as_str().is_some_and(|e| e.starts_with("engine.batch unavailable")), "{r}");
        assert!(frames <= 3, "{frames}");
    }

    #[test]
    fn a_command_in_a_closed_group_is_named_while_the_pointer_acts_it_out() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.agent_cursor", json!({"show": true, "speed": 1}));
        assert!(crate::scenario::handle_at("toolbar:solid.box").is_none());
        assert!(button("solid.box").is_some(), "the closed group is the pointer's target");
        let (req, rx) =
            crate::control::ControlRequest::new("engine.execute", json!({"command":"solid.box", "params":{"length":10,"width":10,"height":10}}));
        assert!(intercept(&mut h.app, &req));
        h.frames(3);
        assert!(h.widget("Box").is_some(), "the command must be identified before it executes");
        assert!(rx.try_recv().is_err());
        assert!(h.app.dialog.is_none(), "programmatic commands do not open interactive tools");
        h.frames(120);
        assert_eq!(rx.try_recv().unwrap()["ok"], true);
        assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 1);
        assert!(!h.app.agent.busy());
        assert!(h.widget("Box").is_none(), "the command label ends with the animation");
    }

    #[test]
    fn a_batch_names_each_command_even_when_they_share_a_closed_group() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.agent_cursor", json!({"show": true, "speed": 1}));
        assert_eq!(button("solid.box"), button("solid.sphere"));
        let params = json!({"commands":[
            {"command":"solid.box","params":{"length":10,"width":10,"height":10}},
            {"command":"solid.sphere","params":{"center":[30,0,0],"radius":3}}
        ]});
        let (req, rx) = crate::control::ControlRequest::new("engine.batch", params);
        assert!(intercept(&mut h.app, &req));
        let mut seen = Vec::new();
        for _ in 0..120 {
            h.frame();
            for label in ["Box", "Sphere"] {
                if h.widget(label).is_some() && seen.last() != Some(&label) {
                    seen.push(label);
                }
            }
            if !h.app.agent.busy() {
                break;
            }
        }
        assert_eq!(seen, ["Box", "Sphere"]);
        let reply = rx.try_recv().unwrap();
        assert_eq!(reply["result"]["completed"], 2, "{reply}");
        assert!(h.app.dialog.is_none());
        assert!(h.widget("Box").is_none() && h.widget("Sphere").is_none());
    }

    #[test]
    fn the_pointer_follows_the_agents_own_mouse_input() {
        let mut h = crate::scenario::Harness::new();
        // Hidden: control-channel input leaves the pointer alone.
        assert_eq!(h.call("ui.agent_cursor", json!({"show": false}))["ok"], true);
        h.call("ui.move", json!({"x": 300, "y": 300}));
        h.frames(2);
        assert_eq!(h.app.agent.pos, None);

        assert_eq!(h.call("ui.agent_cursor", json!({"show": true}))["ok"], true);
        h.call("ui.move", json!({"x": 420, "y": 380}));
        h.frames(2);
        assert_eq!(h.app.agent.pos, Some(pos2(420.0, 380.0)), "a move moves it");
        h.call("ui.click", json!({"x": 500, "y": 400, "button": "right"}));
        h.frames(4);
        assert_eq!(h.app.agent.pos, Some(pos2(500.0, 400.0)), "a click lands where it clicked");
        assert!(h.app.agent.ripples.iter().any(|(at, _)| *at == pos2(500.0, 400.0)), "and leaves a ripple");
        // A drag is followed (one step a frame) to where it is released.
        h.call("ui.drag", json!({"x0": 600, "y0": 300, "x1": 700, "y1": 360, "steps": 4}));
        h.frames(8);
        assert_eq!(h.app.agent.pos, Some(pos2(700.0, 360.0)));
    }

    /// A minute without the agent and the pointer fades out where it stopped, on an idle window
    /// too; the agent's next action brings it back from there (#34396).
    #[test]
    fn the_pointer_fades_after_a_minute_without_the_agent_and_comes_back_where_it_was() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(h.call("ui.agent_cursor", json!({"show": true}))["ok"], true);
        h.call("ui.move", json!({"x": 420, "y": 380}));
        h.frames(2);
        assert_eq!(h.app.agent.shown(h.app.now), 1.0);
        h.frames_at_rest(IDLE - 1.0, 0.01);
        assert_eq!(h.app.agent.shown(h.app.now), 1.0, "still there just before the minute is up");
        // Left alone, the window asks for the frames of the fade itself.
        h.frames_at_rest(2.0, 0.01);
        assert_eq!(h.app.agent.shown(h.app.now), 0.0, "gone after the minute and the fade");
        assert_eq!(h.app.agent.pos, Some(pos2(420.0, 380.0)), "it keeps its place");
        assert!(h.app.ui.agent_cursor.show, "the setting stays on");

        h.call("ui.click", json!({"x": 500, "y": 400}));
        h.frames(4);
        assert_eq!(h.app.agent.shown(h.app.now), 1.0, "back at the next action");
        assert_eq!(h.app.agent.pos, Some(pos2(500.0, 400.0)));
    }

    /// Any action of the agent's brings it back, not only pointer input: a key, text, or a design
    /// change it runs without acting it out.
    #[test]
    fn a_key_text_or_an_unanimated_command_brings_the_pointer_back() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(h.call("ui.agent_cursor", json!({"show": true}))["ok"], true);
        h.call("ui.move", json!({"x": 420, "y": 380}));
        h.frames(2);
        let gone = |h: &mut crate::scenario::Harness| {
            h.frames_at_rest(IDLE + 1.0, 0.01);
            assert_eq!(h.app.agent.shown(h.app.now), 0.0);
        };
        gone(&mut h);
        h.call("ui.key", json!({"key": "Escape"}));
        h.frames(2);
        assert_eq!(h.app.agent.shown(h.app.now), 1.0, "back at a key");
        assert_eq!(h.app.agent.pos, Some(pos2(420.0, 380.0)), "where it was");
        gone(&mut h);
        h.call("ui.text", json!({"text": "a"}));
        h.frames(2);
        assert_eq!(h.app.agent.shown(h.app.now), 1.0, "back at text");
        gone(&mut h);
        // The app hands every request to `intercept` first; this one it lets run as it is.
        let box10 = json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}, "animate": false});
        let (req, _rx) = crate::control::ControlRequest::new("engine.execute", box10.clone());
        assert!(!intercept(&mut h.app, &req));
        assert_eq!(h.call("engine.execute", box10)["ok"], true);
        h.frames(2);
        assert_eq!(h.app.agent.shown(h.app.now), 1.0, "back at a command not acted out");
    }

    /// However long a request of the agent takes, the pointer acting it out stays.
    #[test]
    fn the_pointer_stays_while_a_request_is_still_running() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(h.call("ui.agent_cursor", json!({"show": true}))["ok"], true);
        let params = json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}});
        let (req, rx) = crate::control::ControlRequest::new("engine.execute", params);
        assert!(intercept(&mut h.app, &req));
        h.frames(2);
        assert!(h.app.agent.busy());
        // As if the agent had last done anything long ago: the running request counts as acting.
        h.app.agent.last_active = h.app.now - 10.0 * IDLE;
        h.frames(1);
        assert_eq!(h.app.agent.shown(h.app.now), 1.0);
        h.frames(120);
        assert_eq!(rx.try_recv().unwrap()["ok"], true);
        assert_eq!(h.app.agent.shown(h.app.now), 1.0, "and it is there when the request is done");
    }

    /// Acts out a command, then turns the view and draws a frame.
    fn rest_then_turn_view(h: &mut crate::scenario::Harness, params: Value) -> (Pos2, Pos2) {
        let (req, rx) = crate::control::ControlRequest::new("engine.execute", params);
        assert!(intercept(&mut h.app, &req));
        h.frames(120);
        assert_eq!(rx.try_recv().unwrap()["ok"], true);
        let before = h.app.agent.pos.unwrap();
        h.app.cam.orbit(150.0, 40.0);
        h.frames(2);
        (before, h.app.agent.pos.unwrap())
    }

    /// The person turns to another design while the pointer acts out a change: the change is not
    /// made in that one. It was, whether the request named its design or not (#42338).
    #[test]
    fn a_change_acted_out_never_lands_in_the_design_the_user_turned_to() {
        for (off_thread, named) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
            h.app.run("solid.box", boxed.clone()).unwrap();
            let first = h.app.session.document_id.clone();
            h.app.run("file.new", json!({"new_tab": true})).unwrap();
            h.app.run("solid.box", boxed.clone()).unwrap();
            crate::documents::switch(&mut h.app, 0);
            h.app.apply_off_thread = off_thread.then_some(std::time::Duration::ZERO);
            h.app.preferences.agent_off_thread = off_thread;
            assert_eq!(h.call("ui.agent_cursor", json!({"show": true, "speed": 1.0}))["ok"], true);
            h.frames(3);
            let (tx, rx) = std::sync::mpsc::channel();
            h.app.control_rx = Some(rx);
            let mut request = json!({"command": "solid.box", "params": boxed});
            if named {
                request["document"] = json!(first);
            }
            let (req, reply) = crate::control::ControlRequest::new("engine.execute", request);
            tx.send(req).unwrap();
            h.frame();
            assert!(h.app.agent.busy(), "the pointer acts it out");
            crate::documents::switch(&mut h.app, 1);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let got = loop {
                h.frame();
                if let Ok(v) = reply.try_recv() {
                    break v;
                }
                assert!(std::time::Instant::now() < deadline, "no answer");
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            let features: Vec<usize> = crate::documents::open_sessions(&h.app).into_iter().map(|s| s.doc.features.len()).collect();
            assert_eq!(features, [1, 1], "off thread {off_thread}, named {named}: {got}");
            assert_eq!(got["ok"], false, "{got}");
            assert!(got["error"].as_str().unwrap().contains("the design was replaced"), "{got}");
        }
    }

    #[test]
    fn the_pointer_stays_on_its_pick_when_the_view_turns() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.agent_cursor", json!({"show": true, "speed": 1}));
        let at = Vec3::new(10.0, 10.0, 10.0);
        let sphere = json!({"command": "solid.sphere", "params": {"center": [10, 10, 10], "radius": 3}});
        let (before, after) = rest_then_turn_view(&mut h, sphere);
        let rect = h.app.viewport.rect.unwrap();
        let want = crate::viewport::projection(&h.app, rect).to_screen(at).unwrap();
        assert!(after.distance(want) < 0.01, "{after:?} vs {want:?}");
        assert!(after.distance(before) > 1.0, "the view turned, so the pick moved: {before:?} -> {after:?}");

        // Turned while the pointer is still on its way, it arrives where the view now draws the pick.
        let at = Vec3::new(12.0, 8.0, 10.0);
        let (req, rx) =
            crate::control::ControlRequest::new("engine.execute", json!({"command": "solid.sphere", "params": {"center": [12, 8, 10], "radius": 3}}));
        assert!(intercept(&mut h.app, &req));
        h.frames(3);
        assert!(rx.try_recv().is_err(), "still on its way");
        h.app.cam.orbit(40.0, 10.0);
        h.frames(120);
        assert_eq!(rx.try_recv().unwrap()["ok"], true);
        let want = crate::viewport::projection(&h.app, rect).to_screen(at).unwrap();
        assert!(rect.contains(want), "the pick is still in the view: {want:?}");
        let arrived = h.app.agent.pos.unwrap();
        assert!(arrived.distance(want) < 0.01, "{arrived:?} vs {want:?}");

        // On a toolbar button (no pick) it stays at the button.
        let box_params = json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}});
        let (before, after) = rest_then_turn_view(&mut h, box_params);
        assert_eq!(before, after);
        // Pointer input the agent sends itself clears the anchor.
        h.call("ui.move", json!({"x": 420, "y": 380}));
        h.app.cam.orbit(50.0, 0.0);
        h.frames(2);
        assert_eq!(h.app.agent.pos, Some(pos2(420.0, 380.0)));
    }

    #[test]
    fn speeds_read_old_and_new_settings() {
        // Saved settings from before #79: slow and normal are 1×, instant stays.
        for (v, want) in [
            (json!("slow"), Speed::Times(1.0)),
            (json!("normal"), Speed::Times(1.0)),
            (json!("instant"), Speed::Instant),
            (json!(3), Speed::Times(3.0)),
        ] {
            assert_eq!(Speed::from_value(&v), Some(want), "{v}");
            let s: Settings = serde_json::from_value(json!({"show": true, "speed": v})).unwrap();
            assert_eq!(s.speed, want);
        }
        assert_eq!(Speed::from_value(&json!(9)), None);
        assert_eq!(serde_json::to_value(Speed::Instant).unwrap(), json!("instant"));
        assert_eq!(serde_json::to_value(Speed::Times(2.5)).unwrap(), json!(2.5));
        assert_eq!((Speed::Times(1.0).label(), Speed::Times(2.5).label(), Speed::Instant.label()), ("1×".into(), "2.5×".into(), "Instant".into()));
        // Faster glides take less time.
        assert!(Speed::Times(5.0).times().0 < Speed::Times(1.0).times().0);
    }

    /// Off-thread Import Mesh as Form queues no cursor job: the cursor's own run would read the file
    /// on the window thread.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn off_thread_mesh_import_as_form_queues_no_job() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.agent_off_thread = true;
        assert_eq!(h.call("ui.agent_cursor", json!({"show": true, "speed": 1}))["ok"], true);
        h.frames(3);
        crate::scenario::publish_handle("toolbar:form.mesh.import", pos2(50.0, 50.0));
        let (probe, _reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"command": "form.mesh.import", "params": {"path": "cage.obj"}}));
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        assert!(!intercept(&mut h.app, &probe) && !h.app.agent.busy());
        assert_eq!(h.app.agent.pos, Some(pos2(50.0, 50.0)), "the pointer still goes to the button");
        // Without a worker to run on, the cursor acts it out.
        h.app.apply_off_thread = None;
        assert!(intercept(&mut h.app, &probe) && h.app.agent.busy());
    }

    /// Off-thread `component.break_link` never queues a synchronous cursor `Job`, but still
    /// preserves cursor feedback (position, anchor, and click ripple) at both Instant and timed
    /// speeds while letting the off-thread worker take the request (#35347).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn off_thread_break_link_preserves_cursor_feedback_without_queuing_a_job() {
        for speed in [json!("instant"), json!(1)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            let part_path = h.dir.join("part.sc");
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"body_name": "Part", "length": 10, "width": 10, "height": 10})).unwrap();
            part.execute("file.save", &json!({"path": part_path})).unwrap();
            let inserted = h.app.run("component.insert_design", json!({"path": part_path, "name": "LinkedPart"})).unwrap();
            let comp = inserted["component"].as_u64().expect("inserted component id");
            h.app.session.settle_feature_checks(true);
            assert!(!h.app.session.provisional);
            assert_eq!(h.app.session.doc.links.len(), 1);

            h.app.ui.tab = "INSERT".into();
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            h.app.preferences.agent_off_thread = true;
            assert_eq!(h.call("ui.agent_cursor", json!({"show": true, "speed": &speed}))["ok"], true);
            h.frames(3);

            let want = button("component.break_link").expect("Break Link target is on the INSERT tab");
            h.app.agent.pos = None;
            h.app.agent.anchor = Some(Vec3::new(1.0, 2.0, 3.0));
            h.app.agent.ripples.clear();

            // Direct `intercept` check: updates cursor feedback and declines to queue a cursor Job.
            let (probe, _probe_reply) =
                crate::control::ControlRequest::new("engine.execute", json!({"command": "component.break_link", "params": {"component": comp}}));
            assert!(!intercept(&mut h.app, &probe), "off-thread break_link must not queue a cursor job at {speed}");
            assert!(!h.app.agent.busy(), "cursor must stay idle at {speed}");
            assert_eq!(h.app.agent.pos, Some(want), "cursor jumps to Break Link target at {speed}");
            assert_eq!(h.app.agent.anchor, None, "toolbar target clears previous world anchor at {speed}");
            assert_eq!(h.app.agent.ripples, [(want, h.app.now)], "click ripple emitted at {speed}");

            // Full dispatch check: control pipeline preserves cursor feedback and offloads to worker.
            h.app.agent.pos = None;
            h.app.agent.anchor = Some(Vec3::new(4.0, 5.0, 6.0));
            h.app.agent.ripples.clear();
            let (gate_tx, gate_rx) = std::sync::mpsc::channel();
            h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
            let (tx, rx) = std::sync::mpsc::channel();
            h.app.control_rx = Some(rx);
            let (req, reply) =
                crate::control::ControlRequest::new("engine.execute", json!({"command": "component.break_link", "params": {"component": comp}}));
            tx.send(req).unwrap();
            h.frame();

            assert!(!h.app.agent.busy(), "dispatch must not queue a cursor job at {speed}");
            assert_eq!(h.app.agent.pos, Some(want), "dispatch updates cursor position at {speed}");
            assert_eq!(h.app.agent.anchor, None, "dispatch clears previous world anchor at {speed}");
            assert!(
                h.app.agent.ripples.iter().any(|(at, _)| *at == want),
                "dispatch emits click ripple at Break Link target for {speed}: {:?}",
                h.app.agent.ripples
            );
            assert!(h.app.control_job.is_some(), "request offloaded to Break Link worker at {speed}");
            assert!(reply.try_recv().is_err(), "worker is gated off-thread at {speed}");

            h.app.apply_gate = None;
            let _ = gate_tx.send(());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            let got = loop {
                h.frame();
                if let Ok(v) = reply.try_recv() {
                    break v;
                }
                assert!(std::time::Instant::now() < deadline, "Break Link worker timed out at {speed}");
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            assert_eq!(got["ok"], true, "{got}");
            assert!(h.app.session.doc.links.is_empty(), "link broken off-thread at {speed}");
        }
    }
}
