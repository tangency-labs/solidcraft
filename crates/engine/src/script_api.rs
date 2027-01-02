//! TypeScript code mode's binding to the command registry (RFC #32260): every built command is a
//! function a script calls by its id (`solid.box({...})`), and [`declarations`] writes the
//! matching TypeScript declarations (a `.d.ts`) from the same registry, so the types an agent
//! reads and the functions it calls can't drift apart.
//!
//! The binding is a [`craft_script::ts::TsProfile`]: the runtime (QuickJS-NG with oxc's type
//! stripping, in `craft-script`) knows nothing of SolidCraft. What a call does is the host's
//! ([`ScriptHost`]): the MCP server's `run_script` runs each command as a `batch` step runs, with
//! its parameter check, a delta and the step's expectations.
//!
//! Every command function takes its parameters by name in one object, and optionally a second
//! object of step options (`{expect: {...}}`), which the host reads. `cmd(id, params, options?)`
//! reaches any command by its id, `expect({...})` checks the design as it is, and `check(ok, what)`
//! fails the script with `what` when `ok` is false. The transcendental `Math` functions are
//! solidcore's deterministic ones (`cad_geom::det`), as everywhere else in the app.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use craft_script::ts::{TsLimits, TsProfile};
use craft_script::{Call, HostError, Maths};
use serde_json::{Value, json};

/// What a script's calls do: the host that runs it decides.
pub trait ScriptHost: Send + Sync {
    /// Run command `id` with `params` (an object) and the step `options` the script gave
    /// (`{expect}` or nothing). Its result goes back to the script.
    fn command(&self, call: &Call<'_>, id: &str, params: Value, options: Option<Value>) -> Result<Value, HostError>;

    /// `expect({...})`: check the design as it is now against the numbers the script gives.
    fn expect(&self, call: &Call<'_>, expectation: Value) -> Result<Value, HostError>;
}

/// Commands a script never reaches: running or installing a plugin would start another runtime.
pub const NOT_IN_SCRIPTS: &[&str] = &["plugin.run", "plugin.install"];

/// The helpers every script has, on top of the commands. Kept small: modelling verbs belong in the
/// engine as commands, so every host (scripts, `batch`, the clients) gets the same ones.
pub const PRELUDE: &str = r#"function check(ok: unknown, what: string): void {
  if (!ok) { const e = new Error("check failed: " + what); e.name = "CheckFailed"; throw e; }
}
"#;

/// The file name the prelude's frames carry.
pub const PRELUDE_FILE: &str = "solidcraft.ts";

/// The id parts a script can write after a dot: an identifier (`solid.box`, not `view.3d`).
fn bindable(id: &str) -> bool {
    id.split('.')
        .all(|p| p.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        && !RESERVED_ROOTS.contains(&id.split('.').next().unwrap_or_default())
}

/// Words a command family can't be named in a script (`cmd` still reaches it): JavaScript's
/// reserved words and the names the runtime and prelude take.
const RESERVED_ROOTS: &[&str] = &[
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "export",
    "extends",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "let",
    "static",
    "enum",
    "await",
    "implements",
    "package",
    "protected",
    "interface",
    "private",
    "public",
    "cmd",
    "check",
    "expect",
    "console",
    "print",
    "Math",
    "JSON",
];

/// The ids a script can call by name: built, not refused, bindable.
pub fn script_commands() -> Vec<&'static str> {
    let mut ids: Vec<&'static str> = crate::command_specs()
        .into_iter()
        .filter(|s| s.planned.is_none() && !NOT_IN_SCRIPTS.contains(&s.id) && bindable(s.id))
        .map(|s| s.id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The commands `only` names (ids or families such as `sketch`), or all of them when it is empty.
pub fn selected(only: &[&str]) -> Vec<&'static str> {
    let named = |id: &str| {
        only.iter().any(|o| {
            let o = o.trim_end_matches('.');
            id == o || id.strip_prefix(o).is_some_and(|rest| rest.starts_with('.'))
        })
    };
    script_commands().into_iter().filter(|id| only.is_empty() || named(id)).collect()
}

/// solidcore's deterministic maths, for `Math.sin` and the rest.
pub fn maths() -> Maths {
    use cad_geom::det;
    Maths {
        sin: det::sin,
        cos: det::cos,
        tan: det::tan,
        asin: det::asin,
        acos: det::acos,
        atan: det::atan,
        atan2: det::atan2,
        sinh: det::sinh,
        cosh: det::cosh,
        tanh: det::tanh,
        asinh: det::asinh,
        acosh: det::acosh,
        atanh: det::atanh,
        exp: det::exp,
        ln: det::ln,
        log10: det::log10,
        log: det::log,
        powf: det::powf,
        powi: det::powi,
        cbrt: det::cbrt,
        hypot: det::hypot,
    }
}

fn object_or_empty(id: &str, v: Option<&Value>) -> Result<Value, HostError> {
    match v {
        None | Some(Value::Null) => Ok(json!({})),
        Some(v @ Value::Object(_)) => Ok(v.clone()),
        Some(_) => Err(HostError::failed(format!("{id} takes its parameters by name, in one object: {id}({{ name: value, ... }})"))),
    }
}

fn options_of(id: &str, v: Option<&Value>) -> Result<Option<Value>, HostError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v @ Value::Object(_)) => Ok(Some(v.clone())),
        Some(_) => Err(HostError::failed(format!("{id}: its second argument is the step's options, an object: {{ expect: {{ bodies: 1 }} }}"))),
    }
}

/// The profile a model script runs on: every command, `cmd`, `expect`, the prelude and the
/// deterministic maths, with `host` behind them.
pub fn profile(limits: TsLimits, host: Arc<dyn ScriptHost>) -> TsProfile {
    let mut p = TsProfile::new(limits).maths(maths()).prelude(PRELUDE_FILE, PRELUDE);
    for id in script_commands() {
        let h = host.clone();
        p = p.function(id, move |call, args| {
            if args.len() > 2 {
                return Err(HostError::failed(format!("{id} takes one object of parameters and, optionally, one of step options")));
            }
            let params = object_or_empty(id, args.first())?;
            let options = options_of(id, args.get(1))?;
            h.command(call, id, params, options)
        });
    }
    let h = host.clone();
    p = p.function("cmd", move |call, args| {
        let Some(id) = args.first().and_then(Value::as_str) else {
            return Err(HostError::failed("cmd takes a command id first: cmd(\"solid.box\", { length: 10, ... })"));
        };
        let spec = crate::find_command(id).filter(|s| s.planned.is_none());
        let Some(spec) = spec else {
            let near = crate::cmd::did_you_mean(id);
            return Err(HostError::failed(format!("cmd: `{id}` is not a command{near}")));
        };
        if NOT_IN_SCRIPTS.contains(&spec.id) {
            return Err(HostError::failed(format!("cmd: `{}` can't run inside a script", spec.id)));
        }
        let params = object_or_empty(spec.id, args.get(1))?;
        let options = options_of(spec.id, args.get(2))?;
        h.command(call, spec.id, params, options)
    });
    p.function("expect", move |call, args| match args.first() {
        Some(e @ Value::Object(_)) if args.len() == 1 => host.expect(call, e.clone()),
        _ => Err(HostError::failed("expect takes one object: expect({ bodies: 1, volume_mm3: 47095.2 })")),
    })
}

/// Named `$defs` the command contracts share, written once as type aliases (as the TypeScript
/// client's generator, `cargo xtask typescript`, writes them).
const ALIASES: &[(&str, &str, &str)] = &[
    ("LengthExpr", "Length", "number | string"),
    ("AngleExpr", "Angle", "number | string"),
    ("Expr", "Expr", "number | string"),
    ("NumberExpr", "NumberExpr", "number | string"),
    ("PointExpr3", "Point3", "[Length, Length, Length] | { x: Length; y: Length; z: Length }"),
    ("PointExpr2", "Point2", "[Length, Length] | { x: Length; y: Length }"),
    ("Vec3", "Vec3", "[number, number, number]"),
    ("Vec2", "Vec2", "[number, number]"),
    ("StringList", "Names", "string | string[]"),
];

/// The runtime's own declarations, before the commands'.
const HEADER: &str = r#"/** Check the design as it is now; a mismatch stops the script at this line (nothing catches it). */
interface Expect {
  /** Total volume of the closed bodies, mm³. */
  volume_mm3?: number;
  /** Relative tolerance on the volume (default 0.002). */
  tol?: number;
  /** Number of bodies. */
  bodies?: number;
  /** Bounding box of all bodies together, mm, each coordinate within 0.05 mm. */
  bbox?: { min: [number, number, number]; max: [number, number, number] };
}
/** A step's options: what the design must measure once the command has run. */
interface StepOptions {
  expect?: Expect;
}
/** Fail the script with `check failed: what` when `ok` is false. */
declare function check(ok: unknown, what: string): void;
/** Check the design as it is now (see `Expect`); returns what was measured. */
declare function expect(e: Expect): { ok: true; measured: { volume_mm3: number | null; bodies: number; bbox?: unknown } };
/** Any command by its id: the way to one a script can't name (see `find_commands`). */
declare function cmd(id: string, params?: Record<string, unknown>, options?: StepOptions): any;
declare function print(...values: unknown[]): void;
declare const console: { log(...values: unknown[]): void; warn(...values: unknown[]): void; error(...values: unknown[]): void };
"#;

/// One family's commands, as a tree of dotted names.
#[derive(Default)]
struct Node {
    /// The command at this name: its doc comment and signature.
    command: Option<(String, String)>,
    children: BTreeMap<String, Node>,
}

/// The `.d.ts` of the script globals: the runtime's own and every command whose id starts with
/// one of `only` (all of them when `only` is empty), with its input schema as the parameter type
/// and its output schema as the result type. The text depends only on the build.
pub fn declarations(only: &[&str]) -> String {
    declarations_with(only, false)
}

/// Like [`declarations`], with `compact: true` omitting JSDoc comments and full return-object
/// shapes so callers get only parameter names, types and required flags.
pub fn declarations_with(only: &[&str], compact: bool) -> String {
    let mut out = format!(
        "// SolidCraft {} code mode: the globals of a run_script script. Generated from the command registry.\n\n",
        env!("CARGO_PKG_VERSION")
    );
    for (_, alias, ty) in ALIASES {
        let _ = writeln!(out, "type {alias} = {ty};");
    }
    if !compact {
        out.push_str(HEADER);
    } else {
        out.push('\n');
    }
    let mut roots: BTreeMap<String, Node> = BTreeMap::new();
    for id in selected(only) {
        let Some(spec) = crate::find_command(id) else { continue };
        let input = spec.contract.map(|c| c.input_schema().to_value());
        let params = match &input {
            Some(s) if s.is_object() => object(s, &s["$defs"], 2, compact),
            _ => "Record<string, unknown>".into(),
        };
        let result = if compact {
            "any".into()
        } else {
            let output = spec.output.map(|f| crate::schema::published_output_schema(spec.id, f));
            match &output {
                Some(s) if s.is_object() => annotation(s, &s["$defs"], 2, false),
                _ => "any".into(),
            }
        };
        let doc = if compact {
            String::new()
        } else {
            let prose = input.as_ref().and_then(|s| s["description"].as_str()).unwrap_or_default();
            if prose.is_empty() { spec.label.to_string() } else { format!("{}. {prose}", spec.label) }
        };
        let required = input.as_ref().and_then(|s| s["required"].as_array()).is_some_and(|r| !r.is_empty());
        let q = if required { "" } else { "?" };
        let sig =
            if compact { format!("(params{q}: {params}): {result}") } else { format!("(params{q}: {params}, options?: StepOptions): {result}") };
        let mut parts = id.split('.');
        let Some(root) = parts.next() else { continue };
        let mut node = roots.entry(root.to_string()).or_default();
        for p in parts {
            node = node.children.entry(p.to_string()).or_default();
        }
        node.command = Some((doc, sig));
    }
    for (name, node) in &roots {
        let _ = writeln!(out, "declare const {name}: {};", members(node, 0));
    }
    out
}

/// The type of a node: its call signature, if it is a command, and its children as members.
fn members(node: &Node, depth: usize) -> String {
    let pad = "  ".repeat(depth + 1);
    let mut out = String::from("{\n");
    if let Some((doc, sig)) = &node.command {
        out.push_str(&jsdoc(doc, &pad));
        let _ = writeln!(out, "{pad}{sig};");
    }
    for (name, child) in &node.children {
        match (&child.command, child.children.is_empty()) {
            (Some((doc, sig)), true) => {
                out.push_str(&jsdoc(doc, &pad));
                let _ = writeln!(out, "{pad}{}{sig};", key(name));
            }
            _ => {
                let _ = writeln!(out, "{pad}{}: {};", key(name), members(child, depth + 1));
            }
        }
    }
    out.push_str(&"  ".repeat(depth));
    out.push('}');
    out
}

fn lit(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

fn jsdoc(text: &str, pad: &str) -> String {
    let clean = text.trim().trim_start_matches(". ").replace("*/", "* /");
    if clean.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = clean.lines().map(str::trim_end).collect();
    if lines.len() == 1 {
        return format!("{pad}/** {} */\n", lines[0]);
    }
    let mut out = format!("{pad}/**\n");
    for l in lines {
        let _ = writeln!(out, "{pad} * {l}");
    }
    let _ = writeln!(out, "{pad} */");
    out
}

/// A property name as TypeScript writes it: bare when it is an identifier, else quoted.
fn key(name: &str) -> String {
    let ident = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ident { name.to_string() } else { lit(name) }
}

/// The object type of a schema with `properties`.
fn object(s: &Value, defs: &Value, depth: u32, compact: bool) -> String {
    let Some(props) = s["properties"].as_object() else {
        return "Record<string, unknown>".into();
    };
    let required: BTreeSet<&str> = s["required"].as_array().map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if compact {
        let mut fields: Vec<String> = Vec::with_capacity(props.len() + 1);
        for (name, p) in props {
            let opt = if required.contains(name.as_str()) { "" } else { "?" };
            fields.push(format!("{}{opt}: {}", key(name), annotation(p, defs, depth + 1, true)));
        }
        if s["additionalProperties"] != Value::Bool(false) {
            fields.push("[key: string]: unknown".into());
        }
        return if fields.is_empty() { "{}".into() } else { format!("{{ {} }}", fields.join("; ")) };
    }
    let pad = "  ".repeat(depth as usize + 1);
    let mut out = String::from("{\n");
    for (name, p) in props {
        let opt = if required.contains(name.as_str()) { "" } else { "?" };
        out.push_str(&jsdoc(p["description"].as_str().unwrap_or_default(), &pad));
        let _ = writeln!(out, "{pad}{}{opt}: {};", key(name), annotation(p, defs, depth + 1, false));
    }
    if s["additionalProperties"] != Value::Bool(false) {
        let _ = writeln!(out, "{pad}[key: string]: unknown;");
    }
    out.push_str(&"  ".repeat(depth as usize));
    out.push('}');
    out
}

/// The TypeScript type of a JSON Schema, read against `defs`; `unknown` past a few levels (the
/// engine checks parameters; the types are for authors and editors).
fn annotation(s: &Value, defs: &Value, depth: u32, compact: bool) -> String {
    let max_depth = if compact { 4 } else { 7 };
    if depth > max_depth {
        return "unknown".into();
    }
    if let Some(r) = s["$ref"].as_str() {
        let name = r.rsplit('/').next().unwrap_or_default();
        if let Some((_, alias, _)) = ALIASES.iter().find(|(def, _, _)| *def == name) {
            return (*alias).into();
        }
        return annotation(&defs[name], defs, depth + 1, compact);
    }
    if let Some(c) = s.get("const") {
        return serde_json::to_string(c).unwrap_or_else(|_| "unknown".into());
    }
    if let Some(e) = s["enum"].as_array() {
        let vals: Vec<String> = e.iter().filter(|v| !v.is_null()).filter_map(|v| serde_json::to_string(v).ok()).collect();
        return if vals.is_empty() { "null".into() } else { vals.join(" | ") };
    }
    for k in ["anyOf", "oneOf"] {
        if let Some(alts) = s[k].as_array() {
            if s["properties"].is_object() {
                return object(s, defs, depth, compact);
            }
            return union(alts.iter().map(|a| annotation(a, defs, depth + 1, compact)));
        }
    }
    match &s["type"] {
        Value::String(t) => typed(t, s, defs, depth, compact),
        Value::Array(ts) => union(ts.iter().filter_map(Value::as_str).map(|t| typed(t, s, defs, depth, compact))),
        _ if s["properties"].is_object() => object(s, defs, depth, compact),
        _ => "unknown".into(),
    }
}

fn typed(t: &str, s: &Value, defs: &Value, depth: u32, compact: bool) -> String {
    match t {
        "string" => "string".into(),
        "number" | "integer" => "number".into(),
        "boolean" => "boolean".into(),
        "null" => "null".into(),
        "object" => object(s, defs, depth, compact),
        "array" => match s.get("items") {
            Some(items) if items.is_object() => {
                let inner = annotation(items, defs, depth + 1, compact);
                let (min, max) = (s["minItems"].as_u64(), s["maxItems"].as_u64());
                match (min, max) {
                    (Some(a), Some(b)) if a == b && (2..=4).contains(&a) => format!("[{}]", vec![inner; a as usize].join(", ")),
                    _ if inner.contains(' ') => format!("({inner})[]"),
                    _ => format!("{inner}[]"),
                }
            }
            _ => "unknown[]".into(),
        },
        _ => "unknown".into(),
    }
}

/// `A | B` without repeats; `null` is kept out (an absent optional value is the same).
fn union(parts: impl Iterator<Item = String>) -> String {
    let mut seen: Vec<String> = Vec::new();
    for p in parts {
        if p != "null" && !seen.contains(&p) {
            seen.push(p);
        }
    }
    if seen.iter().any(|s| s == "unknown") {
        return "unknown".into();
    }
    if seen.is_empty() { "null".into() } else { seen.join(" | ") }
}

#[cfg(test)]
#[path = "script_api_tests.rs"]
mod tests;
