//! A generator's script: plain Rhai in a sandbox (docs/formats/generator.md, section 5). It can
//! compute and call three registered functions (`code_template`, `table`, `refuse`); it cannot
//! reach a file, the network, the clock, another module or `eval`, and it cannot change the
//! design: it only returns data. Every run is bounded, and every way it can fail is a typed error.

use std::collections::BTreeMap;
use std::sync::Arc;

use craft_script::{Compiled, HostError, Limits, Profile, Run, Runtime};
use serde_json::Value as Json;

use super::code_template::{Params, Template, match_any};
use super::csv_table::{Table, key_text};

/// Why a code is refused by the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalKind {
    /// Not a code of this series, or a combination it does not offer.
    Invalid,
    /// A real code this generator does not model.
    NotModelled,
    /// A bound was exceeded (reading the code, or the script's sandbox).
    Limit,
    /// The package or its script could not answer.
    Error,
}

impl RefusalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RefusalKind::Invalid => "invalid",
            RefusalKind::NotModelled => "not_modelled",
            RefusalKind::Limit => "limit",
            RefusalKind::Error => "error",
        }
    }
}

/// How a script call ended badly.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptError {
    /// The script called `refuse`: an answer, in the generator's own words.
    Refused { kind: RefusalKind, message: String },
    /// A sandbox limit stopped it (operations, call depth, size, nesting).
    Limit(String),
    /// It did not compile, or failed while running.
    Script(String),
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptError::Refused { message, .. } => f.write_str(message),
            ScriptError::Limit(m) => write!(f, "generator script limit: {m}"),
            ScriptError::Script(m) => write!(f, "generator script: {m}"),
        }
    }
}

impl std::error::Error for ScriptError {}

/// A compiled script and the data it can see.
pub struct Script {
    runtime: Runtime,
    compiled: Compiled,
    templates: Arc<Vec<Template>>,
}

/// Decode only generator refusals; the shared runtime owns sandbox error classification.
fn generator_error(error: craft_script::ScriptError) -> ScriptError {
    match error {
        craft_script::ScriptError::Refused { kind, message } => {
            let kind = if kind == "not_modelled" { RefusalKind::NotModelled } else { RefusalKind::Invalid };
            ScriptError::Refused { kind, message }
        }
        e @ (craft_script::ScriptError::Limit { .. } | craft_script::ScriptError::Cancelled { .. }) => ScriptError::Limit(e.to_string()),
        other => ScriptError::Script(other.to_string()),
    }
}

fn params_of(value: &Json) -> Result<Params, HostError> {
    let map = value.as_object().ok_or_else(|| HostError::failed("code_template() takes a map"))?;
    Ok(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

fn text_arg(args: &[Json], index: usize) -> Result<&str, HostError> {
    args.get(index).and_then(Json::as_str).ok_or_else(|| HostError::failed("expected text"))
}

impl Script {
    /// Compile once with a generator profile; the matched template is supplied on each call.
    pub fn compile(source: &str, templates: Arc<Vec<Template>>, tables: Arc<BTreeMap<String, Table>>) -> Result<Script, ScriptError> {
        let mut profile = Profile::new(Limits::generator()).maths(det_maths()).function("refuse", 2, |_, args| {
            let kind = text_arg(args, 0)?;
            let message = text_arg(args, 1)?;
            match kind {
                "invalid" | "not_modelled" => Err(HostError::Refused { kind: kind.into(), message: message.into() }),
                other => Err(HostError::failed(format!("refuse() takes \"invalid\" or \"not_modelled\", not \"{other}\""))),
            }
        });
        for arity in [2, 3] {
            let tables = tables.clone();
            profile = profile.function("table", arity, move |_, args| {
                let name = text_arg(args, 0)?;
                let table = tables.get(name).ok_or_else(|| HostError::failed(format!("there is no table `{name}`")))?;
                let column = if arity == 3 { Some(text_arg(args, 2)?) } else { None };
                if let Some(column) = column
                    && !table.columns.iter().any(|c| c == column)
                {
                    return Err(HostError::failed(format!("the table `{name}` has no column `{column}`")));
                }
                let Some(key) = args.get(1).and_then(key_text) else { return Ok(Json::Null) };
                let Some(row) = table.row(&key) else { return Ok(Json::Null) };
                if let Some(column) = column {
                    Ok(row.into_iter().find(|(c, _)| *c == column).map_or(Json::Null, |(_, v)| v.clone()))
                } else {
                    Ok(Json::Object(row.into_iter().map(|(c, v)| (c.to_string(), v.clone())).collect()))
                }
            });
        }
        let host_templates = templates.clone();
        profile = profile.function("code_template", 1, move |call, args| {
            let values = args.first().ok_or_else(|| HostError::failed("code_template() takes a map"))?;
            let params = params_of(values)?;
            let matched = call.context.as_u64().and_then(|i| usize::try_from(i).ok());
            let mut last = None;
            for (index, template) in host_templates.iter().enumerate() {
                if matched.is_some_and(|i| i != index) {
                    continue;
                }
                match template.print(&params) {
                    Ok(code) => return Ok(Json::String(code)),
                    Err(e) => last = Some(e.to_string()),
                }
            }
            Err(HostError::failed(last.unwrap_or_else(|| "the generator has no template".into())))
        });
        let runtime = Runtime::new(profile).map_err(|e| ScriptError::Script(e.to_string()))?;
        let compiled = runtime.compile(source).map_err(generator_error)?;
        Ok(Script { runtime, compiled, templates })
    }

    /// Whether the script defines `name` with `arity` parameters.
    pub fn defines(&self, name: &str, arity: usize) -> bool {
        self.compiled.defines(name, arity)
    }

    fn call(&self, name: &str, arg: Json) -> Result<Json, ScriptError> {
        self.call_in(&Run::new(), name, arg)
    }

    fn call_in(&self, run: &Run, name: &str, arg: Json) -> Result<Json, ScriptError> {
        self.runtime.call(&self.compiled, name, &[arg], run).map(|out| out.value).map_err(generator_error)
    }

    fn matched_run(&self, template: usize) -> Result<Run, ScriptError> {
        if self.templates.get(template).is_none() {
            return Err(ScriptError::Script("no such template".into()));
        }
        Ok(Run::new().context(Json::from(template)))
    }

    /// `resolve(fields)`: `{configuration, parameters}` for a code's fields, or a refusal.
    /// `None` when the script defines no `resolve`.
    pub fn resolve(&self, fields: &Params) -> Result<Option<Json>, ScriptError> {
        if !self.defines("resolve", 1) {
            return Ok(None);
        }
        self.call("resolve", Json::Object(fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect())).map(Some)
    }

    /// Resolve using the matched template for the script's `code_template` helper.
    pub fn resolve_in(&self, fields: &Params, template: usize) -> Result<Option<Json>, ScriptError> {
        if !self.defines("resolve", 1) {
            return Ok(None);
        }
        let run = self.matched_run(template)?;
        self.call_in(&run, "resolve", Json::Object(fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect())).map(Some)
    }

    /// Describe using the matched template for the script's `code_template` helper.
    pub fn describe_in(&self, fields: &Params, template: usize) -> Result<Option<String>, ScriptError> {
        if !self.defines("describe", 1) {
            return Ok(None);
        }
        let run = self.matched_run(template)?;
        match self.call_in(&run, "describe", Json::Object(fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))? {
            Json::String(s) => Ok(Some(s)),
            Json::Null => Ok(None),
            other => Err(ScriptError::Script(format!("describe() must return text, not {other}"))),
        }
    }

    /// `describe(parameters)`: a line of text beside the code. `None` when not defined.
    pub fn describe(&self, params: &Params) -> Result<Option<String>, ScriptError> {
        if !self.defines("describe", 1) {
            return Ok(None);
        }
        match self.call("describe", Json::Object(params.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))? {
            Json::String(s) => Ok(Some(s)),
            Json::Null => Ok(None),
            other => Err(ScriptError::Script(format!("describe() must return text, not {other}"))),
        }
    }
}

/// Read a code against `templates` for a script that wants to (shared with the commands).
pub fn read_code(templates: &[Template], code: &str) -> Result<Option<(usize, Params)>, super::code_template::TemplateError> {
    match_any(templates, code)
}

/// The host maths for generator scripts, with no platform libm fallback.
fn det_maths() -> craft_script::Maths {
    use solidcraft_geom::det;
    craft_script::Maths {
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
