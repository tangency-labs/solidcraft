//! SPIKE (RFC #32260, not for merge): runs one TypeScript script on QuickJS-NG after oxc blanks its
//! types in place (lines and columns kept, no source map), with every registry command bound as a
//! function and the helper verbs of `verbs.ts` loaded first. Each command call goes to `run`.
//! Lifted from the code-mode eval's host (`cmhost`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::strip;

/// Runs one command by its id with its parameters: its result, or its error as text.
pub(crate) type RunCommand = Arc<dyn Fn(&str, Value) -> Result<Value, String> + Send + Sync>;

/// The file name a script's frames carry, so its errors point at its own lines.
pub(crate) const SCRIPT_FILE: &str = "model.ts";
const VERBS_FILE: &str = "verbs.ts";
const VERBS: &str = include_str!("verbs.ts");

/// Limits: a spike's guesses, close to #28312's Rhai limits.
const MEMORY: usize = 256 << 20;
const STACK: usize = 1 << 20;
const DEADLINE: Duration = Duration::from_secs(60);

/// What a script that went through gave back.
pub(crate) struct Outcome {
    pub value: Value,
    pub output: String,
    /// Every command that went through, with the script's call sites that made it (code-backed designs).
    pub calls: Vec<CallRec>,
}

/// A command the script ran: its id, its parameters (kept for a few), a compact result, the
/// script's calls it went through (call indices into the code's [`super::codemap::Index`],
/// innermost first, recorded exactly by the site markers the runtime puts round every call),
/// and, when it made a feature, that feature's site key and id.
#[derive(Clone, Debug)]
pub(crate) struct CallRec {
    pub id: String,
    pub params: Value,
    pub result: Value,
    pub sites: Vec<usize>,
    pub made: Option<(String, u64)>,
}

/// Whether a command may make a feature (it gets the planned id of its site key).
fn may_make(id: &str) -> bool {
    let area = id.split('.').next().unwrap_or("");
    !matches!(area, "inspect" | "model" | "parameters" | "expr" | "edit" | "view" | "document")
        && !(area == "sketch" && id != "sketch.create")
        && id != "timeline.export_script"
}

/// The parts of a command's result a code map needs.
fn compact_result(v: &Value) -> Value {
    let mut o = serde_json::Map::new();
    for k in ["feature", "name", "param", "sketch", "id"] {
        if let Some(x) = v.get(k) {
            o.insert(k.into(), x.clone());
        }
    }
    Value::Object(o)
}

/// Why a script stopped: `{name, message, line?, column?, command?, stack?}`.
pub(crate) type Failure = Value;

/// Commands a script never reaches: running a plugin would start another script runtime.
const NEVER: &[&str] = &["plugin.run", "plugin.install"];

/// The binding: every built command as `area.name(...)`, made from the registry at start.
fn binding() -> String {
    let ids: Vec<&str> =
        solidcraft_engine::command_specs().into_iter().filter(|s| s.planned.is_none() && !NEVER.contains(&s.id)).map(|s| s.id).collect();
    format!(
        "{}\n__bindAll({});\n",
        r#"'use strict';
var __sites = [];
function __s(i) { __sites.push(i); }
function __e(i, v) { for (var k = __sites.length - 1; k >= 0; k--) if (__sites[k] === i) { __sites.length = k; break; } return v; }
function __run(id, p) { if (globalThis.__resolve) p = globalThis.__resolve(id, p === undefined ? {} : p);
  var r = JSON.parse(__sc_call(id, JSON.stringify(p === undefined ? {} : p), JSON.stringify(__sites)));
  if (r.error !== undefined) { var e = new Error(id + ': ' + r.error); e.name = 'CommandError'; e.command = id; throw e; }
  return r.ok; }
function __named(id) { return function (p) {
  if (arguments.length > 1 || (p !== undefined && (p === null || typeof p !== 'object' || Array.isArray(p))))
    throw new TypeError(id + ' takes its parameters by name, in one object: ' + id + '({ name: value, ... })');
  return __run(id, p); }; }
function __bindAll(ids) { for (var i = 0; i < ids.length; i++) { var parts = ids[i].split('.'), o = globalThis;
  for (var j = 0; j < parts.length - 1; j++) { if (o[parts[j]] == null) o[parts[j]] = {}; o = o[parts[j]]; }
  var last = parts[parts.length - 1], f = __named(ids[i]), prev = o[last];
  if (prev != null) for (var k in prev) f[k] = prev[k];
  o[last] = f; } }
globalThis.cmd = function (id, p) { return __run(id, p); };
globalThis.console = { log: function () { __sc_print(Array.prototype.map.call(arguments, function (x) {
  return typeof x === 'string' ? x : JSON.stringify(x); }).join(' ')); } };
console.error = console.log; console.warn = console.log; console.info = console.log;
globalThis.print = console.log;
Math.random = undefined; globalThis.Date = undefined;"#,
        serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into())
    )
}

/// The first frame of the stack that is in the script: `(line, column)`.
fn script_position(stack: &str) -> Option<(u64, u64)> {
    let tag = format!("{SCRIPT_FILE}:");
    for line in stack.lines() {
        let Some(at) = line.find(&tag) else { continue };
        let rest = &line[at + tag.len()..];
        let mut nums = rest.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty());
        let l = nums.next()?.parse().ok()?;
        let c = nums.next().and_then(|c| c.parse().ok()).unwrap_or(0);
        return Some((l, c));
    }
    None
}

/// Run `code` (TypeScript) with every command going to `run`. `stop` ends it early.
pub(crate) fn run(code: &str, exec_cmd: RunCommand, stop: Arc<AtomicBool>) -> Result<Outcome, Failure> {
    run_planned(code, exec_cmd, stop, std::collections::BTreeMap::new())
}

/// [`run`], with each feature the code makes taking the id `plan` gives its site key (a
/// code-backed design's rerun keeps its features' ids and persistent names).
pub(crate) fn run_planned(
    code: &str,
    exec_cmd: RunCommand,
    stop: Arc<AtomicBool>,
    plan: std::collections::BTreeMap<String, u64>,
) -> Result<Outcome, Failure> {
    use rquickjs::{CatchResultExt, CaughtError, Context, Function, Runtime};
    let ix = super::codemap::Index::build(code).ok();
    let js = strip::strip(code).map_err(|e| {
        let mut parts = e.splitn(3, ':');
        let (l, c, m) = (parts.next(), parts.next(), parts.next());
        json!({"name": "SyntaxError", "message": m.unwrap_or(&e).trim(), "line": l.and_then(|l| l.parse::<u64>().ok()),
               "column": c.and_then(|c| c.parse::<u64>().ok())})
    })?;
    let js = match &ix {
        Some(ix) => ix.wrap_calls(&js),
        None => js,
    };
    let keys: Vec<String> = ix.map(|ix| ix.keys).unwrap_or_default();
    let verbs = strip::strip(VERBS).map_err(|e| json!({"name": "Internal", "message": format!("verbs.ts: {e}")}))?;
    let host = |m: String| json!({"name": "Internal", "message": m});
    let rt = Runtime::new().map_err(|e| host(e.to_string()))?;
    rt.set_memory_limit(MEMORY);
    rt.set_max_stack_size(STACK);
    let deadline = Instant::now() + DEADLINE;
    let stopped = stop.clone();
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() > deadline || stopped.load(Ordering::Relaxed))));
    let ctx = Context::full(&rt).map_err(|e| host(e.to_string()))?;
    let output = Arc::new(std::sync::Mutex::new(String::new()));
    let calls = Arc::new(std::sync::Mutex::new(Vec::<CallRec>::new()));
    let log = calls.clone();
    ctx.with(|ctx| {
        let made_at: std::sync::Mutex<std::collections::HashMap<String, usize>> = Default::default();
        let call = Function::new(ctx.clone(), move |id: String, params: String, sites: String| -> String {
            let p: Value = serde_json::from_str(&params).unwrap_or(Value::Null);
            let keep = matches!(id.as_str(), "parameters.add" | "timeline.add" | "sketch.dimension" | "sketch.create");
            let kept = if keep { p.clone() } else { Value::Null };
            // Outermost first in the marker stack; innermost first here.
            let mut sites: Vec<usize> = serde_json::from_str(&sites).unwrap_or_default();
            let path = sites.iter().map(|&i| keys.get(i).map_or("?", String::as_str)).collect::<Vec<_>>().join(" > ");
            sites.reverse();
            let key = (!path.is_empty() && may_make(&id))
                .then(|| format!("{path} #{}", made_at.lock().map(|m| m.get(&path).copied().unwrap_or(0)).unwrap_or(0) + 1));
            let by_name = || p.get("name").and_then(Value::as_str).and_then(|n| plan.get(&format!("name:{n}")));
            if let Some(planned) = key.as_ref().and_then(|k| plan.get(k).or_else(by_name)) {
                let _ = exec_cmd("__plan_id", json!({"id": planned}));
            }
            match exec_cmd(&id, p) {
                Ok(v) => {
                    let fid = v
                        .get("feature")
                        .and_then(Value::as_u64)
                        .or_else(|| if id == "sketch.create" { v.get("sketch").and_then(Value::as_u64) } else { None });
                    let made = match (key, fid) {
                        (Some(k), Some(f)) => {
                            if let Ok(mut m) = made_at.lock() {
                                *m.entry(path.clone()).or_default() += 1;
                            }
                            Some((k, f))
                        }
                        _ => None,
                    };
                    if let Ok(mut l) = log.lock() {
                        l.push(CallRec { id: id.clone(), params: kept, result: compact_result(&v), sites, made });
                    }
                    json!({"ok": v}).to_string()
                }
                Err(e) => json!({"error": e}).to_string(),
            }
        })
        .map_err(|e| host(e.to_string()))?;
        ctx.globals().set("__sc_call", call).map_err(|e| host(e.to_string()))?;
        let out = output.clone();
        let print = Function::new(ctx.clone(), move |s: String| {
            if let Ok(mut o) = out.lock() {
                o.push_str(&s);
                o.push('\n');
            }
        })
        .map_err(|e| host(e.to_string()))?;
        ctx.globals().set("__sc_print", print).map_err(|e| host(e.to_string()))?;
        let fail = |e: CaughtError| -> Value {
            match e {
                CaughtError::Exception(ex) => {
                    let o = ex.as_object();
                    let name: String = o.get("name").unwrap_or_else(|_| "Error".into());
                    let command: Option<String> = o.get("command").ok();
                    let stack = ex.stack().unwrap_or_default();
                    let mut f = json!({"name": name, "message": ex.message().unwrap_or_default()});
                    if let Some((l, c)) = script_position(&stack) {
                        f["line"] = json!(l);
                        f["column"] = json!(c);
                    }
                    if let Some(c) = command {
                        f["command"] = json!(c);
                    }
                    f["stack"] = json!(stack.trim_end());
                    f
                }
                CaughtError::Value(v) => {
                    let text = v.as_string().and_then(|s| s.to_string().ok()).unwrap_or_else(|| format!("{v:?}"));
                    json!({"name": "thrown", "message": text})
                }
                CaughtError::Error(e) => {
                    let m = e.to_string();
                    if m.contains("interrupted") {
                        json!({"name": "Limit", "message": "the script ran past its 60 s limit or was stopped"})
                    } else {
                        json!({"name": "Internal", "message": m})
                    }
                }
            }
        };
        let opts = |file: &str| {
            let mut o = rquickjs::context::EvalOptions::default();
            o.filename = Some(file.into());
            o.strict = false;
            o
        };
        ctx.eval_with_options::<(), _>(binding(), opts("binding.js")).catch(&ctx).map_err(fail)?;
        ctx.eval_with_options::<(), _>(verbs.as_str(), opts(VERBS_FILE)).catch(&ctx).map_err(fail)?;
        let v: rquickjs::Value = ctx.eval_with_options(js.as_str(), opts(SCRIPT_FILE)).catch(&ctx).map_err(fail)?;
        let value = if v.is_undefined() {
            Value::Null
        } else {
            match ctx.json_stringify(v) {
                Ok(Some(s)) => s.to_string().ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null),
                _ => Value::Null,
            }
        };
        let output = output.lock().map(|o| o.clone()).unwrap_or_default();
        let calls = calls.lock().map(|c| c.clone()).unwrap_or_default();
        Ok(Outcome { value, output, calls })
    })
}

/// The TypeScript the model is, read with `asCode()` from `verbs.ts`.
pub(crate) fn as_code(run_cmd: RunCommand) -> Result<String, Failure> {
    let out = run("asCode()", run_cmd, Arc::new(AtomicBool::new(false)))?;
    out.value.as_str().map(str::to_owned).ok_or_else(|| json!({"name": "Internal", "message": "asCode() gave no text"}))
}
