//! SPIKE (RFC #32260, not for merge): `run_script` runs one TypeScript script inside SolidCraft
//! (QuickJS-NG + oxc type blanking), and `model_as_code` reads the timeline back as TypeScript in
//! the same verbs. The MCP plumbing is #28312's (`run_script` for Rhai) with the runtime swapped:
//! the script runs on a worker thread, every command it calls comes back to this thread and runs
//! as a `batch` step runs (same `engine.execute`, same parameter check), and a script that fails
//! puts the design back where it started from an engine checkpoint.

pub(crate) mod code;
mod codemap;
mod runtime;
mod strip;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use serde_json::{Map, Value, json};
use solidcraft_engine::schema::ParamCheck;

use crate::Backend;
use crate::tools::{CallContext, Undo, exec, text_result};
use crate::{Options, batch_report};

struct Request {
    id: String,
    params: Value,
    reply: mpsc::SyncSender<Result<Value, String>>,
}

const WORKER_STACK: usize = 8 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(50);

/// Commands that leave the tab or touch the checkpoints can't run inside a script (as #28312).
fn refusal(id: &str, read_only: bool) -> Option<String> {
    let spec = solidcraft_engine::find_command(id)?;
    let c = spec.id;
    if matches!(c, "component.edit_in_place" | "component.finish_edit" | "edit.checkpoint" | "edit.restore_checkpoint") {
        return Some(format!("`{c}` can't run inside a script"));
    }
    if matches!(c, "view.next_tab" | "view.previous_tab" | "document.activate" | "document.close" | "doc.open" | "file.import" | "file.new")
        || c.starts_with("panel.")
        || c.starts_with("layout.")
    {
        return Some(format!("`{c}` changes tabs or the window's layout, which a rollback can't undo: run it on its own"));
    }
    // Reading picks back as selectors rolls the marker to before a fillet and back (the caller
    // puts the design back from a checkpoint).
    if read_only
        && !(c.starts_with("inspect.")
            || c.starts_with("model.")
            || matches!(c, "document.inspect" | "timeline.export_script" | "timeline.roll_to" | "timeline.roll_to_end"))
    {
        return Some(format!("`{c}` is not a read"));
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

/// Run `job` on a worker thread; answer each command it sends on this thread. Returns the job's
/// result and the ids of the commands that went through.
fn on_worker<T: Send>(
    b: &mut dyn Backend,
    ctx: &CallContext,
    read_only: bool,
    job: impl FnOnce(runtime::RunCommand, Arc<AtomicBool>) -> Result<T, Value> + Send,
) -> (Result<T, Value>, Vec<String>) {
    let (in_process, level) = (b.in_process(), b.param_check());
    let mut ran = Vec::new();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<Request>();
    let result = std::thread::scope(|scope| {
        let stop = cancelled.clone();
        let worker = std::thread::Builder::new().name("run_script".into()).stack_size(WORKER_STACK).spawn_scoped(scope, move || {
            let tx = std::sync::Mutex::new(tx);
            let run: runtime::RunCommand = Arc::new(move |id: &str, params: Value| {
                let (reply, answer) = mpsc::sync_channel(1);
                let gone = || "the MCP server stopped answering the script".to_string();
                tx.lock().map_err(|_| gone())?.send(Request { id: id.to_owned(), params, reply }).map_err(|_| gone())?;
                answer.recv().map_err(|_| gone())?
            });
            job(run, stop)
        });
        let worker = match worker {
            Ok(w) => w,
            Err(e) => return Err(json!({"name": "Internal", "message": format!("could not start the script's thread: {e}")})),
        };
        loop {
            match rx.recv_timeout(POLL) {
                Ok(req) if req.id == "__plan_id" => {
                    // A code-backed design's rerun: the next feature takes this id (in process only).
                    solidcraft_engine::doc::plan_feature_id(req.params["id"].as_u64());
                    let _ = req.reply.send(Ok(json!({})));
                }
                Ok(req) => {
                    let result = if ctx.is_cancelled() {
                        cancelled.store(true, Ordering::Relaxed);
                        Err("cancelled: the call was cancelled".to_string())
                    } else if let Some(why) = refusal(&req.id, read_only) {
                        Err(why)
                    } else if let Some(why) = contract(&req.id, &req.params, in_process, level) {
                        Err(why)
                    } else {
                        exec(b, &req.id, req.params)
                    };
                    solidcraft_engine::doc::plan_feature_id(None);
                    if result.is_ok() {
                        ran.push(req.id.clone());
                        let n = ran.len();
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
        worker.join().unwrap_or_else(|_| Err(json!({"name": "Internal", "message": "the script's thread stopped unexpectedly"})))
    });
    (result, ran)
}

/// Commands that change the design; the reply lists only these (reads are counted).
fn changes(id: &str) -> bool {
    !matches!(id.split('.').next(), Some("inspect" | "model"))
        && !matches!(id, "sketch.inspect" | "document.inspect" | "timeline.export_script" | "parameters.list" | "expr.evaluate")
}

/// `run_script {code, rollback?, report?}`.
pub(crate) fn run_script(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let Some(code) = a.get("code").and_then(Value::as_str) else {
        return text_result(&json!("run_script: `code` is required: the TypeScript, as text"), true, opts);
    };
    let rollback = a.get("rollback").and_then(Value::as_bool).unwrap_or(true);
    let report = a.get("report").and_then(Value::as_bool).unwrap_or(false);
    let b = if let Some(active) = b.batch_backend() { active } else { b };
    let before = report.then(|| batch_report::Snapshot::take(b));
    let failures = batch_report::Failures::read(b);
    let allow_failing = a.get("allow_failing").and_then(Value::as_bool).unwrap_or(false);
    let start = if rollback { Undo::begin(b) } else { Undo::None };
    let code_owned = code.to_owned();
    let (result, ran) = on_worker(b, ctx, false, move |run, stop| runtime::run(&code_owned, run, stop));
    let edits: Vec<&String> = ran.iter().filter(|id| changes(id)).collect();
    let reads = ran.len() - edits.len();
    // A script that went through but left features failing that did not fail before (a raw
    // `feature({...})` whose sketch lost its dimensions, a parameter edit that breaks a hole) is a
    // failed script: it rolls back and names them, unless `allow_failing`.
    let result = match result {
        Ok(outcome) if !allow_failing => {
            let failing = failures.newly_failing(&batch_report::Failures::read(b));
            if failing.is_empty() {
                Ok(outcome)
            } else {
                Err(json!({"name": "FeatureFailed", "message": "the script left features failing that did not fail before it", "failing": failing}))
            }
        }
        other => other,
    };
    match result {
        Ok(outcome) => {
            start.finish(b);
            let mut reply = json!({"ok": true, "value": outcome.value, "commands": edits, "reads": reads});
            let output = outcome.output.trim_end();
            if !output.is_empty() {
                reply["output"] = Value::String(output.to_owned());
            }
            batch_report::attach(b, before.as_ref(), &mut reply);
            text_result(&reply, false, opts)
        }
        Err(mut error) => {
            let (went_back, undone) = start.rollback(b, ran.len());
            let rolled_back = rollback && went_back;
            if let Some(l) = error.get("line").and_then(Value::as_u64)
                && let Some(text) = code.lines().nth(l.saturating_sub(1) as usize)
            {
                error["source_line"] = json!(text.trim_end());
            }
            // The stack is for a human debugging the spike; the agent gets the script's frame.
            if let Some(o) = error.as_object_mut() {
                o.remove("stack");
            }
            let mut reply = json!({"ok": false, "error": error, "rolled_back": rolled_back, "undone": undone});
            if !rolled_back && !edits.is_empty() {
                reply["commands"] = json!(edits);
                reply["note"] = json!("the commands in `commands` ran and stay in the design");
            }
            text_result(&reply, true, opts)
        }
    }
}

/// `model_as_code {}`: the timeline as TypeScript in run_script's verbs.
pub(crate) fn model_as_code(b: &mut dyn Backend, _a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let b = if let Some(active) = b.batch_backend() { active } else { b };
    // A code-backed design reads as its own source, helpers and loops included.
    if let Some(src) = code::read_code(b, ctx) {
        return text_result(&Value::String(src), false, opts);
    }
    // Reading picks back as selectors moves the marker: the design goes back exactly.
    let start = crate::tools::Undo::begin(b);
    let (result, ran) = on_worker(b, ctx, true, |run, _stop| runtime::as_code(run));
    if ran.iter().any(|c| c.starts_with("timeline.roll")) {
        start.rollback(b, ran.len());
    } else {
        start.finish(b);
    }
    match result {
        Ok(code) => text_result(&Value::String(code), false, opts),
        Err(e) => text_result(&json!({"ok": false, "error": e}), true, opts),
    }
}

/// The tool description's verb reference: what an MCP-only agent reads to write a script.
pub(crate) const RUN_SCRIPT_DESCRIPTION: &str = "Run one TypeScript script inside SolidCraft (QuickJS; types are stripped, not checked) that \
builds, measures and checks in one call. Every engine command is a function taking one object: `solid.box({...})`, \
`sketch.point({...})`, `inspect.holes({})`, `cmd(\"id\", {...})`; it returns the command's result and throws on error. \
Verbs (they emit native, associative features): `param(name, \"100 mm\" | 100, unit?: \"none\"|\"deg\")` -> Param (use it as a length: `length: span`); \
`box(bodyName, {length, width, height, corner?: [x,y,z], center?, feature?})` -> Body; `body(name)` -> Body; \
`Body.face(\"+z\"|\"-x\"|[x,y,z])` -> the one flat face furthest along that direction (none or a tie throws, naming the faces); \
`Body.faceNamed(\"F1:+z\")`; \
Selectors (picks by meaning, resolved each run, so a parameter change can't make a pick miss; use them instead of points in \
`edges`, `faces`, `plane`): `edgesOf(\"Pocket\", {type: \"line\", axis: [0,0,1]})` (edges of the faces a feature made), \
`select({type?, normal?, axis?, furthest?: [x,y,z], feature?, area?, length?, adjacent_to?, body?})`, `face(\"+z\")` (one flat face, \
furthest that way), `Body.edges({...})`; e.g. `solid.fillet({name, edges: edgesOf(\"Plate\", {type: \"line\", axis: [0,0,1]}), radius: 8})`. `Body.measure()`; `Face.inset(d).corners().drillThrough({diameter, name?, sketch?})` -> Holes: one \
through hole per corner of a rectangular face, a face sketch whose points are dimensioned to the face's edges, so the holes \
follow the face; `Holes.count()`, `.allThrough()`, `.centers()`, `.list()`; `check(ok, what)` throws `check failed: what`; \
`console.log` -> `output`. Model-as-code verbs (what `model_as_code` writes): `sketch(name, \"XY\"|plane, {points: {p1: [x,y]}, lines: [\"p1-p2\"], constraints: [\"length l:l1 = width\"]})`, `extrude(name, {distance, operation?, body?, profiles?})`, `feature(record, params?)` (a raw timeline record; throws if it fails), `expect({bodies, volume_mm3})`. Lengths are mm numbers or expression strings (\"span - 10 mm\"). Reply: `value` (the last \
expression), `output`, `commands` (edits that ran), `reads`. Any error rolls the design back (`rolled_back`) and gives the \
script's line, column and source line, the failing command and its message; so does a script that leaves a feature failing that did not fail before (`failing`), unless `allow_failing: true`. No files, network, clock or Math.random. \
Example: const span = param(\"span\", 100); const plate = box(\"Plate\", {length: span, width: 60, height: 8}); \
const h = plate.face(\"+z\").inset(10).corners().drillThrough({diameter: 6}); check(h.count() === 4 && h.allThrough(), \"4 through\"); \
h.centers(). `model_as_code` reads a design back in these verbs. \
Common commands (JSON numbers are mm; any length may be an expression over parameters, \"width/2 - inset\"): \
`sketch.create({plane: \"XY\"|\"XZ\"|\"YZ\"|{face: [x,y,z]}, offset?, name?})` ... `sketch.finish({})`; \
`sketch.draw.dimensioned({command: \"sketch.rectangle.center\", params: {center: [0,0], corner: [x,y]}, dimensions: {width: \"w\", height: \"d\"}})` \
(a rectangle whose sides follow w and d); `sketch.circle.center({center, radius})`; `sketch.line({points: [[x,y], [x,y]]})`; \
`sketch.point({point: [x,y]})` -> {created: {points: [id]}}; `sketch.dimension({entities: [\"origin\", id], type?: \"horizontal\"|\"vertical\", value})`; \
`sketch.offset({curves: [ids], distance, side: [x,y]})`; `solid.extrude({distance, sketch?, operation?: \"join\"|\"cut\", \
profiles?: [{point: [x,y]}] (pick the region; a ring needs a point inside it), body_name?, name})`; \
`solid.hole({sketch, points?, diameter | clearance: \"M6\", head?: \"ISO 4762\", type?: \"counterbore\", depth? (default through all), name})`; \
`solid.mirror({features: [names], plane: \"YZ\"})`; `solid.fillet({edges: [[x,y,z] on each edge], radius, body?})`; \
`solid.chamfer({edges, distance})`; `solid.shell({faces, thickness})`; `parameters.change({name, expression})`; \
`timeline.edit({feature, set: {field: value}})`. Reads: `inspect.measure({})` -> {bodies: [{name, volume_mm3, closed, bbox}], total}; \
`inspect.holes({})` -> {holes: [{center, diameter, through, counterbore, source_feature}]}; `model.faces({body})`; \
`document.inspect({timeline: \"summary\"})`. Anything else: `find_commands {query}`; one option of a long command: `find_commands {query: \"solid.hole\", params: [\"clearance\", \"head\"]}`.";

pub(crate) const MODEL_AS_CODE_DESCRIPTION: &str = "A code-backed design (set_design_code): its own TypeScript source, exactly, \
helpers and loops included, with any change made outside it written in first. Otherwise: the current design's timeline as compact TypeScript in run_script's verbs \
(parameters, named features, references), usually far smaller than inspect_design or timeline.export_script. Feeding it to \
run_script on an empty design rebuilds the same model. Features the verbs don't cover yet appear as `feature({...})`, \
the timeline's own record. Read-only.";

/// `set_design_code`: see [`code::SET_DESIGN_CODE_DESCRIPTION`].
pub(crate) fn set_design_code(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let b = if let Some(active) = b.batch_backend() { active } else { b };
    let (v, err) = code::set_design_code(b, a, ctx);
    text_result(&v, err, opts)
}

/// After a tool that may change the design: a code-backed design's code takes the change (or
/// says why it can't). The reply gets one more text block, `code: {...}`.
pub(crate) fn with_code(b: &mut dyn Backend, ctx: &CallContext, mut reply: Value, dry_run: bool) -> Value {
    let b = if let Some(active) = b.batch_backend() { active } else { b };
    let c = code::reconcile(b, ctx);
    if c["status"] == "none" {
        return reply;
    }
    if dry_run && let Some(content) = reply.get_mut("content").and_then(Value::as_array_mut) {
        content.push(
            json!({"type": "text", "text": "code: this design is code-backed, and a dry run shows the window's change alone. Made for real, \
a parameter change reruns the code, so what the code computes from that parameter (`L.value`) follows it: to see that, change it with \
set_design_code {edits} (rolled back on error) or make the change and undo it."}),
        );
    }
    if let Some(content) = reply.get_mut("content").and_then(Value::as_array_mut) {
        content.push(json!({"type": "text", "text": format!("code: {}", c)}));
    }
    reply
}
