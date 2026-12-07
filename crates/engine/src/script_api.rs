//! What an agent's script can call (docs/design/scripting.md, section 3): every engine command,
//! bound from the command registry, never written out by hand. A command id's dots become `::`
//! (`sketch.rectangle.two_point` is `sketch::rectangle::two_point`), a segment that is a script
//! keyword gets a trailing `_` (`file.export` is `file::export_`), and `cmd(id, params)` reaches
//! any bound command by its exact id. A command takes one map, its JSON parameters, and returns
//! its JSON result as a map; a failing command throws `#{ command, error }`.
//!
//! The binding knows nothing about where a command runs: the caller passes a [`RunCommand`]. The
//! MCP server's `run_script` passes one that runs each command as a `batch` step runs it.

use std::collections::BTreeMap;
use std::sync::Arc;

use craft_script::{HostError, Limits, Maths, Profile, script_name};
/// What a caller needs to run a script on the binding, from the one runtime.
pub use craft_script::{Outcome, Run, Runtime, ScriptError};
use serde_json::{Value as Json, json};

use crate::cmd::{CommandSpec, command_specs, find_command};

/// Runs one command by its id with its parameters: its result, or its error as text.
pub type RunCommand = Arc<dyn Fn(&str, Json) -> Result<Json, String> + Send + Sync>;

/// Commands a script never reaches, by name or through `cmd`: running a plugin or installing one
/// from a script would let a script start another script runtime (section 3).
const NEVER: &[&str] = &["plugin.run", "plugin.install"];

/// Whether a script may call this command: a built command, not one of [`NEVER`].
fn bindable(spec: &CommandSpec) -> bool {
    spec.planned.is_none() && !NEVER.contains(&spec.id)
}

/// The name a script calls a command id by: `sketch::rectangle::two_point`.
pub fn script_path(id: &str) -> String {
    id.split('.').map(script_name).collect::<Vec<_>>().join("::")
}

/// Every command a script can call by name, with that name, in toolbar order. An id whose name
/// another id already took (none today; a test checks) is left to `cmd`.
pub fn bound_commands() -> Vec<(&'static CommandSpec, String)> {
    let mut taken = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for spec in command_specs().into_iter().filter(|s| bindable(s)) {
        let path = script_path(spec.id);
        // A name needs a namespace: a bare id stays reachable through `cmd`.
        if path.contains("::") && taken.insert(path.clone()) {
            out.push((spec, path));
        }
    }
    out
}

/// SolidCraft's deterministic maths for `sin`, `cos`, `**` and the rest: the same bits on every
/// machine, as the kernel's.
pub fn maths() -> Maths {
    use solidcraft_geom::det;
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

/// A command's parameters as a script passed them: none, or `()`, is `{}`.
fn params_of(args: &[Json]) -> Json {
    match args.first() {
        None | Some(Json::Null) => json!({}),
        Some(p) => p.clone(),
    }
}

/// An agent's profile: [`Limits::agent`], the deterministic maths, every bound command and `cmd`.
pub fn agent_profile(run: RunCommand) -> Profile {
    profile(Limits::agent(), run)
}

/// A profile with these limits that binds every command to `run`.
pub fn profile(limits: Limits, run: RunCommand) -> Profile {
    let mut profile = Profile::new(limits).maths(maths());
    for (spec, path) in bound_commands() {
        let (run, id) = (run.clone(), spec.id);
        profile = profile.namespaced(&path, move |_, args| {
            run(id, params_of(args)).map_err(|error| HostError::Command { command: id.to_owned(), error: Json::String(error) })
        });
    }
    for arity in [1, 2] {
        let run = run.clone();
        profile = profile.function("cmd", arity, move |_, args| {
            let Some(asked) = args.first().and_then(Json::as_str) else {
                return Err(HostError::failed("cmd(id, params): the first argument is the command id, as text: cmd(\"solid.box\", #{...})"));
            };
            let Some(spec) = find_command(asked) else {
                return Err(HostError::Command { command: asked.to_owned(), error: Json::String(format!("unknown command `{asked}`")) });
            };
            if !bindable(spec) {
                let why = if spec.planned.is_some() { "is not built yet" } else { "can't run from a script" };
                return Err(HostError::Command { command: spec.id.to_owned(), error: Json::String(format!("`{}` {why}", spec.id)) });
            }
            let id = spec.id;
            run(id, params_of(args.get(1..).unwrap_or_default()))
                .map_err(|error| HostError::Command { command: id.to_owned(), error: Json::String(error) })
        });
    }
    profile
}

/// The command list of the scripting skill (`commands.md`), generated from the registry: each
/// namespace, then each command's script name, label and parameters.
pub fn commands_reference() -> String {
    let mut by_area: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut renamed = Vec::new();
    for (spec, path) in bound_commands() {
        let area = path.split("::").next().unwrap_or_default().to_owned();
        let params = if spec.params.is_empty() { String::new() } else { format!(": {}", spec.params) };
        by_area.entry(area).or_default().push(format!("- `{path}` ({}){params}", spec.label));
        if path.replace("::", ".") != spec.id {
            renamed.push(format!("- `{}` is `{path}`", spec.id));
        }
    }
    let mut out = String::from(
        "# Commands a script can call\n\n\
         Generated from SolidCraft's command registry. A command id's dots become `::`; each takes one map, \
         its parameters as `describe_command` lists them, and returns its result as a map. \
         `cmd(\"id\", #{...})` reaches any of them by its exact id.\n\n",
    );
    if !renamed.is_empty() {
        out.push_str("## Renamed: a segment that is a script keyword gets a trailing `_`\n\n");
        for line in renamed {
            out.push_str(&line);
            out.push('\n');
        }
        out.push('\n');
    }
    for (area, lines) in by_area {
        out.push_str(&format!("## {area}\n\n"));
        for line in lines {
            out.push_str(&line);
            out.push('\n');
        }
        out.push('\n');
    }
    out
}
