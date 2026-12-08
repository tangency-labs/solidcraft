//! `run_script`: one Rhai script that runs many commands and the maths between them, in one tool
//! call (docs/design/scripting.md, section 4, "scx"). The script runs on craft-script, the one
//! script runtime, with the command binding the engine generates from its registry
//! (`solidcraft_engine::script_api`).
//!
//! The script runs on a worker thread; every command it calls comes back to this thread and runs
//! as a `batch` step runs: the same `engine.execute`, the same parameter check, the same
//! checkpoint. A script that fails (an uncaught error, a limit, Stop, a cancelled call) puts the
//! design back where it started, as a failed `batch` does; one that goes through keeps its
//! commands, each its own undo step, as a `batch` does.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use serde_json::{Map, Value, json};
use solidcraft_engine::schema::ParamCheck;
use solidcraft_engine::script_api::{Outcome, Run, Runtime, ScriptError};

use crate::Backend;
use crate::tools::{CallContext, Undo, exec, flag_failing, note_failing, text_result};
use crate::{Options, batch_report};

/// One command the script asked for, and where its answer goes.
struct Request {
    id: String,
    params: Value,
    reply: mpsc::SyncSender<Result<Value, String>>,
}

/// The worker's stack: deeper than any script the limits allow (craft-script's `CEILING` fits
/// in 1 MiB).
const WORKER_STACK: usize = 8 * 1024 * 1024;

/// How often the waiting thread looks at the call's cancel flag.
const POLL: Duration = Duration::from_millis(50);

/// Why a command can't run inside a script, before it is sent. With `rollback` (the default) a
/// failed script restores a checkpoint of the design in this tab, so commands that leave the tab,
/// change the window's layout or touch the checkpoints are refused at the call, as `batch` refuses
/// them up front.
fn refusal(id: &str, params: &Value, rollback: bool, has_ui: bool) -> Option<String> {
    let spec = solidcraft_engine::find_command(id)?;
    let c = spec.id;
    if matches!(c, "component.edit_in_place" | "component.finish_edit") {
        return Some(format!("`{c}` goes to another design's tab: send it on its own, not in a script"));
    }
    if matches!(c, "edit.checkpoint" | "edit.restore_checkpoint") {
        return Some(format!("`{c}` can't run inside a script: the script keeps its own checkpoint"));
    }
    if !rollback {
        return None;
    }
    if c.split('.').next().is_some_and(|area| area.eq_ignore_ascii_case("panel") || area.eq_ignore_ascii_case("layout")) {
        return Some(format!("`{c}` changes the window's layout, which a rollback can't undo: run it separately or use `rollback: false`"));
    }
    let tab = matches!(c, "view.next_tab" | "view.previous_tab" | "document.activate" | "document.close" | "doc.open" | "file.import")
        || (c == "file.new" && params.get("new_tab").and_then(Value::as_bool) == Some(true));
    if tab && has_ui {
        return Some(format!("`{c}` can change the active design tab: run it separately or use `rollback: false`"));
    }
    None
}

/// The parameter check a `batch` step gets (`batch_preflight`): in this process every command's
/// contract is checked; bridged to an app, the app checks what this server doesn't know.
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

fn flag(a: &Map<String, Value>, key: &str, default: bool) -> Result<bool, String> {
    match a.get(key).filter(|v| !v.is_null()) {
        None => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| format!("run_script: `{key}` must be true or false")),
    }
}

/// The source line an error points at, to quote in the reply.
fn quoted_line(code: &str, error: &ScriptError) -> Option<String> {
    let line = match error {
        ScriptError::Compile { line, .. } | ScriptError::Runtime { line, .. } | ScriptError::Command { line, .. } => (*line)?,
        _ => return None,
    };
    code.lines().nth(line.checked_sub(1)?).map(|l| l.trim_end().to_owned())
}

/// What a script did: the ids of the commands that went through, in order.
struct Ran {
    commands: Vec<String>,
}

/// Run the script, answering its commands on this thread. `Err` only when the worker could not
/// start.
fn run_on_worker(b: &mut dyn Backend, code: &str, rollback: bool, ctx: &CallContext) -> (Result<Outcome, ScriptError>, Ran) {
    let (in_process, has_ui, level) = (b.in_process(), b.has_ui(), b.param_check());
    let mut ran = Ran { commands: Vec::new() };
    let cancelled = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<Request>();
    let result = std::thread::scope(|scope| {
        let stop = cancelled.clone();
        let worker = std::thread::Builder::new().name("run_script".into()).stack_size(WORKER_STACK).spawn_scoped(scope, move || {
            let run: solidcraft_engine::script_api::RunCommand = Arc::new(move |id: &str, params: Value| {
                let (reply, answer) = mpsc::sync_channel(1);
                tx.send(Request { id: id.to_owned(), params, reply }).map_err(|_| "the MCP server stopped answering the script".to_string())?;
                answer.recv().map_err(|_| "the MCP server stopped answering the script".to_string())?
            });
            let runtime = Runtime::new(solidcraft_engine::script_api::agent_profile(run))
                .map_err(|e| ScriptError::Internal { message: format!("the script profile is wrong: {e}") })?;
            runtime.run(code, &Run::new().stop_when(move || stop.load(Ordering::Relaxed)))
        });
        let worker = match worker {
            Ok(w) => w,
            Err(e) => return Err(ScriptError::Internal { message: format!("could not start the script's thread: {e}") }),
        };
        loop {
            match rx.recv_timeout(POLL) {
                Ok(req) => {
                    let result = if ctx.is_cancelled() {
                        cancelled.store(true, Ordering::Relaxed);
                        Err("cancelled: the call was cancelled".to_string())
                    } else if let Some(why) = refusal(&req.id, &req.params, rollback, has_ui) {
                        Err(why)
                    } else if let Some(why) = contract(&req.id, &req.params, in_process, level) {
                        Err(why)
                    } else {
                        exec(b, &req.id, req.params)
                    };
                    if result.is_ok() {
                        ran.commands.push(req.id.clone());
                        let n = ran.commands.len();
                        ctx.report_progress(n as f64, None, Some(&format!("command {n}: {}", req.id)));
                    }
                    let _ = req.reply.send(result);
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
    });
    (result, ran)
}

/// `run_script {code, rollback?, report?}`.
pub(crate) fn run_script(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let Some(code) = a.get("code").and_then(Value::as_str) else {
        return text_result(&json!("run_script: `code` is required: the Rhai script, as text"), true, opts);
    };
    let (rollback, report) = match (flag(a, "rollback", true), flag(a, "report", false)) {
        (Ok(r), Ok(p)) => (r, p),
        (Err(e), _) | (_, Err(e)) => return text_result(&Value::String(e), true, opts),
    };
    // Discovery can change the backend while the headless session is still empty: one session
    // for the checkpoint, every command and the rollback, as `batch` does.
    let b = if let Some(active) = b.batch_backend() { active } else { b };
    let before = report.then(|| batch_report::Snapshot::take(b));
    let failures = batch_report::Failures::read(b);
    let start = if rollback { Undo::begin(b) } else { Undo::None };
    let (result, ran) = run_on_worker(b, code, rollback, ctx);
    match result {
        Ok(outcome) => {
            start.finish(b);
            let mut reply = json!({"ok": true, "value": outcome.value, "commands": ran.commands});
            let output = outcome.output.trim_end();
            if !output.is_empty() {
                reply["output"] = Value::String(output.to_owned());
            }
            note_failing(b, &failures, &mut reply);
            batch_report::attach(b, before.as_ref(), &mut reply);
            let failing = reply.get("failing").cloned();
            flag_failing(text_result(&reply, false, opts), failing.as_ref(), false)
        }
        Err(error) => {
            let (went_back, undone) = start.rollback(b, ran.commands.len());
            let rolled_back = rollback && went_back;
            let mut reply = json!({
                "ok": false,
                "message": error.to_string(),
                "error": serde_json::to_value(&error).unwrap_or(Value::Null),
                "rolled_back": rolled_back,
                "undone": undone,
                "commands": ran.commands,
            });
            if let Some(line) = quoted_line(code, &error) {
                reply["source_line"] = Value::String(line);
            }
            if !rolled_back && !ran.commands.is_empty() {
                reply["note"] = json!("the commands listed in `commands` ran and stay in the design");
            }
            text_result(&reply, true, opts)
        }
    }
}
