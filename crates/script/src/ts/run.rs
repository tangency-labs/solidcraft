//! One TypeScript run: a fresh QuickJS-NG runtime, the bootstrap that binds the profile's functions,
//! the preludes, then the script. Every way out is an [`Outcome`] or a [`ScriptError`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Exception, Function, Persistent, Runtime, promise::PromiseState};
use serde_json::{Value as Json, json};

use super::strip::strip;
use super::{OPERATIONS_PER_CHECK, TsLimits, TsProfile};
use crate::error::{CancelReason, HostError, ProfileError, ScriptError};
use crate::limits::Limit;
use crate::run::{ClockFn, StopFn, default_clock, guarded, lock};
use crate::{Call, HostFn, Maths, Outcome, Run};

/// The file name a script's frames carry, so its errors point at its own lines.
pub const SCRIPT_FILE: &str = "script.ts";
/// The deepest value that crosses as JSON (serde_json's parsing limit).
const JSON_DEPTH: u64 = 128;
const BOOTSTRAP_FILE: &str = "runtime.js";
/// The most rejected promises without a handler kept at once; one more fails the run.
const REJECTIONS: usize = 10_000;

/// The promises rejected with no handler so far.
#[derive(Default)]
struct Unhandled {
    /// `(promise, reason)`, oldest first.
    list: Vec<(Persistent<rquickjs::Value<'static>>, Persistent<rquickjs::Value<'static>>)>,
    /// One came when the list was full: nothing can say later whether it was handled.
    overflowed: bool,
}

type Rejections = Rc<RefCell<Unhandled>>;

fn track<'js>(rejected: &Rejections, ctx: &Ctx<'js>, promise: rquickjs::Value<'js>, reason: rquickjs::Value<'js>, handled: bool) {
    let Unhandled { list, overflowed } = &mut *rejected.borrow_mut();
    if handled {
        // A handler usually comes right after its rejection, so look from the newest.
        let found = list.iter().rposition(|(p, _)| p.clone().restore(ctx).is_ok_and(|p| p == promise));
        if let Some(i) = found {
            list.remove(i);
        }
    } else if list.len() < REJECTIONS {
        list.push((Persistent::save(ctx, promise), Persistent::save(ctx, reason)));
    } else {
        *overflowed = true;
    }
}

/// What ends a run whatever the script does: its `try` / `catch` can't stop these.
#[derive(Clone, Debug)]
enum Fatal {
    Limit(Limit, u64, Option<String>),
    Cancelled(CancelReason),
    Refused { kind: String, message: String },
}

impl Fatal {
    fn into_error(self) -> ScriptError {
        match self {
            Fatal::Limit(limit, value, call) => ScriptError::Limit { limit, value, call },
            Fatal::Cancelled(reason) => ScriptError::Cancelled { reason },
            Fatal::Refused { kind, message } => ScriptError::Refused { kind, message },
        }
    }
}

/// One run's state, shared by the interrupt handler and the host functions.
struct State {
    fatal: Mutex<Option<Fatal>>,
    checks: AtomicU64,
    host_calls: AtomicU64,
    output: Mutex<String>,
    stop: Option<StopFn>,
    clock: Option<ClockFn>,
    /// Clock reading at which the run ends, and the wall time it came from.
    deadline: Option<(u64, u64)>,
    limits: TsLimits,
}

impl State {
    /// Record why the run ends; the first reason wins.
    fn end(&self, why: Fatal) {
        let mut f = lock(&self.fatal);
        if f.is_none() {
            *f = Some(why);
        }
    }

    fn ended(&self) -> bool {
        lock(&self.fatal).is_some()
    }

    /// Stop or the deadline, if either has come.
    fn controls(&self) -> Option<Fatal> {
        if self.stop.as_ref().is_some_and(|s| s()) {
            return Some(Fatal::Cancelled(CancelReason::Stop));
        }
        if let (Some(clock), Some((at, ms))) = (&self.clock, self.deadline)
            && clock() >= at
        {
            return Some(Fatal::Cancelled(CancelReason::Deadline { ms }));
        }
        None
    }

    /// QuickJS's interrupt check: `true` ends the run with an error no `catch` sees.
    fn interrupt(&self) -> bool {
        if self.ended() {
            return true;
        }
        let checks = self.checks.fetch_add(1, Ordering::Relaxed) + 1;
        if checks.saturating_mul(OPERATIONS_PER_CHECK) > self.limits.operations {
            self.end(Fatal::Limit(Limit::Operations, self.limits.operations, None));
            return true;
        }
        if let Some(why) = self.controls() {
            self.end(why);
            return true;
        }
        false
    }

    fn write(&self, text: &str) {
        let mut out = lock(&self.output);
        if out.len().saturating_add(text.len()).saturating_add(1) > self.limits.output_bytes {
            drop(out);
            self.end(Fatal::Limit(Limit::Output, self.limits.output_bytes as u64, None));
            return;
        }
        out.push_str(text);
        out.push('\n');
    }
}

/// A profile ready to run TypeScript. Each run gets a fresh QuickJS runtime, so nothing a script
/// leaves behind reaches the next one.
pub struct TsRuntime {
    limits: TsLimits,
    maths: Option<Maths>,
    functions: Arc<HashMap<String, HostFn>>,
    names: Vec<String>,
    /// The preludes, already stripped: `(file, javascript)`.
    preludes: Vec<(String, String)>,
}

impl TsRuntime {
    /// Check the profile and strip its preludes once. A prelude that doesn't strip is the host's
    /// bug, so it is a [`ProfileError`].
    pub fn new(profile: TsProfile) -> Result<TsRuntime, ProfileError> {
        profile.check()?;
        let mut preludes = Vec::new();
        for (file, source) in &profile.preludes {
            let js = strip(source).map_err(|e| ProfileError::Prelude { file: file.clone(), line: e.line, column: e.column, message: e.message })?;
            preludes.push((file.clone(), js));
        }
        let mut names: Vec<String> = profile.functions.iter().map(|(n, _)| n.clone()).collect();
        names.sort();
        let functions = profile.functions.into_iter().collect();
        Ok(TsRuntime { limits: profile.limits, maths: profile.maths, functions: Arc::new(functions), names, preludes })
    }

    pub fn limits(&self) -> &TsLimits {
        &self.limits
    }

    /// Run `source` (TypeScript) from the top. Its value is its last expression statement's, as
    /// JSON (`undefined` and functions become `null`).
    pub fn run(&self, source: &str, run: &Run) -> Result<Outcome, ScriptError> {
        if source.len() > self.limits.source_bytes {
            return Err(ScriptError::Limit { limit: Limit::SourceSize, value: self.limits.source_bytes as u64, call: None });
        }
        let js = strip(source).map_err(|e| ScriptError::Compile { line: Some(e.line), column: Some(e.column), message: e.message })?;
        guarded(|| self.run_js(&js, run))
    }

    fn run_js(&self, js: &str, run: &Run) -> Result<Outcome, ScriptError> {
        let clock = run.clock.clone().or_else(default_clock);
        let deadline = clock.as_ref().map(|c| (c().saturating_add(self.limits.wall_ms), self.limits.wall_ms));
        let state = Arc::new(State {
            fatal: Mutex::new(None),
            checks: AtomicU64::new(0),
            host_calls: AtomicU64::new(0),
            output: Mutex::new(String::new()),
            stop: run.stop.clone(),
            clock,
            deadline,
            limits: self.limits.clone(),
        });
        let internal = |m: String| ScriptError::Internal { message: m };
        let rt = Runtime::new().map_err(|e| internal(e.to_string()))?;
        rt.set_memory_limit(self.limits.memory_bytes);
        rt.set_max_stack_size(self.limits.stack_bytes);
        let s = state.clone();
        rt.set_interrupt_handler(Some(Box::new(move || s.interrupt())));
        let ctx = Context::full(&rt).map_err(|e| internal(e.to_string()))?;
        let rejected = Rejections::default();
        let tracked = rejected.clone();
        rt.set_host_promise_rejection_tracker(Some(Box::new(move |ctx, promise, reason, handled| track(&tracked, &ctx, promise, reason, handled))));
        let result = self.evaluate(&ctx, &state, &rejected, js, run);
        // The kept values belong to the runtime: they go before it does.
        rt.set_host_promise_rejection_tracker(None);
        rejected.borrow_mut().list.clear();
        if result.is_err()
            && let Some(kept) = &run.failed_output
        {
            *lock(kept) = lock(&state.output).clone();
        }
        let value = result?;
        let output = lock(&state.output).clone();
        Ok(Outcome { value, output })
    }

    /// Evaluate the preludes and the script, run the promise jobs it queued, and write its value.
    fn evaluate(&self, ctx: &Context, state: &Arc<State>, rejected: &Rejections, js: &str, run: &Run) -> Result<Json, ScriptError> {
        let internal = |m: String| ScriptError::Internal { message: m };
        ctx.with(|ctx| -> Result<Json, ScriptError> {
            self.install(&ctx, state, run).map_err(|e| internal(format!("binding the runtime: {e}")))?;
            let eval = |file: &str, code: &str| -> Result<rquickjs::Value<'_>, ScriptError> {
                let mut o = EvalOptions::default();
                o.filename = Some(file.into());
                o.strict = false;
                ctx.eval_with_options::<rquickjs::Value, _>(code, o).catch(&ctx).map_err(|e| self.failure(&ctx, state, e, file, code))
            };
            eval(BOOTSTRAP_FILE, &bootstrap(&self.names, self.maths.is_some()))?;
            for (file, code) in &self.preludes {
                eval(file, code)?;
            }
            let v = eval(SCRIPT_FILE, js)?;
            // `async` functions and `then` callbacks run after the script's last statement, under
            // the same limits.
            let broken = if state.ended() { None } else { ctx.drain_jobs().err() };
            if let Some(f) = lock(&state.fatal).take() {
                return Err(f.into_error());
            }
            if rejected.borrow().overflowed {
                let message = format!("more than {REJECTIONS} rejected promises had no handler at once");
                return Err(ScriptError::Runtime { line: None, column: None, message });
            }
            let first = rejected.borrow().list.first().map(|(_, reason)| reason.clone());
            let reason = match (first, broken) {
                (Some(reason), _) => Some(reason.restore(&ctx).map_err(|e| internal(e.to_string()))?),
                (None, Some(job)) => Some(job.into_value(&ctx).map_err(|e| internal(e.to_string()))?),
                (None, None) => None,
            };
            if let Some(reason) = reason {
                let error = match reason.as_object().cloned().and_then(Exception::from_object) {
                    Some(e) => CaughtError::Exception(e),
                    // A null the script could have made itself (`reject(null)`, under any name)
                    // is not surely the engine out of memory, so both are said.
                    None if reason.is_null() && (js.contains("null") || can_throw_null(js)) => {
                        let message = format!(
                            "unhandled rejection: null (the script's own, or it ran out of its {} MB of memory)",
                            self.limits.memory_bytes >> 20
                        );
                        return Err(ScriptError::Runtime { line: None, column: None, message });
                    }
                    None => CaughtError::Value(reason),
                };
                return Err(self.failure(&ctx, state, error, SCRIPT_FILE, js));
            }
            // A promise as the last expression (`main()`) stands for what it resolves to.
            let v = match v.as_promise() {
                Some(p) if p.state() == PromiseState::Pending => {
                    return Err(ScriptError::Runtime {
                        line: None,
                        column: None,
                        message: "the script ended on a promise that never settles".into(),
                    });
                }
                Some(p) => match p.result::<rquickjs::Value>() {
                    Some(r) => r.catch(&ctx).map_err(|e| self.failure(&ctx, state, e, SCRIPT_FILE, js))?,
                    None => v,
                },
                None => v,
            };
            if v.is_undefined() || v.is_function() {
                return Ok(Json::Null);
            }
            let written = ctx.json_stringify(v);
            // Writing the value runs the script's own `toJSON`: a limit or refusal there wins.
            if let Some(f) = lock(&state.fatal).take() {
                return Err(f.into_error());
            }
            match written {
                Ok(Some(s)) => {
                    let text = s.to_string().map_err(|e| internal(e.to_string()))?;
                    serde_json::from_str(&text).map_err(|e| {
                        if e.to_string().contains("recursion limit") {
                            ScriptError::Limit { limit: Limit::ValueDepth, value: JSON_DEPTH, call: None }
                        } else {
                            internal(format!("the script's value is not JSON: {e}"))
                        }
                    })
                }
                Ok(None) => Ok(Json::Null),
                Err(_) => Err(ScriptError::Runtime {
                    line: None,
                    column: None,
                    message: "the script's value can't be written as JSON (a cycle, or a BigInt)".into(),
                }),
            }
        })
    }

    /// The natives the bootstrap binds and then hides: one call into the profile's functions, the
    /// output, and the host's maths.
    fn install<'js>(&self, ctx: &Ctx<'js>, state: &Arc<State>, run: &Run) -> rquickjs::Result<()> {
        let g = ctx.globals();
        let (st, functions, context) = (state.clone(), self.functions.clone(), run.context.clone());
        let host = Function::new(ctx.clone(), move |name: String, args: String, line: f64, column: f64| -> String {
            let position = (line >= 1.0 && column >= 1.0).then_some((line as usize, column as usize));
            host_call(&st, &functions, &context, &name, &args, position).to_string()
        })?;
        g.set("__sc_host", host)?;
        let st = state.clone();
        g.set("__sc_print", Function::new(ctx.clone(), move |text: String| st.write(&text))?)?;
        if let Some(m) = self.maths {
            let unary: [(&str, fn(f64) -> f64); 16] = [
                ("sin", m.sin),
                ("cos", m.cos),
                ("tan", m.tan),
                ("asin", m.asin),
                ("acos", m.acos),
                ("atan", m.atan),
                ("sinh", m.sinh),
                ("cosh", m.cosh),
                ("tanh", m.tanh),
                ("asinh", m.asinh),
                ("acosh", m.acosh),
                ("atanh", m.atanh),
                ("exp", m.exp),
                ("log", m.ln),
                ("log10", m.log10),
                ("cbrt", m.cbrt),
            ];
            for (name, f) in unary {
                g.set(format!("__sc_math_{name}"), Function::new(ctx.clone(), move |x: f64| f(x))?)?;
            }
            let ln = m.ln;
            g.set("__sc_math_log2", Function::new(ctx.clone(), move |x: f64| ln(x) / std::f64::consts::LN_2)?)?;
            let binary: [(&str, fn(f64, f64) -> f64); 3] = [("atan2", m.atan2), ("pow", m.powf), ("hypot2", m.hypot)];
            for (name, f) in binary {
                g.set(format!("__sc_math_{name}"), Function::new(ctx.clone(), move |a: f64, b: f64| f(a, b))?)?;
            }
        }
        Ok(())
    }

    /// The typed error for a failed evaluation of `file`, whose text is `code`.
    fn failure<'js>(&self, ctx: &Ctx<'js>, state: &State, e: CaughtError<'js>, file: &str, code: &str) -> ScriptError {
        let error = self.classify(ctx, e, file, code);
        // Reading the error can run script code (a getter, `toJSON`): a limit or refusal there wins.
        match lock(&state.fatal).take() {
            Some(f) => f.into_error(),
            None => error,
        }
    }

    fn classify<'js>(&self, ctx: &Ctx<'js>, e: CaughtError<'js>, file: &str, code: &str) -> ScriptError {
        let out_of_memory = || ScriptError::Limit { limit: Limit::Memory, value: self.limits.memory_bytes as u64, call: None };
        match e {
            CaughtError::Exception(ex) => {
                let o = ex.as_object();
                let name: String = o.get("name").unwrap_or_else(|_| "Error".into());
                let message = ex.message().unwrap_or_default();
                let stack = ex.stack().unwrap_or_default();
                let (line, column) = position(&stack, SCRIPT_FILE).unzip();
                // The engine's own errors, by its exact words: a script's `throw new Error("out of
                // memory")` is not one.
                if name == "InternalError" && message == "out of memory" {
                    return out_of_memory();
                }
                if matches!(name.as_str(), "RangeError" | "InternalError")
                    && (message == "Maximum call stack size exceeded" || message.starts_with("stack overflow"))
                {
                    return ScriptError::Limit { limit: Limit::Stack, value: self.limits.stack_bytes as u64, call: None };
                }
                if name == "CommandError"
                    && let Ok(command) = o.get::<_, String>("command")
                {
                    let error = o
                        .get::<_, rquickjs::Value>("error")
                        .ok()
                        .and_then(|v| ctx.json_stringify(v).ok().flatten())
                        .and_then(|s| s.to_string().ok())
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .unwrap_or(Json::Null);
                    return ScriptError::Command { line, column, command, error };
                }
                // A frame outside the script (a prelude's own bug) is named, so it can be found.
                let elsewhere = match (line, first_frame(&stack)) {
                    (None, Some(frame)) => format!(" (at {frame})"),
                    _ => String::new(),
                };
                if name == "SyntaxError" && file == SCRIPT_FILE {
                    return ScriptError::Compile { line, column, message: format!("{message}{elsewhere}") };
                }
                ScriptError::Runtime { line, column, message: format!("{name}: {message}{elsewhere}") }
            }
            // With no room left even for its "out of memory" error the engine throws null instead.
            CaughtError::Value(v) if v.is_null() && !can_throw_null(code) => out_of_memory(),
            CaughtError::Value(v) => {
                let text = ctx
                    .json_stringify(v.clone())
                    .ok()
                    .flatten()
                    .and_then(|s| s.to_string().ok())
                    .unwrap_or_else(|| v.as_string().and_then(|s| s.to_string().ok()).unwrap_or_else(|| "a value".into()));
                ScriptError::Runtime {
                    line: None,
                    column: None,
                    message: format!("uncaught thrown value {text}: throw an Error (`throw new Error(\"...\")`) to get its line"),
                }
            }
            CaughtError::Error(e) => {
                let m = e.to_string();
                if matches!(e, rquickjs::Error::Allocation) || m == "out of memory" { out_of_memory() } else { ScriptError::Internal { message: m } }
            }
        }
    }
}

/// One call from the script into a profile function, as the JSON envelope the bootstrap reads:
/// `{ok}`, `{failed}`, `{command, error, message}` or `{fatal}`.
fn host_call(
    state: &State,
    functions: &HashMap<String, HostFn>,
    context: &Arc<Json>,
    name: &str,
    args: &str,
    position: Option<(usize, usize)>,
) -> Json {
    if state.ended() {
        return json!({"fatal": true});
    }
    let calls = state.host_calls.fetch_add(1, Ordering::Relaxed) + 1;
    if calls > state.limits.host_calls {
        state.end(Fatal::Limit(Limit::HostCalls, state.limits.host_calls, None));
        return json!({"fatal": true});
    }
    let Some(f) = functions.get(name) else {
        return json!({"failed": format!("{name} is not a function this runtime has")});
    };
    let args: Vec<Json> = match serde_json::from_str::<Json>(args) {
        Ok(Json::Array(a)) => a,
        Ok(other) => vec![other],
        Err(e) => return json!({"failed": format!("{name}: its arguments are not JSON: {e}")}),
    };
    let stopped = || state.controls().is_some();
    let call = Call { name, context, position, stopped: &stopped };
    let out = f(&call, &args);
    if let Some(why) = state.controls() {
        state.end(why);
        return json!({"fatal": true});
    }
    match out {
        Ok(v) => json!({"ok": v}),
        Err(HostError::Failed(m)) => json!({"failed": m}),
        Err(HostError::Command { command, error }) => {
            let detail = error.get("message").and_then(Json::as_str).map(str::to_owned).unwrap_or_else(|| match &error {
                Json::String(s) => s.clone(),
                other => other.to_string(),
            });
            json!({"command": command, "error": error, "message": format!("{command}: {detail}")})
        }
        Err(HostError::Refused { kind, message }) => {
            state.end(Fatal::Refused { kind, message });
            json!({"fatal": true})
        }
    }
}

/// Whether the script `js` can throw null itself: it has a `throw` of something other than a new
/// object. It has no code from strings (see [`bootstrap`]), so its text tells. The word in a string or
/// a comment counts too.
fn can_throw_null(js: &str) -> bool {
    let mut words = js.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$'))).filter(|w| !w.is_empty());
    while let Some(word) = words.next() {
        if word == "throw" && words.next() != Some("new") {
            return true;
        }
    }
    false
}

/// The first frame of a QuickJS stack in `file`: `(line, column)`.
fn position(stack: &str, file: &str) -> Option<(usize, usize)> {
    let tag = format!("{file}:");
    stack.lines().find_map(|frame| {
        // The whole file name: `prelude-script.ts:` is not `script.ts:`.
        let at = frame.match_indices(&tag).map(|(i, _)| i).find(|&i| i == 0 || matches!(frame.as_bytes().get(i - 1), Some(b' ' | b'(')))?;
        let mut nums = frame[at + tag.len()..].split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty());
        let line = nums.next()?.parse().ok()?;
        let column = nums.next().and_then(|c| c.parse().ok()).unwrap_or(1);
        Some((line, column))
    })
}

/// The first frame's `file:line:column`, for an error raised outside the script.
fn first_frame(stack: &str) -> Option<String> {
    let frame = stack.lines().map(str::trim).find(|l| l.starts_with("at "))?;
    let inner = frame.rsplit_once('(').map_or(&frame[3..], |(_, r)| r.trim_end_matches(')'));
    Some(inner.to_owned())
}

/// The bootstrap: binds every profile function under its dotted name, `console`, the maths, and
/// removes what a sandboxed, deterministic run must not have. The natives it uses are then hidden.
fn bootstrap(names: &[String], maths: bool) -> String {
    let names = serde_json::to_string(names).unwrap_or_else(|_| "[]".into());
    let script = SCRIPT_FILE.replace('.', "\\.");
    format!(
        r#"(function () {{
'use strict';
var g = globalThis, host = g.__sc_host, print = g.__sc_print;
delete g.__sc_host; delete g.__sc_print;
// The intrinsics `call` needs, taken before a profile function can replace a global of the same name.
var finite = Number.isFinite, kindOf = Object.prototype.toString, toNumber = Number;
var at = /[ (]{script}:(\d+):(\d+)/;
function call(name, args) {{
  var m = at.exec(new Error().stack || ''), line = m ? +m[1] : 0, column = m ? +m[2] : 0;
  // JSON has no NaN or Infinity: written as they are they became null, which a command reads as a
  // parameter left out, so a miscalculated depth was a default one and nothing said so.
  var what = name === 'cmd' && typeof args[0] === 'string' ? args[0] : name;
  var text = JSON.stringify(args, function (k, v) {{
    // JSON unboxes a `new Number(x)` after this function has seen it, as the number x.
    if (v !== null && typeof v === 'object' && kindOf.call(v) === '[object Number]') v = toNumber(v);
    if (typeof v === 'number' && !finite(v)) {{
      throw new RangeError(what + ': ' + (Array.isArray(this) ? 'item ' + k : '`' + k + '`') + ' is ' + v + ', not a number a command can take');
    }}
    return v;
  }});
  var r = JSON.parse(host(name, text, line, column));
  if (r.fatal) {{ for (;;) {{}} }}
  if ('ok' in r) return r.ok;
  var e;
  if (r.command !== undefined) {{ e = new Error(r.message); e.name = 'CommandError'; e.command = r.command; e.error = r.error; }}
  else {{ e = new Error(r.failed); e.name = 'HostError'; }}
  throw e;
}}
function bind(name) {{
  var parts = name.split('.'), o = g;
  for (var i = 0; i < parts.length - 1; i++) {{ if (o[parts[i]] == null) o[parts[i]] = {{}}; o = o[parts[i]]; }}
  var last = parts[parts.length - 1], prev = o[last];
  var f = function () {{ return call(name, Array.prototype.slice.call(arguments)); }};
  if (prev != null) for (var k in prev) f[k] = prev[k];
  o[last] = f;
}}
var names = {names};
for (var i = 0; i < names.length; i++) bind(names[i]);
// What JSON writes as `{{}}`, `null` or nothing (an error, NaN, a function) or refuses (a BigInt) is
// written as its own words, so printing a caught error says what went wrong.
var ErrorType = Error, text = String;
// A proxy's trap may throw on the question: it is then no error, and prints as JSON writes it.
function isError(v) {{ try {{ return v instanceof ErrorType; }} catch (e) {{ return false; }} }}
function reveal(k, v) {{
  if (isError(v)) return text(v);
  if (typeof v === 'bigint' || (typeof v === 'number' && !finite(v))) return text(v);
  return v;
}}
function show(x) {{
  if (typeof x === 'string') return x;
  if (typeof x === 'function') return '[function]';
  var shown = reveal('', x);
  if (shown !== x) return shown;
  var json = JSON.stringify(x, reveal);
  // An object whose `toJSON` gives nothing may have no words of its own either.
  return json !== undefined ? json : (typeof x === 'symbol' ? text(x) : 'undefined');
}}
var log = function () {{ print(Array.prototype.map.call(arguments, show).join(' ')); }};
g.console = {{ log: log, info: log, warn: log, error: log, debug: log }};
g.print = log;
var transcendental = ['sin', 'cos', 'tan', 'asin', 'acos', 'atan', 'atan2', 'sinh', 'cosh', 'tanh', 'asinh', 'acosh', 'atanh',
  'exp', 'expm1', 'log', 'log1p', 'log10', 'log2', 'cbrt', 'pow', 'hypot'];
for (var j = 0; j < transcendental.length; j++) {{
  var n = transcendental[j], native = g['__sc_math_' + n];
  if ({maths} && typeof native === 'function') Math[n] = native; else delete Math[n];
  delete g['__sc_math_' + n];
}}
if ({maths}) {{
  var h2 = g.__sc_math_hypot2;
  Math.hypot = function () {{ var r = 0; for (var i = 0; i < arguments.length; i++) r = h2(r, +arguments[i]); return r; }};
}}
delete g.__sc_math_hypot2;
delete Math.random;
// No clock and no garbage-collector timing: Context::full adds QuickJS-NG's `performance`
// (JS_AddPerformance), and WeakRef / FinalizationRegistry would let a script see when the
// collector ran. Atomics and SharedArrayBuffer have no use without threads (Atomics.wait blocks).
// Promise jobs run after the script (see `evaluate`); queueMicrotask has no promise to report
// its error through, so it stays out.
var nondeterministic = ['Date', 'performance', 'WeakRef', 'FinalizationRegistry', 'Atomics', 'SharedArrayBuffer', 'queueMicrotask'];
for (var d = 0; d < nondeterministic.length; d++) delete g[nondeterministic[d]];
// No code from strings: eval and the Function constructors would run source the stripper never
// saw (its refusals, `**` among them, would not hold). Every function kind's constructor throws.
var noStrings = function () {{ throw new TypeError('code from strings (eval, new Function) is not allowed in a script: write the code itself'); }};
var kinds = [function () {{}}, function* () {{}}, async function () {{}}, async function* () {{}}];
for (var k = 0; k < kinds.length; k++) {{
  Object.defineProperty(Object.getPrototypeOf(kinds[k]), 'constructor', {{ value: noStrings, writable: false, configurable: false }});
}}
delete g.eval;
delete g.Function;
}})();
"#
    )
}
