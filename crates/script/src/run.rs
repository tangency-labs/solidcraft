//! The runtime: the one place a Rhai `Engine` is built (docs/design/scripting.md, sections 1
//! and 2), and the two ways to run code on it.
//!
//! The engine limits, `disable_symbol("eval")` and the source size check are adapted from #23175's
//! `generator/script.rs`, by Ray Kholodovsky, as is the general half of its `map_error`.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use rhai::packages::{
    BasicArrayPackage, BasicFnPackage, BasicIteratorPackage, BasicMapPackage, BasicStringPackage, BitFieldPackage, LanguageCorePackage, LogicPackage,
    MoreStringPackage, Package,
};
use std::collections::BTreeMap;

use rhai::{
    AST, CallFnOptions, Dynamic, Engine, EvalAltResult, FLOAT, FuncRegistration, INT, Map, Module, NativeCallContext, ParseError, ParseErrorType,
    Position, Scope,
};
use serde_json::Value as Json;

use crate::error::{CancelReason, HostError, ProfileError, ScriptError};
use crate::limits::{Limit, Limits};
use crate::value::{ValueError, from_dynamic, nests_deeper_than, to_dynamic};
use crate::{Call, HostFn, Profile, maths};

/// How often (in operations) the progress hook asks the run's Stop and clock.
const CHECK_EVERY: u64 = 256;

/// Is the run stopped? The app passes its Stop here.
pub type StopFn = Arc<dyn Fn() -> bool + Send + Sync>;
/// Milliseconds on a steady clock. The host passes one because wasm has no `std::time`.
pub type ClockFn = Arc<dyn Fn() -> u64 + Send + Sync>;

/// What one run gets beside the code: a context value, a Stop and a clock.
#[derive(Clone, Default)]
pub struct Run {
    context: Arc<Json>,
    stop: Option<StopFn>,
    clock: Option<ClockFn>,
}

impl Run {
    pub fn new() -> Run {
        Run::default()
    }

    /// A value host functions see as [`Call::context`] on this run.
    pub fn context(mut self, context: Json) -> Run {
        self.context = Arc::new(context);
        self
    }

    /// End the run as [`CancelReason::Stop`] once `stopped` says so. It is asked every few
    /// hundred operations and after each host call.
    pub fn stop_when(mut self, stopped: impl Fn() -> bool + Send + Sync + 'static) -> Run {
        self.stop = Some(Arc::new(stopped));
        self
    }

    /// The clock the wall time is counted on, in milliseconds. Without one, a desktop build uses
    /// `std::time::Instant` and a wasm build has no wall time (the operation limit still holds).
    pub fn clock_ms(mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) -> Run {
        self.clock = Some(Arc::new(clock));
        self
    }
}

/// What a run gave back.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// The script's value: the last expression, `return`, or `exit(value)`.
    pub value: Json,
    /// What `print` and `debug` wrote, one line each.
    pub output: String,
}

/// A script compiled for [`Runtime::call`]: its functions only, so the top level never runs.
#[derive(Clone)]
pub struct Compiled {
    ast: AST,
}

impl Compiled {
    /// Whether the script defines `name` with `arity` parameters.
    pub fn defines(&self, name: &str, arity: usize) -> bool {
        self.ast.iter_functions().any(|f| f.name == name && f.params.len() == arity)
    }

    /// The functions the script defines, with their parameter counts.
    pub fn functions(&self) -> Vec<(String, usize)> {
        self.ast.iter_functions().map(|f| (f.name.to_string(), f.params.len())).collect()
    }
}

/// Why the runtime itself ended a run, recorded where Rhai only carries "terminated".
#[derive(Clone, Debug)]
enum Stopped {
    Cancelled(CancelReason),
    Limit(Limit, u64, Option<String>),
    Refused { kind: String, message: String },
}

#[derive(Default)]
struct Control {
    context: Arc<Json>,
    stop: Option<StopFn>,
    clock: Option<ClockFn>,
    /// Clock reading at which the run ends, and the wall time it came from.
    deadline: Option<(u64, u64)>,
}

/// One run's state, shared with the engine's hooks and the host functions.
#[derive(Default)]
struct State {
    /// A reason is in `stopped`: the next operation ends the run.
    pending: AtomicBool,
    stopped: Mutex<Option<Stopped>>,
    output: Mutex<String>,
    host_calls: AtomicU64,
    control: Mutex<Control>,
}

/// A lock that a panic in another run can't poison for good: the state is reset per run.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn terminated() -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorTerminated(Dynamic::UNIT, Position::NONE))
}

fn thrown(message: impl Into<String>) -> Box<EvalAltResult> {
    Box::new(EvalAltResult::ErrorRuntime(Dynamic::from(message.into()), Position::NONE))
}

impl State {
    /// Record why the run ends (the first reason wins) and return the error that ends it.
    fn stop(&self, why: Stopped) -> Box<EvalAltResult> {
        let mut s = lock(&self.stopped);
        if s.is_none() {
            *s = Some(why);
        }
        self.pending.store(true, Ordering::Release);
        terminated()
    }

    /// Stop or the deadline, if either has come.
    fn controls(&self) -> Option<Stopped> {
        let c = lock(&self.control);
        if c.stop.as_ref().is_some_and(|s| s()) {
            return Some(Stopped::Cancelled(CancelReason::Stop));
        }
        if let (Some(clock), Some((at, ms))) = (&c.clock, c.deadline)
            && clock() >= at
        {
            return Some(Stopped::Cancelled(CancelReason::Deadline { ms }));
        }
        None
    }

    fn write(&self, text: &str, limit: usize) {
        let mut out = lock(&self.output);
        if out.len().saturating_add(text.len()).saturating_add(1) > limit {
            drop(out);
            let _ = self.stop(Stopped::Limit(Limit::Output, limit as u64, None));
            return;
        }
        out.push_str(text);
        out.push('\n');
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn default_clock() -> Option<ClockFn> {
    let start = std::time::Instant::now();
    Some(Arc::new(move || u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)))
}

#[cfg(target_arch = "wasm32")]
fn default_clock() -> Option<ClockFn> {
    None
}

/// A profile's engine, ready to run code. Runs on one runtime take turns.
pub struct Runtime {
    engine: Engine,
    state: Arc<State>,
    limits: Limits,
    /// Every name a script can call, for "did you mean" on an unknown one.
    names: Vec<String>,
    gate: Mutex<()>,
}

/// The names [`maths::register_exact`] and the loaded packages give every script, for suggestions.
const HELPERS: &[&str] = &[
    "PI",
    "E",
    "sqrt",
    "floor",
    "ceiling",
    "ceil",
    "round",
    "int",
    "fraction",
    "to_int",
    "to_float",
    "is_nan",
    "is_finite",
    "is_infinite",
    "abs",
    "sign",
    "is_zero",
    "is_odd",
    "is_even",
    "min",
    "max",
    "sum",
    "len",
    "range",
    "push",
    "pop",
    "filter",
    "map",
    "reduce",
    "contains",
    "keys",
    "values",
    "sort",
    "reverse",
    "split",
    "trim",
    "to_upper",
    "to_lower",
    "starts_with",
    "ends_with",
    "index_of",
    "sub_string",
    "parse_int",
    "parse_float",
    "to_string",
    "print",
    "debug",
    "type_of",
    "exit",
];
const DET: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sinh", "cosh", "tanh", "asinh", "acosh", "atanh", "exp", "ln", "log", "log10", "cbrt",
    "hypot", "pow",
];

impl Runtime {
    /// Build the engine for `profile`. Fails only on a profile mistake (a limit out of range, a
    /// function name a script can't call).
    pub fn new(profile: Profile) -> Result<Runtime, ProfileError> {
        profile.check()?;
        let state = Arc::new(State::default());
        let limits = profile.limits.clone();
        let mut engine = Engine::new_raw();

        // The checked packages only: no maths (libm), no arithmetic package (its float `**` is
        // libm's powf; Rhai's exact built-in operators cover the rest), no time, no blobs.
        engine.register_global_module(LanguageCorePackage::new().as_shared_module());
        engine.register_global_module(LogicPackage::new().as_shared_module());
        engine.register_global_module(BitFieldPackage::new().as_shared_module());
        engine.register_global_module(BasicStringPackage::new().as_shared_module());
        engine.register_global_module(MoreStringPackage::new().as_shared_module());
        engine.register_global_module(BasicIteratorPackage::new().as_shared_module());
        engine.register_global_module(BasicFnPackage::new().as_shared_module());
        engine.register_global_module(BasicArrayPackage::new().as_shared_module());
        engine.register_global_module(BasicMapPackage::new().as_shared_module());

        // Registered functions must win over the built-in operators (the det `**`).
        engine.set_fast_operators(false);
        // An undefined variable is a compile error with its position, not a run-time surprise.
        engine.set_strict_variables(true);

        engine.set_max_operations(limits.operations);
        engine.set_max_call_levels(limits.call_depth);
        engine.set_max_expr_depths(limits.expression_depth, limits.function_expression_depth);
        engine.set_max_string_size(limits.string_bytes);
        engine.set_max_array_size(limits.array_items);
        engine.set_max_map_size(limits.map_entries);
        engine.set_max_variables(limits.variables);
        engine.set_max_modules(0);

        // new_raw installs no module resolver; `import` and `eval` are not even words. `this`
        // goes too: it is the one way to reach a value without reading a variable (below).
        engine.disable_symbol("eval");
        engine.disable_symbol("import");
        engine.disable_symbol("this");

        // Rhai bounds sizes but not nesting, and printing, comparing, copying or dropping a value
        // thousands of levels deep recurses that deep. Every value a script builds on comes from
        // reading a variable, so a variable read deeper than the limit ends the run: no value in
        // a run nests deeper than the limit plus the expression depth.
        // The same read catches a map grown by `m[key] = value`, which Rhai only measures later.
        let s = state.clone();
        let l = limits.clone();
        // Rhai marks on_var volatile (it may change in a later Rhai); the tests below fail if it does.
        #[allow(deprecated)]
        engine.on_var(move |name, _, context| {
            let Some(v) = context.scope().get(name) else { return Ok(None) };
            if v.as_map_ref().is_ok_and(|m| m.len() > l.map_entries) {
                return Err(s.stop(Stopped::Limit(Limit::MapSize, l.map_entries as u64, None)));
            }
            if v.as_array_ref().is_ok_and(|a| a.len() > l.array_items) {
                return Err(s.stop(Stopped::Limit(Limit::ArraySize, l.array_items as u64, None)));
            }
            if nests_deeper_than(v, l.value_depth) {
                return Err(s.stop(Stopped::Limit(Limit::ValueDepth, l.value_depth as u64, None)));
            }
            Ok(None)
        });

        let s = state.clone();
        let out_limit = limits.output_bytes;
        engine.on_print(move |text| s.write(text, out_limit));
        let s = state.clone();
        engine.on_debug(move |text, _, pos| match pos.line() {
            Some(line) => s.write(&format!("[line {line}] {text}"), out_limit),
            None => s.write(text, out_limit),
        });
        let s = state.clone();
        engine.on_progress(move |ops| {
            if s.pending.load(Ordering::Acquire) {
                return Some(Dynamic::UNIT);
            }
            if ops % CHECK_EVERY == 0
                && let Some(why) = s.controls()
            {
                let _ = s.stop(why);
                return Some(Dynamic::UNIT);
            }
            None
        });

        // Core's `sleep` blocks without the progress hook, so it would outrun the deadline.
        let no_sleep =
            || -> Result<(), Box<EvalAltResult>> { Err(thrown("sleep is not available: a script can't wait; it runs to its end at once")) };
        engine.register_fn("sleep", move |_: INT| no_sleep());
        engine.register_fn("sleep", move |_: FLOAT| no_sleep());

        maths::register_exact(&mut engine);
        let mut names: Vec<String> = HELPERS.iter().map(|n| n.to_string()).collect();
        match profile.maths {
            Some(m) => {
                maths::register_det(&mut engine, m);
                names.extend(DET.iter().map(|n| n.to_string()));
            }
            None => maths::register_no_float_pow(&mut engine),
        }
        for (name, arity, f) in profile.functions {
            names.push(name.clone());
            register_host(&mut engine, &state, &limits, name, arity, f);
        }
        let mut modules: BTreeMap<String, Module> = BTreeMap::new();
        for (path, f) in profile.namespaced {
            let full = path.join("::");
            names.push(full.clone());
            let invoke = invoker(&state, &limits, full, f);
            insert_namespaced(&mut modules, &path, invoke);
        }
        for (name, module) in modules {
            names.push(name.clone());
            engine.register_static_module(name, module.into());
        }
        names.sort();
        names.dedup();
        Ok(Runtime { engine, state, limits, names, gate: Mutex::new(()) })
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Run a whole script from the top.
    pub fn run(&self, source: &str, run: &Run) -> Result<Outcome, ScriptError> {
        let _turn = lock(&self.gate);
        guarded(|| {
            let ast = self.parse(source)?;
            self.begin(run);
            let result = self.engine.eval_ast_with_scope::<Dynamic>(&mut Scope::new(), &ast);
            self.finish(result)
        })
    }

    /// Compile a script for [`Runtime::call`]. Its top level is kept out: only its functions run.
    pub fn compile(&self, source: &str) -> Result<Compiled, ScriptError> {
        let _turn = lock(&self.gate);
        guarded(|| Ok(Compiled { ast: self.parse(source)?.clone_functions_only() }))
    }

    /// Call the script function `name` with `args`.
    pub fn call(&self, script: &Compiled, name: &str, args: &[Json], run: &Run) -> Result<Outcome, ScriptError> {
        let _turn = lock(&self.gate);
        guarded(|| {
            if !script.defines(name, args.len()) {
                let have = script.functions().into_iter().map(|(n, a)| format!("{n}({a})")).collect::<Vec<_>>();
                let have = if have.is_empty() { "none".to_owned() } else { have.join(", ") };
                return Err(ScriptError::Runtime {
                    line: None,
                    column: None,
                    message: format!("the script defines no function `{name}` with {} parameter(s); it defines: {have}", args.len()),
                });
            }
            let mut values = Vec::with_capacity(args.len());
            for (i, a) in args.iter().enumerate() {
                values.push(to_dynamic(a, &self.limits).map_err(|e| value_error(e, &format!("argument {} of {name}", i + 1)))?);
            }
            self.begin(run);
            let options = CallFnOptions::new().eval_ast(false).rewind_scope(true);
            let result = self.engine.call_fn_with_options::<Dynamic>(options, &mut Scope::new(), &script.ast, name, values);
            self.finish(result)
        })
    }

    fn parse(&self, source: &str) -> Result<AST, ScriptError> {
        if source.len() > self.limits.source_bytes {
            return Err(ScriptError::Limit { limit: Limit::SourceSize, value: self.limits.source_bytes as u64, call: None });
        }
        let mut constants = Scope::new();
        for (name, value) in maths::CONSTANTS {
            constants.push_constant(*name, *value);
        }
        self.engine.compile_with_scope(&constants, source).map_err(|e| {
            let mut error = compile_error(&e, &self.limits);
            if let (ParseErrorType::ModuleUndefined(name), ScriptError::Compile { message, .. }) = (e.err_type(), &mut error) {
                *message = format!("no namespace `{name}`{}", hint(&closest(name, &self.names)));
            }
            error
        })
    }

    fn begin(&self, run: &Run) {
        let s = &self.state;
        *lock(&s.stopped) = None;
        lock(&s.output).clear();
        s.host_calls.store(0, Ordering::Relaxed);
        let clock = run.clock.clone().or_else(default_clock);
        let deadline = clock.as_ref().map(|c| (c().saturating_add(self.limits.wall_ms), self.limits.wall_ms));
        *lock(&s.control) = Control { context: run.context.clone(), stop: run.stop.clone(), clock, deadline };
        s.pending.store(false, Ordering::Release);
    }

    fn finish(&self, result: Result<Dynamic, Box<EvalAltResult>>) -> Result<Outcome, ScriptError> {
        let s = &self.state;
        let output = std::mem::take(&mut *lock(&s.output));
        // A reason the runtime recorded outranks what Rhai reports (it only says "terminated"),
        // and catches one that came after the last operation (output on the last line).
        if let Some(why) = lock(&s.stopped).take() {
            return Err(match why {
                Stopped::Cancelled(reason) => ScriptError::Cancelled { reason },
                Stopped::Limit(limit, value, call) => ScriptError::Limit { limit, value, call },
                Stopped::Refused { kind, message } => ScriptError::Refused { kind, message },
            });
        }
        let value = match result {
            Ok(v) => v,
            Err(e) => match *e {
                EvalAltResult::Exit(v, _) => v,
                other => return Err(self.runtime_error(other)),
            },
        };
        let value = from_dynamic(&value, &self.limits).map_err(|e| value_error(e, "the script's result"))?;
        Ok(Outcome { value, output })
    }

    /// A Rhai error as a [`ScriptError`], with the innermost position and, for an unknown
    /// function, the closest names.
    fn runtime_error(&self, e: EvalAltResult) -> ScriptError {
        // Unwrap calls into script functions, naming them on the way.
        let mut e = e;
        let mut within = Vec::new();
        let mut outer = Position::NONE;
        while let EvalAltResult::ErrorInFunctionCall(name, _, inner, pos) = e {
            within.push(name);
            if outer.is_none() {
                outer = pos;
            }
            e = *inner;
        }
        let pos = if e.position().is_none() { outer } else { e.position() };
        let (line, column) = (pos.line(), pos.position());
        let inside = if within.is_empty() { String::new() } else { format!(" (in {})", within.join(" > ")) };
        let l = &self.limits;
        match e {
            EvalAltResult::ErrorTooManyOperations(_) => ScriptError::Limit { limit: Limit::Operations, value: l.operations, call: None },
            EvalAltResult::ErrorStackOverflow(_) => ScriptError::Limit { limit: Limit::CallDepth, value: l.call_depth as u64, call: None },
            EvalAltResult::ErrorTooManyVariables(_) => ScriptError::Limit { limit: Limit::Variables, value: l.variables as u64, call: None },
            EvalAltResult::ErrorDataTooLarge(what, _) => {
                let (limit, value) = if what.contains("string") {
                    (Limit::StringSize, l.string_bytes as u64)
                } else if what.contains("map") {
                    (Limit::MapSize, l.map_entries as u64)
                } else {
                    (Limit::ArraySize, l.array_items as u64)
                };
                ScriptError::Limit { limit, value, call: None }
            }
            // Terminated with no recorded reason: only Stop ends a run this way.
            EvalAltResult::ErrorTerminated(..) => ScriptError::Cancelled { reason: CancelReason::Stop },
            EvalAltResult::ErrorParsing(p, _) => ScriptError::Compile { line, column, message: parse_message(&p, l) },
            EvalAltResult::ErrorRuntime(d, _) => {
                if let Some(m) = d.read_lock::<Map>()
                    && m.len() == 2
                    && let (Some(command), Some(error)) = (m.get("command"), m.get("error"))
                    && let Ok(command) = command.clone().into_string()
                {
                    let error = from_dynamic(error, l).unwrap_or_else(|_| Json::String(error.to_string()));
                    return ScriptError::Command { line, column, command, error };
                }
                let text = if d.is_string() { d.to_string() } else { format!("the script threw {d}") };
                ScriptError::Runtime { line, column, message: format!("{text}{inside}") }
            }
            EvalAltResult::ErrorFunctionNotFound(sig, _) => {
                let name = sig.split([' ', '(']).next().unwrap_or(&sig).to_owned();
                // Only names are suggested: an operator on the wrong types has no near miss.
                let near =
                    if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':') { closest(&name, &self.names) } else { Vec::new() };
                let hint = if near.is_empty() {
                    String::new()
                } else {
                    format!("; did you mean {}?", near.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(" or "))
                };
                ScriptError::Runtime { line, column, message: format!("no function `{sig}`{hint}{inside}") }
            }
            EvalAltResult::ErrorModuleNotFound(name, _) => {
                let near = closest(&name, &self.names);
                let hint = if near.is_empty() {
                    String::new()
                } else {
                    format!("; did you mean {}?", near.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(" or "))
                };
                ScriptError::Runtime { line, column, message: format!("no namespace `{name}`{hint}{inside}") }
            }
            mut other => {
                other.clear_position();
                ScriptError::Runtime { line, column, message: format!("{other}{inside}") }
            }
        }
    }
}

/// Run `f`, turning a panic that escaped into [`ScriptError::Internal`] (wasm aborts instead,
/// so there the limits are the defence).
fn guarded<T>(f: impl FnOnce() -> Result<T, ScriptError>) -> Result<T, ScriptError> {
    match std::panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(p) => {
            let message =
                p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "a panic".into());
            Err(ScriptError::Internal { message })
        }
    }
}

fn value_error(e: ValueError, what: &str) -> ScriptError {
    match e {
        ValueError::Limit(limit, value) => ScriptError::Limit { limit, value, call: None },
        ValueError::Type(m) => ScriptError::Runtime { line: None, column: None, message: format!("{what}: {m}") },
    }
}

fn parse_message(e: &ParseErrorType, l: &Limits) -> String {
    match e {
        ParseErrorType::ExprTooDeep => format!(
            "an expression nests too deeply: {} levels at the top level, {} in a function (limit {}); split it up with variables",
            l.expression_depth,
            l.function_expression_depth,
            Limit::ExpressionDepth.as_str()
        ),
        ParseErrorType::Reserved(word) if word == "eval" => "`eval` is not available: a script can't run code from text".into(),
        ParseErrorType::Reserved(word) if word == "import" => {
            "`import` is not available: a script has no modules to load; everything it may use is already there".into()
        }
        ParseErrorType::Reserved(word) => {
            format!(
                "`{word}` is a reserved word and can't be a name; as a map key write it quoted, `#{{ \"{word}\": ... }}`, and read it back as `m[\"{word}\"]`"
            )
        }
        other => {
            let text = other.to_string();
            if text.contains("'eval' is disabled") {
                parse_message(&ParseErrorType::Reserved("eval".into()), l)
            } else if text.contains("'import' is disabled") {
                parse_message(&ParseErrorType::Reserved("import".into()), l)
            } else {
                text
            }
        }
    }
}

fn compile_error(e: &ParseError, l: &Limits) -> ScriptError {
    let pos = e.position();
    ScriptError::Compile { line: pos.line(), column: pos.position(), message: parse_message(e.err_type(), l) }
}

/// "; did you mean `a` or `b`?", or nothing.
fn hint(near: &[String]) -> String {
    if near.is_empty() {
        String::new()
    } else {
        format!("; did you mean {}?", near.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(" or "))
    }
}

/// The names closest to `name` (edit distance at most 2, or a third of its length).
fn closest(name: &str, names: &[String]) -> Vec<String> {
    let most = (name.len() / 3).max(2);
    let mut scored: Vec<(usize, &String)> =
        names.iter().filter(|n| n.len().abs_diff(name.len()) <= most).map(|n| (distance(name, n), n)).filter(|(d, _)| *d <= most && *d > 0).collect();
    scored.sort();
    scored.into_iter().take(3).map(|(_, n)| n.clone()).collect()
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for j in 0..b.len() {
            let cur = row[j + 1];
            row[j + 1] = if b.get(j) == Some(&ca) { prev } else { 1 + prev.min(cur).min(row[j]) };
            prev = cur;
        }
    }
    row.last().copied().unwrap_or(0)
}

/// One host function as the runtime calls it: arguments to JSON, the call, its result back, every
/// step bounded.
type Invoke = Arc<dyn Fn(&[&Dynamic]) -> Result<Dynamic, Box<EvalAltResult>> + Send + Sync>;

fn invoker(state: &Arc<State>, limits: &Limits, name: String, f: HostFn) -> Invoke {
    let (state, limits, fname) = (state.clone(), limits.clone(), name);
    Arc::new(move |args: &[&Dynamic]| -> Result<Dynamic, Box<EvalAltResult>> {
        let calls = state.host_calls.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        if calls > limits.host_calls {
            return Err(state.stop(Stopped::Limit(Limit::HostCalls, limits.host_calls, None)));
        }
        let mut json = Vec::with_capacity(args.len());
        for (i, a) in args.iter().enumerate() {
            match from_dynamic(a, &limits) {
                Ok(j) => json.push(j),
                Err(ValueError::Limit(l, v)) => return Err(state.stop(Stopped::Limit(l, v, Some(fname.clone())))),
                Err(ValueError::Type(m)) => return Err(thrown(format!("argument {} of {fname}: {m}", i + 1))),
            }
        }
        let context = lock(&state.control).context.clone();
        let stopped = || state.controls().is_some();
        let result = f(&Call { name: &fname, context: &context, stopped: &stopped }, &json);
        // Time spent inside the call counts toward the deadline, and Stop during it ends the run.
        if let Some(why) = state.controls() {
            return Err(state.stop(why));
        }
        match result {
            Ok(v) => to_dynamic(&v, &limits).map_err(|e| match e {
                ValueError::Limit(l, v) => state.stop(Stopped::Limit(l, v, Some(fname.clone()))),
                ValueError::Type(m) => thrown(format!("{fname} returned {m}")),
            }),
            Err(HostError::Failed(m)) => Err(thrown(m)),
            Err(HostError::Command { command, error }) => {
                let error = to_dynamic(&error, &limits).unwrap_or_else(|_| Dynamic::from(error.to_string()));
                let mut m = Map::new();
                m.insert("command".into(), Dynamic::from(command));
                m.insert("error".into(), error);
                Err(Box::new(EvalAltResult::ErrorRuntime(Dynamic::from_map(m), Position::NONE)))
            }
            Err(HostError::Refused { kind, message }) => Err(state.stop(Stopped::Refused { kind, message })),
        }
    })
}

/// Register one host function in the global namespace.
fn register_host(engine: &mut Engine, state: &Arc<State>, limits: &Limits, name: String, arity: usize, f: HostFn) {
    let invoke = invoker(state, limits, name.clone(), f);
    let types = vec![std::any::TypeId::of::<Dynamic>(); arity];
    engine.register_raw_fn(name, types, move |_ctx, args| -> Result<Dynamic, Box<EvalAltResult>> {
        let args: Vec<&Dynamic> = args.iter().map(|a| &**a).collect();
        invoke(&args)
    });
}

/// A host function's error at the call that made it: a qualified call doesn't place it itself.
fn placed(result: Result<Dynamic, Box<EvalAltResult>>, at: Position) -> Result<Dynamic, Box<EvalAltResult>> {
    result.map_err(|mut e| {
        if e.position().is_none() {
            e.set_position(at);
        }
        e
    })
}

/// Put a namespaced host function into its module tree (`path` is the namespaces, then the
/// function), called with no argument or one. It is volatile and impure, so the optimiser never
/// calls it ahead of the run or drops a call whose result is unused.
fn insert_namespaced(root: &mut BTreeMap<String, Module>, path: &[String], invoke: Invoke) {
    let [first, rest @ ..] = path else { return };
    let module = root.entry(first.clone()).or_default();
    insert_into(module, rest, invoke);
}

fn insert_into(module: &mut Module, path: &[String], invoke: Invoke) {
    match path {
        [] => {}
        [name] => {
            let none = invoke.clone();
            FuncRegistration::new(name.clone())
                .in_internal_namespace()
                .with_purity(false)
                .with_volatility(true)
                .set_into_module(module, move |ctx: NativeCallContext| -> Result<Dynamic, Box<EvalAltResult>> {
                    placed(none(&[]), ctx.call_position())
                });
            FuncRegistration::new(name.clone())
                .in_internal_namespace()
                .with_purity(false)
                .with_volatility(true)
                .set_into_module(module, move |ctx: NativeCallContext, a: Dynamic| -> Result<Dynamic, Box<EvalAltResult>> {
                    placed(invoke(&[&a]), ctx.call_position())
                });
        }
        [first, rest @ ..] => {
            let mut sub = match module.get_sub_module(first) {
                Some(m) => m.clone(),
                None => Module::new(),
            };
            insert_into(&mut sub, rest, invoke);
            module.set_sub_module(first.clone(), sub);
        }
    }
}
