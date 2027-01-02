//! `run_script`: TypeScript code mode over MCP (RFC #32260). An agent sends one script that builds
//! or edits a model with many commands, its own maths and loops, and checked expectations, instead
//! of hundreds of single calls.
//!
//! The script runs on `craft-script`'s TypeScript runtime (QuickJS-NG, types blanked by oxc) on a
//! worker thread, bound to the command registry by `solidcraft_engine::script_api`. Every command
//! it calls comes back to this thread and runs as a `batch` step runs: the same refusals, the same
//! parameter check, the same `engine.execute`. This is checked code mode:
//!
//! - each step that can change geometry gets a delta (bodies added, removed and changed, the
//!   total, `valid` and its `problems`), and the reply lists them with the script line of each;
//! - a step may carry expectations (`solid.extrude({...}, {expect: {bodies: 1, volume_mm3}})`), and
//!   `expect({...})` checks the design anywhere;
//! - the run stops at the first wrong step: a command that fails and is not caught, a step whose
//!   expectation does not hold, or a step that leaves the design invalid (a feature that fails now
//!   and did not before, a body that no longer encloses a volume). Expectations and invalid steps
//!   can't be caught by the script. The reply names the step, its line and command, and why.
//!
//! Before the first command the design is checkpointed. A failed script goes back to the
//! checkpoint (unless `rollback: false`), and a `dry_run` always does, after measuring: it returns
//! the steps and their deltas and leaves the design as it was. A dry run never writes a file: any
//! command outside the open design (files, documents, app settings, plugins) is refused in it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use craft_script::ts::{TS_CEILING, TsLimits, TsRuntime};
use craft_script::{Call, CancelReason, HostError, Outcome, Run, ScriptError};
use serde_json::{Map, Value, json};
use solidcraft_engine::schema::ParamCheck;

use crate::Options;
use crate::backend::Backend;
use crate::own_steps::OwnSteps;
use crate::tools::{CallContext, Expect, Undo, evaluate_expect, exec_step, step_after, step_before, text_result};

/// The script's thread: QuickJS's stack limit sits well inside it.
const WORKER_STACK: usize = 16 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(50);

/// What the script's thread asks this one to do.
enum Request {
    Command { id: String, params: Value, options: Option<Value>, line: Option<usize>, reply: mpsc::SyncSender<Result<Value, HostError>> },
    Expect { expectation: Value, line: Option<usize>, reply: mpsc::SyncSender<Result<Value, HostError>> },
}

/// The script's side of the channel: every call is answered on the MCP thread.
struct ChannelHost {
    tx: Mutex<mpsc::Sender<Request>>,
}

impl ChannelHost {
    fn ask(&self, make: impl FnOnce(mpsc::SyncSender<Result<Value, HostError>>) -> Request) -> Result<Value, HostError> {
        let (reply, answer) = mpsc::sync_channel(1);
        let gone = || HostError::Refused { kind: "stopped".into(), message: "the MCP server stopped answering the script".into() };
        self.tx.lock().map_err(|_| gone())?.send(make(reply)).map_err(|_| gone())?;
        answer.recv().map_err(|_| gone())?
    }
}

impl solidcraft_engine::script_api::ScriptHost for ChannelHost {
    fn command(&self, call: &Call<'_>, id: &str, params: Value, options: Option<Value>) -> Result<Value, HostError> {
        let line = call.position.map(|p| p.0);
        self.ask(|reply| Request::Command { id: id.to_owned(), params, options, line, reply })
    }

    fn expect(&self, call: &Call<'_>, expectation: Value) -> Result<Value, HostError> {
        let line = call.position.map(|p| p.0);
        self.ask(|reply| Request::Expect { expectation, line, reply })
    }
}

/// Commands a script can't run. Leaving the tab or touching the checkpoints would take the design
/// out from under the rollback; in a dry run, anything outside the open design.
fn refusal(id: &str, params: &Value, dry_run: bool) -> Option<String> {
    let c = solidcraft_engine::find_command(id)?.id;
    if matches!(c, "component.edit_in_place" | "component.finish_edit" | "edit.checkpoint" | "edit.restore_checkpoint") {
        return Some(format!("`{c}` can't run inside a script"));
    }
    if matches!(
        c,
        "view.next_tab" | "view.previous_tab" | "document.activate" | "document.close" | "doc.open" | "doc.new" | "file.import" | "file.new"
    ) || c.starts_with("tab.")
        || c.starts_with("panel.")
        || c.starts_with("layout.")
    {
        return Some(format!("`{c}` changes tabs or the window's layout, which a rollback can't undo: run it on its own"));
    }
    if dry_run {
        // batch's own list of what writes files or acts outside the design, so the two dry runs
        // refuse the same commands; then whole families a plugin needs a permission for.
        if let Some(why) = crate::tools::dry_run_refusal(c, Some(params)) {
            return Some(format!("{why}: a dry run never writes; run the script without dry_run"));
        }
        if let Some(group) = solidcraft_engine::plugin::command_group_for(c, params) {
            return Some(format!("`{c}` reaches outside the open design ({group}), which a dry run never does: run the script without dry_run"));
        }
    }
    None
}

/// The parameter check a `batch` step gets.
fn contract(id: &str, params: &Value, in_process: bool, level: ParamCheck) -> Option<String> {
    let step = [json!({"command": id, "params": params})];
    let refusal = match (in_process, level) {
        (true, ParamCheck::Off) => solidcraft_engine::batch_preflight::check(&step, ParamCheck::Strict, &[]),
        (true, level) => solidcraft_engine::batch_preflight::check(&step, level, &[]),
        (false, ParamCheck::Off) => solidcraft_engine::batch_preflight::contracts(&step),
        (false, _) => None,
    };
    refusal.map(|r| r.error)
}

/// A command's error as the script sees it (`CommandError`, with `command` and `error.message`).
fn command_error(id: &str, message: String) -> HostError {
    HostError::Command { command: id.to_owned(), error: json!({"message": message}) }
}

/// The delta, shortened for the step list: the full one goes on the step that stopped the run.
fn brief(d: &Value) -> Value {
    let mut out = Map::new();
    let names = |k: &str| -> Option<Value> {
        let list = d["bodies"][k].as_array()?;
        let n: Vec<Value> = list.iter().map(|b| if b.is_string() { b.clone() } else { b["name"].clone() }).collect();
        (!n.is_empty()).then_some(Value::Array(n))
    };
    for (k, out_k) in [("added", "added"), ("removed", "removed"), ("changed", "changed")] {
        if let Some(v) = names(k) {
            out.insert(out_k.into(), v);
        }
    }
    for k in ["total", "valid", "problems", "warnings", "unavailable"] {
        match d.get(k) {
            Some(Value::Array(a)) if a.is_empty() => {}
            Some(v) if !v.is_null() => {
                out.insert(k.into(), v.clone());
            }
            _ => {}
        }
    }
    Value::Object(out)
}

/// What the run did, step by step, kept on the MCP thread.
#[derive(Default)]
struct Steps {
    /// Every command that ran, in order.
    ran: Vec<String>,
    /// One row per command that can change geometry: `{step, line, command, delta?, expectation?}`.
    rows: Vec<Value>,
    reads: usize,
    /// How many of them a rollback takes back, for the reply's `undone` ([`counts_as_undone`]).
    undoes: usize,
    /// Whether a non-read command reached execution, even if it failed after mutating session state.
    attempted_write: bool,
    /// The step that stopped the run, with why.
    failed: Option<Value>,
    /// Whether the last failed command was a pure read-only command (`is_pure_read`).
    failed_is_pure_read: bool,
    /// Whether any non-read command returned an error during execution (it may have mutated state).
    had_failed_write: bool,
    /// Whether anyone else changed the design between the steps.
    own: OwnSteps,
}

/// How `run_script` was asked to run.
struct Mode {
    dry_run: bool,
    deltas: bool,
    allow_invalid: bool,
    in_process: bool,
    level: ParamCheck,
}

/// One command call from the script.
struct Asked {
    id: String,
    params: Value,
    options: Option<Value>,
    line: Option<usize>,
}

/// One command from the script, run here.
fn command(
    b: &mut dyn Backend,
    mode: &Mode,
    steps: &mut Steps,
    last: &mut Option<crate::step_delta::Snapshot>,
    asked: Asked,
) -> Result<Value, HostError> {
    let Asked { id, params, options, line } = asked;
    let id = id.as_str();
    let step = steps.ran.len() + 1;
    let fail_row = |why: Value| json!({"step": step, "line": line, "command": id, "params": params, "why": why});
    if let Some(why) = refusal(id, &params, mode.dry_run) {
        steps.failed = Some(fail_row(json!(why)));
        steps.failed_is_pure_read = is_pure_read(id);
        return Err(command_error(id, why));
    }
    let expect = match &options {
        None => None,
        Some(o) => {
            let o = o.as_object().cloned().unwrap_or_default();
            if let Some(k) = o.keys().find(|k| k.as_str() != "expect") {
                steps.failed_is_pure_read = false;
                let k: String = k.chars().take(64).collect();
                return Err(HostError::failed(format!(
                    "{id}: unknown step option `{k}`; the step options are {{ expect: {{ volume_mm3?, tol?, bodies?, bbox? }} }}"
                )));
            }
            Expect::parse(&o).map_err(|e| {
                steps.failed_is_pure_read = false;
                HostError::failed(format!("{id}: {e}"))
            })?
        }
    };
    if let Some(why) = contract(id, &params, mode.in_process, mode.level) {
        let why = crate::tools::enrich_command_error(id, &params, why);
        steps.failed = Some(fail_row(json!(why)));
        steps.failed_is_pure_read = is_pure_read(id);
        return Err(command_error(id, why));
    }
    let changes = crate::step_delta::applies_to(id);
    let watch = mode.deltas && changes;
    if watch {
        step_before(b, last);
    } else if changes {
        // A step that changes geometry without a delta leaves the last read stale.
        *last = None;
    }
    // Mark before executing because commands such as `sketch.edit` can mutate session state
    // (closing an active sketch) before returning an error, and a JS catch clears `steps.failed`.
    steps.attempted_write |= !is_pure_read(id);
    let result = exec_step(b, id, params.clone(), mode.dry_run);
    steps.own.ran(b, id, result.is_ok());
    let reply = match result {
        Ok(r) => r,
        Err(e) => {
            steps.failed = Some(fail_row(json!(e)));
            steps.failed_is_pure_read = is_pure_read(id);
            steps.had_failed_write |= !is_pure_read(id);
            return Err(command_error(id, e));
        }
    };
    steps.ran.push(id.to_owned());
    steps.undoes += usize::from(counts_as_undone(id, &params));
    // A command error the script caught is not what stopped it.
    steps.failed = None;
    steps.failed_is_pure_read = false;
    if !changes {
        steps.reads += 1;
    }
    let mut row = json!({"step": step, "line": line, "command": id});
    let mut invalid = None;
    if watch {
        let (d, _) = step_after(b, last, id, &reply, 0.0);
        if d["valid"] == false && !mode.allow_invalid {
            invalid = Some(d.clone());
        }
        row["delta"] = brief(&d);
    }
    if let Some(e) = &expect {
        let expectation = evaluate_expect(b, e);
        let ok = expectation["ok"] == true;
        row["expectation"] = if ok { json!({"ok": true}) } else { expectation.clone() };
        if !ok {
            let mismatch: Vec<&str> = expectation["mismatch"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            steps.failed = Some(json!({"step": step, "line": line, "command": id, "why": "expectation", "expectation": expectation}));
            steps.rows.push(row);
            return Err(HostError::Refused {
                kind: "expectation".into(),
                message: format!("step {step} ({id}{}): the expectation does not hold: {}", at_line(line), mismatch.join("; ")),
            });
        }
    }
    if changes {
        steps.rows.push(row);
    }
    if let Some(d) = invalid {
        let problems: Vec<&str> = d["problems"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        steps.failed = Some(json!({"step": step, "line": line, "command": id, "why": "invalid", "delta": d}));
        return Err(HostError::Refused {
            kind: "invalid_step".into(),
            message: format!(
                "step {step} ({id}{}) left the design invalid: {} (pass allow_invalid: true to carry on past this)",
                at_line(line),
                problems.join("; ")
            ),
        });
    }
    Ok(reply)
}

fn at_line(line: Option<usize>) -> String {
    line.map(|l| format!(", line {l}")).unwrap_or_default()
}

/// `expect({...})` from the script: the design as it is now.
fn expect_now(b: &mut dyn Backend, steps: &mut Steps, expectation: Value, line: Option<usize>) -> Result<Value, HostError> {
    let mut a = Map::new();
    a.insert("expect".into(), expectation);
    let e = match Expect::parse(&a) {
        Ok(Some(e)) => e,
        Ok(None) => return Err(HostError::failed("expect: give volume_mm3, bodies or bbox")),
        Err(e) => return Err(HostError::failed(e)),
    };
    let result = evaluate_expect(b, &e);
    if result["ok"] == true {
        return Ok(json!({"ok": true, "measured": result["measured"]}));
    }
    let mismatch: Vec<&str> = result["mismatch"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let after = steps.ran.len();
    steps.failed = Some(json!({"after_step": after, "line": line, "why": "expectation", "expectation": result}));
    steps.failed_is_pure_read = false;
    Err(HostError::Refused {
        kind: "expectation".into(),
        message: format!("expect{}: the design does not match after step {after}: {}", at_line(line), mismatch.join("; ")),
    })
}

/// Run the script on a worker thread and answer its calls here, until it ends.
fn on_worker(
    b: &mut dyn Backend,
    ctx: &CallContext,
    mode: &Mode,
    limits: TsLimits,
    source: &str,
    steps: &mut Steps,
    printed: Arc<Mutex<String>>,
) -> Result<Outcome, ScriptError> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<Request>();
    let mut last: Option<crate::step_delta::Snapshot> = None;
    std::thread::scope(|scope| {
        let stop = cancelled.clone();
        let worker = std::thread::Builder::new().name("run_script".into()).stack_size(WORKER_STACK).spawn_scoped(scope, move || {
            let host = Arc::new(ChannelHost { tx: Mutex::new(tx) });
            let rt = TsRuntime::new(solidcraft_engine::script_api::profile(limits, host))
                .map_err(|e| ScriptError::Internal { message: format!("the script binding: {e}") })?;
            rt.run(source, &Run::new().stop_when(move || stop.load(Ordering::Relaxed)).keep_failed_output(printed))
        });
        let worker = match worker {
            Ok(w) => w,
            Err(e) => return Err(ScriptError::Internal { message: format!("could not start the script's thread: {e}") }),
        };
        loop {
            match rx.recv_timeout(POLL) {
                Ok(req) => {
                    if ctx.is_cancelled() {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                    match req {
                        Request::Command { id, params, options, line, reply } => {
                            let r = if cancelled.load(Ordering::Relaxed) {
                                Err(HostError::failed("cancelled"))
                            } else {
                                command(b, mode, steps, &mut last, Asked { id: id.clone(), params, options, line })
                            };
                            if ctx.is_cancelled() {
                                cancelled.store(true, Ordering::Relaxed);
                            }
                            if r.is_ok() {
                                let n = steps.ran.len();
                                ctx.report_progress(n as f64, None, Some(&format!("step {n}: {id}")));
                            }
                            let _ = reply.send(r);
                        }
                        Request::Expect { expectation, line, reply } => {
                            let r = if cancelled.load(Ordering::Relaxed) {
                                Err(HostError::failed("cancelled"))
                            } else {
                                expect_now(b, steps, expectation, line)
                            };
                            let _ = reply.send(r);
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if ctx.is_cancelled() {
                        cancelled.store(true, Ordering::Relaxed);
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        worker.join().unwrap_or_else(|_| Err(ScriptError::Internal { message: "the script's thread stopped unexpectedly".into() }))
    })
}

/// A run's error for the reply: its type, position, message, the command and its source line.
fn error_json(e: &ScriptError, source: &str, failed: Option<&Value>) -> Value {
    let mut v = serde_json::to_value(e).unwrap_or_else(|_| json!({}));
    v["message"] = json!(match e {
        // The command's own words, not its error object written out as JSON.
        ScriptError::Command { line, column, command, error } => {
            let detail = error.get("message").and_then(Value::as_str).map_or_else(|| error.to_string(), str::to_owned);
            let at = match (line, column) {
                (Some(l), Some(c)) => format!("line {l}, column {c}: "),
                (Some(l), None) => format!("line {l}: "),
                _ => String::new(),
            };
            format!("script failed: {at}{command} failed: {detail}")
        }
        ScriptError::Cancelled { reason: CancelReason::Deadline { .. } } => {
            format!("{e}; `timeout_ms` sets this limit, up to {}", TS_CEILING.wall_ms)
        }
        other => other.to_string(),
    });
    let line = v["line"].as_u64().or_else(|| failed.and_then(|f| f["line"].as_u64()));
    if let Some(l) = line {
        v["line"] = json!(l);
        if let Some(text) = source.lines().nth(l.saturating_sub(1) as usize) {
            v["source_line"] = json!(text.trim_end());
        }
    }
    v
}

fn flag(a: &Map<String, Value>, key: &str, default: bool) -> Result<bool, String> {
    match a.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(Value::String(t)) if t.trim().eq_ignore_ascii_case("true") => Ok(true),
        Some(Value::String(t)) if t.trim().eq_ignore_ascii_case("false") => Ok(false),
        Some(other) => Err(format!("run_script: `{key}` must be true or false (got {other}); example: {{\"{key}\": false}}")),
    }
}

/// The limits of one run: an agent's, with the wall time `timeout_ms` asks for.
fn limits(a: &Map<String, Value>) -> Result<TsLimits, String> {
    let agent = TsLimits::agent();
    let wall_ms = match a.get("timeout_ms") {
        None | Some(Value::Null) => return Ok(agent),
        Some(v) => v.as_u64(),
    };
    match wall_ms {
        Some(wall_ms) if (1..=TS_CEILING.wall_ms).contains(&wall_ms) => Ok(TsLimits { wall_ms, ..agent }),
        _ => Err(format!("run_script: `timeout_ms` must be a whole number of milliseconds from 1 to {}", TS_CEILING.wall_ms)),
    }
}

/// Whether `id` is explicitly declared read-only (`Effect::Read` and non-undoable), so running it
/// leaves the design and authoring state unchanged. Unknown commands and `.noundo()` edits such as
/// `edit.undo`, `edit.redo`, `sketch.edit`, or `sketch.finish` return `false` and keep rollback.
pub(crate) fn is_pure_read(id: &str) -> bool {
    solidcraft_engine::find_command(id).is_some_and(|spec| !spec.undoable && spec.effect == solidcraft_engine::plugin::Effect::Read)
}

/// Whether a rollback takes back what `id` with `params` did: any step with an undo step, and one
/// without that changes the design or what is being edited (`edit.undo`, `sketch.edit`). Not a
/// check that only reads: most have no [`is_pure_read`] declaration, so a rollback still follows
/// them, but there is nothing of theirs to undo.
fn counts_as_undone(id: &str, params: &Value) -> bool {
    use solidcraft_engine::control_pending::command_effect;
    crate::step_delta::applies_to(id) || (!is_pure_read(id) && command_effect(id, params) != solidcraft_control::Effect::ReadsOnly)
}

/// Whether a step's row says something to look at: it left the design invalid, its delta has a
/// problem or a warning or could not be measured, or its expectation did not hold.
fn needs_a_look(row: &Value) -> bool {
    let delta = &row["delta"];
    delta["valid"] == false || ["problems", "warnings", "unavailable"].iter().any(|k| !delta[*k].is_null()) || row["expectation"]["ok"] == false
}

/// `run_script {source, dry_run?, rollback?, rollback_on_read_error?, steps?, deltas?, report?, allow_invalid?, timeout_ms?}`.
pub(crate) fn run_script(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let Some(source) = a.get("source").and_then(Value::as_str) else {
        return text_result(&json!("run_script: `source` is required: the TypeScript, as text"), true, opts);
    };
    let read = || -> Result<(bool, bool, bool, bool, bool, bool, bool), String> {
        Ok((
            flag(a, "dry_run", false)?,
            flag(a, "rollback", true)?,
            flag(a, "rollback_on_read_error", true)?,
            flag(a, "steps", true)?,
            flag(a, "deltas", true)?,
            flag(a, "report", false)?,
            flag(a, "allow_invalid", false)?,
        ))
    };
    let (dry_run, rollback, rollback_on_read_error, list_steps, deltas, report, allow_invalid) = match read() {
        Ok(f) => f,
        Err(e) => return text_result(&json!(e), true, opts),
    };
    const ARGUMENTS: [&str; 10] =
        ["source", "dry_run", "rollback", "rollback_on_read_error", "steps", "deltas", "report", "allow_invalid", "timeout_ms", "document"];
    if let Some(k) = a.keys().find(|k| !ARGUMENTS.contains(&k.as_str())) {
        let k: String = k.chars().take(64).collect();
        return text_result(
            &json!(format!(
                "run_script: unknown argument `{k}`; it takes source, dry_run, rollback, rollback_on_read_error, steps, deltas, report, allow_invalid, timeout_ms"
            )),
            true,
            opts,
        );
    }
    let limits = match limits(a) {
        Ok(l) => l,
        Err(e) => return text_result(&json!(e), true, opts),
    };
    let b = if let Some(active) = b.batch_backend() { active } else { b };
    let mode = Mode { dry_run, deltas, allow_invalid, in_process: b.in_process(), level: b.param_check() };
    let before = report.then(|| crate::batch_report::Snapshot::take(b));
    let (start, own) = Undo::begin(b, &[]);
    let mut steps = Steps { own, ..Default::default() };
    let printed = Arc::new(Mutex::new(String::new()));
    let result = on_worker(b, ctx, &mode, limits, source, &mut steps, printed.clone());
    let commands = steps.ran.len().saturating_sub(steps.reads);
    let rollback_steps = steps.ran.iter().filter(|id| !is_pure_read(id)).count();
    let needs_rollback = rollback_steps > 0 || steps.attempted_write;
    if !list_steps {
        // The steps were checked all the same; `commands` counts them.
        steps.rows.retain(needs_a_look);
    }
    let mut reply = json!({"ok": result.is_ok(), "steps": steps.rows, "commands": commands, "reads": steps.reads});
    match &result {
        Ok(outcome) => {
            reply["value"] = outcome.value.clone();
            let output = outcome.output.trim_end();
            if !output.is_empty() {
                reply["output"] = json!(output);
            }
        }
        Err(e) => {
            // What the script had printed stays in the reply: a run stopped by its wall time or by a
            // failing step would else lose what its checks had already found.
            let printed = printed.lock().map(|p| p.trim_end().to_owned()).unwrap_or_default();
            if !printed.is_empty() {
                reply["output"] = json!(printed);
            }
            reply["error"] = error_json(e, source, steps.failed.as_ref());
            if let Some(f) = &steps.failed {
                reply["failed_step"] = f.clone();
            }
        }
    }
    if report {
        // A dry run's report describes the design as the script left it, before going back.
        crate::batch_report::attach(b, before.as_ref(), &mut reply);
    }
    let mut is_error = result.is_err();
    let skip_read_rollback = !dry_run
        && rollback
        && !rollback_on_read_error
        && !steps.had_failed_write
        && result.is_err()
        && steps.failed_is_pure_read
        && matches!(&result, Err(ScriptError::Command { command, .. }) if is_pure_read(command));
    let go_back = dry_run || (result.is_err() && rollback && !skip_read_rollback);
    if go_back && needs_rollback {
        // With nothing that remembers the design, a write that ran or failed halfway stays.
        let (went_back, undone, refused) = if matches!(start, Undo::None) { (false, 0, None) } else { start.rollback(b, steps.undoes, &steps.own) };
        reply["rolled_back"] = json!(went_back);
        reply["undone"] = json!(undone);
        if let Some(why) = refused {
            reply["rollback_refused"] = json!(why);
        }
        if !went_back {
            let changed: Vec<&str> = steps.ran.iter().map(String::as_str).filter(|id| !is_pure_read(id)).collect();
            let detail = if changed.is_empty() { "script edits".to_string() } else { changed.join(", ") };
            let warn = format!(
                "THE DESIGN MAY STILL HOLD UNRESTORED CHANGES: the previous {} was not rolled back (ran: {detail}). Inspect and undo before saving.",
                if dry_run { "dry run" } else { "script" }
            );
            reply["note"] = json!(warn);
            ctx.record_unrestored_dry_run(warn);
        }
        if dry_run && !went_back && rollback_steps > 0 {
            // A dry run that left its steps in the design did not do what was asked.
            reply["ok"] = json!(false);
            is_error = true;
        }
    } else {
        start.finish(b, &mut reply);
        if go_back || skip_read_rollback {
            reply["rolled_back"] = json!(false);
            reply["undone"] = json!(0);
        }
    }
    if dry_run {
        reply["dry_run"] = json!(true);
    } else if skip_read_rollback && needs_rollback {
        reply["note"] = json!("rollback_on_read_error: false, so valid edits stay after the read-only step failed");
    } else if result.is_err() && !rollback && needs_rollback {
        reply["note"] = json!("rollback: false, so the steps that ran stay in the design");
    }
    text_result(&reply, is_error, opts)
}

/// The tool's description: what an MCP-only agent reads to write a script.
pub(crate) const RUN_SCRIPT_DESCRIPTION: &str = "Run one TypeScript program inside SolidCraft that builds or edits the model with many \
commands, its own maths, loops and checks, in one call. Commands are functions taking one object: `solid.box({length: 100, width: 60, \
height: 8})`; a failure throws (`e.error.message`). Checked steps: `solid.extrude({...}, {expect: {bodies: 1, volume_mm3: 48000}})`, \
`expect({...})` anywhere, `check(ok, \"what\")`. The run stops at the first wrong step (uncaught error, failed expectation, a step \
that leaves a feature failing), names its line in `error` and `failed_step`, and rolls the design back. The reply lists each step's \
line and delta (`steps: false`: only steps with a problem or warning), `value` (last expression) and `output` (console.log). `dry_run: true` measures, then puts the design back. With `rollback_refused` the design did not go back, or that is not known: \
inspect it before running the script again. Guide and \
examples: skill_reference {skill: \"solidcraft-modeling\", file: \"code-mode.md\"}; typed signatures: engine.script_types.";
