//! Where MCP tool calls end up: a control-channel method call (`docs/control-protocol.md`).

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod remote;

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::schema::ParamCheck;
use solidcraft_engine::view::Guides;
use solidcraft_viewport::StandardView;

/// Structural inventory of a design's resource-visible items (bodies, sketches, features).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignStructure {
    pub bodies: Vec<String>,
    pub sketches: Vec<(u64, String)>,
    pub features: Vec<(u64, String)>,
}

/// Snapshot of the active design's identity, revision, and optional structural inventory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesignState {
    pub document_id: String,
    pub revision: u64,
    /// Present when the backend can inspect the design locally (`Headless`). When `None` (e.g. a
    /// bridged `Remote` queried via `document.revision`), any change to `(document_id, revision)`
    /// is conservatively treated as potentially changing the resource list as well.
    pub structure: Option<DesignStructure>,
}

impl DesignState {
    /// Parse a `document.revision` reply (`{"document_id": "...", "revision": N}`).
    pub fn from_revision_reply(v: &Value) -> Option<Self> {
        let document_id = v.get("document_id")?.as_str()?.to_owned();
        let revision = v.get("revision")?.as_u64()?;
        Some(Self { document_id, revision, structure: None })
    }
}

/// What the reply to the last command said of the design's revision (`revisions` beside `ok`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Revisions {
    /// The design's revision right before and right after the command ran. No `before` when the
    /// command was sent twice: its own first run may be what changed the design.
    Said { before: Option<u64>, after: u64 },
    /// A reply without them, from an app before the field or for a command it answers elsewhere;
    /// or a command refused here, never sent.
    Unsaid,
    /// No reply: the app may still be running the command.
    #[default]
    NoReply,
}

/// Outcome error from calling `engine.batch`: distinguishes an explicit `{"ok": false}`
/// reply (or pre-send unrun refusal) from a lost connection / bad reply where the app may have run.
pub enum BatchCallError {
    /// Explicit refusal from the app (`{"ok": false}`) or a pre-send unrun refusal.
    AppRefused(String),
    /// Transport failure or lost/malformed reply where the app may have run the call.
    Transport(String),
}

/// External design-change event pushed by a backend subscription (`control.subscribe`).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub enum ChangeEvent {
    /// The active design moved to `(document_id, revision)`.
    Changed(DesignState),
    /// Events were dropped on the wire; the caller should query `design_state()` once to resync.
    Resync,
    /// The subscription stream closed (for example because the desktop app quit or restarted).
    Closed,
}

/// Result of attempting to open a push subscription for external design changes.
#[cfg(not(target_arch = "wasm32"))]
pub enum SubscribeOutcome {
    /// Push subscription is active; `initial` holds the baseline reported by the handshake, and
    /// dropping `guard` closes the stream cleanly.
    Subscribed { initial: Option<DesignState>, guard: Box<dyn Send> },
    /// The backend does not support push subscriptions; fall back to `design_state()` polling.
    Unsupported,
    /// The backend endpoint is temporarily unreachable or busy; back off before retrying.
    Unavailable,
}

/// Something that answers control-channel methods: `engine.execute`, `engine.commands`,
/// `document.inspect`, `ui.help` (build metadata), `ui.view`, `ui.render`, `ui.screenshot`, `control.running`, and
/// `control.pending` (the result of a request that was still running when its call returned:
/// `{pending: what | null, done?, reply?, lost?, running_s?}`).
pub trait Backend {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;
    fn call_batch(&mut self, params: Value) -> Result<Value, BatchCallError> {
        self.call("engine.batch", params).map_err(|e| {
            if e.starts_with(NOT_RUNNING)
                || e.starts_with(STILL_RUNNING)
                || e.contains(REFUSED_UNRUN)
                || e.starts_with(solidcraft_control::NOT_RUN)
                || e.starts_with("cancelled:")
                || e.starts_with("stopped:")
                || e.starts_with("unknown method")
                || e.starts_with("engine.batch unavailable")
                || solidcraft_engine::panels::commands::structured_error(&e).is_some()
            {
                BatchCallError::AppRefused(e)
            } else {
                BatchCallError::Transport(e)
            }
        })
    }
    /// When this backend can switch between sessions, select one for the entire batch.
    fn batch_backend(&mut self) -> Option<&mut dyn Backend> {
        None
    }
    /// Whether this session supports `plugin.tools`. A remote backend asks the app's
    /// capabilities before sending this optional command; an older app gets no lookup.
    fn supports_plugin_tools(&mut self) -> bool {
        false
    }
    /// Whether model renders can include body labels. Bridged apps advertise this capability
    /// so older renderers cannot silently write an unlabelled picture to the requested path.
    fn supports_body_labels(&mut self) -> Result<bool, String> {
        Ok(true)
    }
    /// True when a real window is attached (`ui.screenshot` can capture it).
    fn has_ui(&self) -> bool;
    fn describe(&self) -> String;
    /// The open design's file, when this side knows it (its folder joins the agent's folders,
    /// see `vfs::PathScope::with_design`). A running app adds its own, so `Remote` says nothing.
    fn design_path(&self) -> Option<String> {
        None
    }
    /// Commands run in this process, on this thread (the kernel's time in them can be measured
    /// here, #1833).
    fn in_process(&self) -> bool {
        false
    }
    /// A line every tool result carries (a session that is not what the user expects).
    fn notice(&self) -> Option<String> {
        None
    }
    /// How calls are checked against their commands' typed contracts (`--param-check`): by the
    /// headless session, or for `Remote` by the app or before the call is sent to it.
    fn param_check(&self) -> ParamCheck {
        ParamCheck::Off
    }
    /// The output options the app's Preferences ask for (its `mcp.options` reply), for a backend
    /// bridged to the app. `Ok(None)`: nothing to ask (no app, or one from before the setting), so
    /// the server's own options decide; `Err`: the app could not answer now (not running, busy),
    /// ask again on a later call.
    fn app_options(&mut self) -> Result<Option<Value>, String> {
        Ok(None)
    }
    /// A bridge to the same app on a connection of its own, for a backend bridged to one: the
    /// server answers `running` on it while this backend is busy with a call (#14007), as the
    /// app answers `control.running` on any connection at once. `None`: nothing to ask apart
    /// (an in-process session answers only between calls).
    #[cfg(not(target_arch = "wasm32"))]
    fn side_channel(&self) -> Option<Remote> {
        None
    }
    /// Attach or clear a progress reporter for the active tool call (used by bridged waits such as
    /// `control.pending`). Default does nothing.
    fn set_progress(&mut self, _progress: Option<solidcraft_mcp_server::ProgressReporter>) {}
    /// Attach or clear an out-of-band cancellation flag for the active tool call
    /// (`notifications/cancelled`). Default does nothing.
    fn set_cancel_flag(&mut self, _cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>) {}
    /// Current active design identity, revision, and optional structural inventory, used to detect
    /// changes for MCP resource notifications. Returns `None` when unavailable.
    fn design_state(&mut self) -> Option<DesignState> {
        None
    }
    /// The design's revisions around the last [`Backend::call`], as the app said them with its
    /// reply. Nothing is known of a session in this process, which no one else edits.
    fn last_revisions(&self) -> Revisions {
        Revisions::NoReply
    }
    /// Whether ending this process would lose work held here: a design with changes not saved,
    /// or a render still running (`solidcraft_mcp_server::Tools::holds_work`). A bridge to the app
    /// holds none: the design is the app's.
    fn holds_work(&self) -> bool {
        false
    }
    /// The design as it is now, for a step's `delta`, worked out in the session itself
    /// (`solidcraft_engine::step_delta`). `None`: the design is elsewhere (a bridged app), and
    /// the delta reads it through the control channel instead.
    fn step_state(&mut self) -> Option<std::sync::Arc<solidcraft_engine::step_delta::StepState>> {
        None
    }
    /// Open a push subscription stream that delivers [`ChangeEvent`]s to `on_event` whenever the
    /// active design changes externally, avoiding periodic `document.revision` polling.
    #[cfg(not(target_arch = "wasm32"))]
    fn subscribe_changes(&mut self, _on_event: Box<dyn FnMut(ChangeEvent) + Send>) -> SubscribeOutcome {
        SubscribeOutcome::Unsupported
    }
    /// Close any open control connection held by this backend when the MCP session ends (#32652).
    fn disconnect(&mut self) {}
    /// Take a temporary internal checkpoint without evicting user-created milestone checkpoints.
    fn take_internal_checkpoint(&mut self) -> Option<u64> {
        let mut take = |params: Value| self.call("engine.execute", json!({"command": "edit.checkpoint", "params": params}));
        let taken = match take(json!({"internal": true, "held": true})) {
            // An older app that checks parameters strictly does not know the key and took none.
            Err(e) if e.contains("`held`") => take(json!({"internal": true})),
            taken => taken,
        };
        taken.ok().and_then(|v| v["checkpoint"].as_u64())
    }
    /// Snapshot the current camera/view before a temporary render so automatic feedback or
    /// `capture_views` does not alter the user's viewport camera.
    fn save_camera(&mut self) -> Option<Value> {
        if self.has_ui() { self.call("ui.camera", json!({})).ok() } else { None }
    }
    /// Restore a camera/view snapshot previously captured by [`Backend::save_camera`].
    fn restore_camera(&mut self, saved: Option<Value>) {
        if self.has_ui()
            && let Some(cam) = saved
        {
            let _ = self.call("ui.camera", cam);
        }
    }
}

/// How a tool error starts when a request is still running in the app after the wait: the
/// request was not cancelled and its reply waits on the connection; the `pending` tool gets it.
/// `batch` uses it to tell "still running" from "failed".
pub(crate) use solidcraft_control::STILL_RUNNING;

#[cfg(test)]
pub(crate) use remote::Waits;
#[cfg(not(target_arch = "wasm32"))]
pub use remote::{Auto, Remote};

/// How a tool error starts when no app listens at the bridged address. The agent reads it, and
/// `batch` uses it to tell "never sent" from "sent, reply lost".
pub(crate) const NOT_RUNNING: &str = "no SolidCraft app is listening at";

pub(crate) const BODY_LABELS_NOT_ADVERTISED: &str = "screenshot: the connected app does not advertise body labels; update it and try again";

pub(crate) const TRANSPARENT_NOT_ADVERTISED: &str = "screenshot: the connected app does not take `transparent`; update it and try again";
pub(crate) const PICTURE_SHOWN_NOT_ADVERTISED: &str = "screenshot: the connected app does not take `isolate`, `hide` and `opacity` for one picture; update it, or set them with browser.visibility and browser.opacity";

pub(crate) const THREADS_NOT_ADVERTISED: &str =
    "screenshot: the connected app does not take `threads: false` and would draw the thread marks; update it, or leave `threads` out";

/// What a call refused at the app's connection limit says (#10967): the app ran nothing, so
/// `batch` says that, not that the steps may have run.
pub(crate) const REFUSED_UNRUN: &str = "refused this call without running it";

/// An in-process headless session (no window). Its pictures of the model (`ui.render`, which the
/// `screenshot` tool uses) are drawn by the renderer the host installs ([`solidcraft_engine::capture`]):
/// `solidcraft-cli mcp` draws them on a GPU (a software GPU driver where there is no GPU), with the
/// CPU rasterizer as the last resort.
pub struct Headless {
    pub session: Session,
    /// Orientation for renders; the camera is refitted to the model every time.
    pub view: StandardView,
    /// Application layout persists across calls, outside Session/document undo.
    pub panels: solidcraft_engine::panels::PanelResult<solidcraft_engine::panels::commands::InMemoryPanelBackend>,
    /// The design as the last step's `delta` left it ([`Backend::step_state`]): the next one
    /// measures only the bodies that are not the very same as there.
    last_step: Option<std::sync::Arc<solidcraft_engine::step_delta::StepState>>,
    /// Set by the client's cancel of the call under way ([`Backend::set_cancel_flag`]).
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl Default for Headless {
    fn default() -> Self {
        Headless::new(Session::default())
    }
}

impl Headless {
    pub fn new(mut session: Session) -> Self {
        match solidcraft_engine::render::job::CpuHost::for_platform() {
            Ok(host) => {
                if let Err(e) = session.set_render_job_host(Some(host)) {
                    session.log.push(format!("image host unavailable: {e}"));
                }
            }
            Err(e) => session.log.push(format!("image host unavailable: {e}")),
        }
        Headless {
            session,
            view: StandardView::Iso,
            panels: solidcraft_engine::panels::commands::InMemoryPanelBackend::empty(),
            last_step: None,
            cancel: None,
        }
    }
    pub fn with_panels(mut self, panels: solidcraft_engine::panels::commands::InMemoryPanelBackend) -> Self {
        self.panels = Ok(panels);
        self
    }
    fn execute_command(&mut self, id: &str, params: &Value) -> Result<Value, String> {
        use solidcraft_engine::panels::commands;
        if commands::is_command(id) {
            self.panels.as_mut().map_err(|reason| commands::error_text(reason.clone()))?.execute(id, params).map_err(commands::error_text)
        } else {
            self.session.execute(id, params).map_err(|e| e.to_string())
        }
    }
    fn panel_sequence(&mut self, method: &str, p: &Value, steps: &[Value]) -> Result<Value, String> {
        use solidcraft_engine::panels::{Rule, commands, error};
        if steps.len() > 100_000 {
            return Err("script too long".into());
        }
        let rollback = p.get("rollback").and_then(Value::as_bool).unwrap_or(true);
        if method == "engine.batch"
            && let Some(refusal) = solidcraft_engine::batch_preflight::check(steps, self.session.param_check, &[])
        {
            return Ok(refusal.reply(steps.len(), rollback));
        }
        let panels = steps.iter().filter(|step| step_command(step).is_some_and(commands::is_command)).count();
        if method == "engine.batch" && rollback {
            if panels != steps.len() {
                return Err(commands::error_text(error(
                    Rule::Capability,
                    "atomic mixed document/layout batches are unavailable; use rollback:false or separate transactions",
                )));
            }
            return self.panels.as_mut().map_err(|reason| commands::error_text(reason.clone()))?.batch(steps).map_err(commands::error_text);
        }
        // A batch that goes through names the features it leaves failing (#24349).
        let failing_before = solidcraft_engine::batch_failing::Before::read(&self.session);
        let mut results = Vec::new();
        for (i, step) in steps.iter().enumerate() {
            let params = |step: &Value| if method == "engine.script" { script_params(p, step) } else { call_params(step) };
            let result = step_command(step).ok_or_else(|| "missing command".to_string()).and_then(|id| self.execute_command(id, &params(step)?));
            match result {
                Ok(result) => results.push(result),
                Err(error) if method == "engine.batch" => return Ok(commands::sequential_failure(i, step_command(step), error, results)),
                Err(error) => return Err(error),
            }
        }
        if method == "engine.batch" {
            Ok(failing_before.add_to(&self.session, json!({"completed":results.len(),"results":results,"undone":0})))
        } else {
            Ok(json!(results))
        }
    }
}

fn step_command(step: &Value) -> Option<&str> {
    step.get("command").or_else(|| step.get("id")).and_then(Value::as_str)
}

/// A call's or step's `params` as its command takes them: none is an empty object, and text or a
/// list is refused, as a script step's is.
fn call_params(step: &Value) -> Result<Value, String> {
    let params = solidcraft_engine::step_params(step).map_err(|e| e.to_string())?;
    Ok(if params.is_null() { json!({}) } else { params })
}

/// A script step's `params`, as [`call_params`] reads them, with what the script's `about` says
/// about its steps (`solidcraft_engine::script_step_params`, #34235).
fn script_params(script: &Value, step: &Value) -> Result<Value, String> {
    let params = solidcraft_engine::script_step_params(script, step).map_err(|e| e.to_string())?;
    Ok(if params.is_null() { json!({}) } else { params })
}

fn dim(p: &Value, k: &str, default: f64) -> u32 {
    p.get(k).and_then(Value::as_f64).filter(|x| x.is_finite()).unwrap_or(default).clamp(16.0, 4096.0) as u32
}

impl Headless {
    fn call_at_current_level(&mut self, method: &str, p: Value) -> Result<Value, String> {
        if matches!(method, "engine.execute" | "command") && step_command(&p).is_some_and(solidcraft_engine::panels::commands::is_command) {
            return self.execute_command(step_command(&p).unwrap_or_default(), &call_params(&p)?);
        }
        if matches!(method, "engine.script" | "engine.batch")
            && let Some(steps) = p
                .as_array()
                .or_else(|| p.get("commands").and_then(Value::as_array))
                .filter(|steps| steps.iter().any(|step| step_command(step).is_some_and(solidcraft_engine::panels::commands::is_command)))
        {
            return self.panel_sequence(method, &p, steps);
        }
        let s = &mut self.session;
        let str_p = |k: &str| p.get(k).and_then(Value::as_str);
        match method {
            "engine.execute" | "command" => {
                let id = str_p("command").ok_or("missing `command`")?;
                s.execute(id, &call_params(&p)?).map_err(|e| e.to_string())
            }
            "engine.script" => s.run_script(&p).map(Value::from).map_err(|e| e.to_string()),
            "engine.commands" => s.execute("engine.commands", &json!({})).map_err(|e| e.to_string()),
            "document.inspect" => s.execute("document.inspect", &p).map_err(|e| e.to_string()),
            "document.revision" => s.execute("document.revision", &p).map_err(|e| e.to_string()),
            "document.selection" => Ok(json!({"selection": solidcraft_engine::selection_context::selection_reply(s)})),
            "ui.help" if p.get("item").is_none_or(Value::is_null) => {
                Ok(json!({"version": env!("CARGO_PKG_VERSION"), "commit": solidcraft_engine::io::source_commit()}))
            }
            "ui.view" => {
                let v = str_p("view").unwrap_or("home");
                match v {
                    // Fit keeps the orientation, also of a camera `view.apply` chose.
                    "fit" => {
                        let b = solidcraft_engine::view::bounds(s).map_err(|e| e.to_string())?;
                        if let Some(c) = s.camera.as_mut() {
                            c.fit(&solidcraft_engine::render::view_bounds(&b));
                        }
                    }
                    _ => {
                        self.view = StandardView::parse(v).ok_or_else(|| format!("unknown view `{v}`"))?;
                        s.camera = None;
                    }
                }
                Ok(json!({"view": self.view}))
            }
            "ui.render" => {
                let labels = match p.get("labels").filter(|v| !v.is_null()) {
                    Some(v) if v.as_str() == Some("bodies") => true,
                    Some(_) => return Err("ui.render: `labels` must be \"bodies\"".into()),
                    None => false,
                };
                let (w, h) = (dim(&p, "width", 1280.0), dim(&p, "height", 800.0));
                // The camera `view.apply` chose, else the standard view framing the model.
                let cam = match s.camera {
                    Some(cam) => cam,
                    None => {
                        let mut cam = solidcraft_engine::view::home_camera(s).map_err(|e| e.to_string())?;
                        cam.set_view(self.view);
                        cam
                    }
                };
                // The grid and the axes are drawn unless the request leaves them out.
                let shown = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(true);
                let guides =
                    Guides { grid: shown("grid"), axes: shown("axes"), viewport_height_px: h, ladder: solidcraft_engine::view::GridLadder::DEFAULT };
                // Cosmetic thread marks are left out unless the request asks for them.
                let threads = match p.get("threads").filter(|v| !v.is_null()) {
                    Some(v) => v.as_bool().ok_or("ui.render: `threads` must be true or false")?,
                    None => false,
                };
                let path = str_p("path").ok_or("missing `path`")?;
                // A path outside the agent's folders is refused before anything is drawn.
                solidcraft_engine::io::vfs::check(path).map_err(|e| solidcraft_engine::io::vfs::named(path, &e))?;
                // Bodies this picture hides, isolates or fades: drawn from a copy, the design
                // and its undo history stay as they are.
                let shown = solidcraft_engine::view::picture_shown(s, &p).map_err(|e| e.to_string())?;
                let section = s.section.clone();
                let s = shown.as_ref().unwrap_or(s);
                let cam = match p.get("fit").and_then(Value::as_bool) {
                    Some(true) => solidcraft_engine::view::picture_fit(s, cam).map_err(|e| e.to_string())?,
                    _ => cam,
                };
                let mut scene = solidcraft_engine::view::scene_with_thread_markings(
                    s,
                    &cam,
                    &section,
                    solidcraft_engine::view::world_curve_parts,
                    &solidcraft_engine::view::Palette::DEFAULT,
                    guides,
                    threads,
                )
                .map_err(|e| e.to_string())?;
                // Drawn on the GPU by the renderer the host installed (`solidcraft-cli mcp`).
                use solidcraft_engine::capture;
                let transparent = p.get("transparent").and_then(Value::as_bool).unwrap_or(false);
                if transparent && labels {
                    return Err("ui.render: `transparent` and `labels` cannot be used together".into());
                }
                let (png, labels) = if labels {
                    let (png, labels) = capture::png_with_body_labels(s, &mut scene, &cam, w, h, false)?;
                    (png, Some(labels))
                } else if transparent {
                    (capture::png_transparent(&mut scene, &cam, w, h)?, None)
                } else {
                    (capture::png(&scene, &cam, w, h)?, None)
                };
                solidcraft_engine::io::vfs::write(path, &png.bytes).map_err(|e| solidcraft_engine::io::vfs::named(path, &e))?;
                let mut reply = json!({
                    "path": path,
                    "bytes": png.bytes.len(),
                    "width": w,
                    "height": h,
                    "renderer": png.renderer,
                    "warning": capture::warning(png.renderer),
                });
                if let Some(labels) = labels {
                    labels.write_to(&mut reply);
                }
                Ok(reply)
            }
            "ui.screenshot" => Err("no window in headless mode; use ui.render".into()),
            // Calls run here one at a time: none is running while this one is asked, and nothing
            // is ever left running.
            "control.running" => Ok(json!({"running": []})),
            "control.pending" => Ok(json!({"pending": null})),
            "control.cancel" => Err("nothing can be cancelled in headless mode: each call runs to its end before it returns".into()),
            other => Err(format!("unknown method `{other}`")),
        }
    }
}
impl Headless {
    fn call_headless(&mut self, method: &str, p: Value) -> Result<Value, String> {
        if let Some(doc) = p.get("document").filter(|v| !v.is_null()) {
            let matches_self = match doc {
                Value::String(s) => {
                    let s = s.trim();
                    !s.is_empty()
                        && (s == self.session.document_id
                            || s == self.session.doc.name
                            // The same file however its path is spelled, as the desktop app finds a tab.
                            || self.session.path.as_deref().is_some_and(|p| solidcraft_engine::io::vfs::same_file(p, s)))
                }
                _ => false,
            };
            if !matches_self {
                return Err("targeting another design via `document` requires the SolidCraft desktop app with open tabs".into());
            }
        }
        let own = self.session.param_check;
        if matches!(method, "engine.execute" | "command" | "engine.batch" | "engine.script")
            && let Some(value) = p.get("param_check")
        {
            self.session.param_check = value.as_str().and_then(ParamCheck::parse).ok_or("`param_check` must be off, warn or strict")?;
        }
        let reply = match self.cancel.clone().filter(|_| self.runs_plugin(method, &p)) {
            Some(cancel) => cancellable(&cancel, || self.call_at_current_level(method, p)),
            None => self.call_at_current_level(method, p),
        };
        self.session.param_check = own;
        reply
    }
    /// Whether the call runs or installs a plugin, alone or as one of its steps. A plugin has no
    /// time limit, so the client's cancel is what ends one that never does.
    fn runs_plugin(&self, method: &str, p: &Value) -> bool {
        let is_plugin = |step: &Value| {
            step_command(step)
                .and_then(|id| id.split_once('.'))
                .is_some_and(|(group, _)| group == "plugin" || self.session.plugin_state.packages.contains_key(group))
        };
        match method {
            "engine.execute" | "command" => is_plugin(p),
            "engine.batch" | "engine.script" => {
                p.as_array().or_else(|| p.get("commands").and_then(Value::as_array)).is_some_and(|steps| steps.iter().any(is_plugin))
            }
            _ => false,
        }
    }
}

/// Runs `call` so that it stops at its next check once `cancel` is set: the flag is looked at beside
/// it, as the call itself may never return.
#[cfg(not(target_arch = "wasm32"))]
fn cancellable<R>(cancel: &std::sync::atomic::AtomicBool, call: impl FnOnce() -> R) -> R {
    use solidcraft_engine::doc::progress::{Progress, watch};
    use std::sync::mpsc::RecvTimeoutError;
    let progress = std::sync::Arc::new(Progress::default());
    let (ended, wait) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let watched = progress.clone();
        let look = std::thread::Builder::new().name("mcp-cancel".into()).spawn_scoped(scope, move || {
            while wait.recv_timeout(std::time::Duration::from_millis(50)) == Err(RecvTimeoutError::Timeout) {
                // Asked again while a write that must finish is under way.
                if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                    watched.cancel();
                }
            }
        });
        // Without the thread the call runs as it always did, to its end.
        let reply = if look.is_ok() { watch(progress, call) } else { call() };
        drop(ended);
        reply
    })
}
#[cfg(target_arch = "wasm32")]
fn cancellable<R>(_cancel: &std::sync::atomic::AtomicBool, call: impl FnOnce() -> R) -> R {
    call()
}
impl Backend for Headless {
    fn set_cancel_flag(&mut self, cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>) {
        self.cancel = cancel;
    }
    fn supports_plugin_tools(&mut self) -> bool {
        true
    }
    fn call(&mut self, method: &str, p: Value) -> Result<Value, String> {
        self.call_headless(method, p)
    }
    fn call_batch(&mut self, params: Value) -> Result<Value, BatchCallError> {
        self.call_headless("engine.batch", params).map_err(BatchCallError::AppRefused)
    }
    fn has_ui(&self) -> bool {
        false
    }
    fn describe(&self) -> String {
        "headless in-process SolidCraft session".into()
    }
    fn design_path(&self) -> Option<String> {
        self.session.path.clone()
    }
    fn in_process(&self) -> bool {
        true
    }
    fn step_state(&mut self) -> Option<std::sync::Arc<solidcraft_engine::step_delta::StepState>> {
        let now = std::sync::Arc::new(solidcraft_engine::step_delta::StepState::take(&self.session, self.last_step.as_deref()));
        self.last_step = Some(now.clone());
        Some(now)
    }
    fn param_check(&self) -> ParamCheck {
        self.session.param_check
    }
    fn holds_work(&self) -> bool {
        let renders = self.session.render_queue_state();
        self.session.is_dirty() || renders.running > 0 || renders.waiting > 0 || renders.preparing
    }
    fn design_state(&mut self) -> Option<DesignState> {
        let revision = self.session.design_revision();
        let document_id = self.session.document_id.clone();
        let model = self.session.model.state();
        let bodies = model.bodies.iter().map(|b| b.name.clone()).collect();
        let sketches = model.sketches.iter().map(|sk| (sk.feature, sk.name.clone())).collect();
        let features = self.session.doc.features.iter().map(|f| (f.id, f.name.clone())).collect();
        Some(DesignState { document_id, revision, structure: Some(DesignStructure { bodies, sketches, features }) })
    }
    fn take_internal_checkpoint(&mut self) -> Option<u64> {
        Some(self.session.held_checkpoint())
    }
    fn save_camera(&mut self) -> Option<Value> {
        Some(json!({
            "view": self.view,
            "camera": self.session.camera,
        }))
    }
    fn restore_camera(&mut self, saved: Option<Value>) {
        let Some(saved) = saved else { return };
        if let Ok(view) = serde_json::from_value(saved["view"].clone()) {
            self.view = view;
        }
        self.session.camera = serde_json::from_value(saved["camera"].clone()).ok().flatten();
    }
}
