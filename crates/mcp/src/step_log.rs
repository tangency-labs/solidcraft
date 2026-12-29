//! `solidcraft-cli mcp --step-log FILE`: one JSON line per step that got a `delta`
//! (`crate::step_delta`), appended to a local file. Each line is what the step was and what it
//! did: `{tool, command, params, delta}`, or `{tool, command, params, error}` for a step the
//! design refused, with `index` (its place in a `batch`) and, when the call had one, `expect`
//! and its `expectation` (`ok`, `measured`, `expected`, `mismatch`). A refused step and the step
//! that then went through make a failure and its fix. Nothing is sent anywhere; the file is the
//! operator's, named on the command line or in [`STEP_LOG_ENV`], never by the agent. A step about people
//! ([`solidcraft_engine::private_data`]), or of a command that does not exist here, has `params_omitted`
//! in place of its parameters.

use std::io::Write as _;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use solidcraft_engine::private_data;

/// The command-line flag that names the step log file.
pub const STEP_LOG_FLAG: &str = "--step-log";
/// The environment variable that does what [`STEP_LOG_FLAG`] does.
pub const STEP_LOG_ENV: &str = "SOLIDCRAFT_MCP_STEP_LOG";

/// An open step log. Clones write to the same file, one whole line at a time.
#[derive(Clone)]
pub struct StepLog(Arc<Mutex<std::fs::File>>);

impl std::fmt::Debug for StepLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StepLog")
    }
}

impl StepLog {
    /// Open `path` to append to, making it when it is not there.
    pub fn open(path: &std::path::Path) -> Result<StepLog, String> {
        let file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(StepLog(Arc::new(Mutex::new(file))))
    }

    /// The log `flag` (the value of [`STEP_LOG_FLAG`]) names, else the one [`STEP_LOG_ENV`]
    /// names; `None` when neither names a file.
    pub fn named(flag: Option<&str>) -> Result<Option<StepLog>, String> {
        let env = std::env::var(STEP_LOG_ENV).ok();
        let Some(path) = flag.or(env.as_deref()).map(str::trim).filter(|p| !p.is_empty()) else { return Ok(None) };
        StepLog::open(std::path::Path::new(path)).map(Some).map_err(|e| format!("{STEP_LOG_FLAG}: {e}"))
    }

    /// Append one row. A row that cannot be written is dropped: the log never fails a step.
    pub(crate) fn write(&self, row: &Value) {
        if let Ok(mut file) = self.0.lock() {
            let _ = writeln!(file, "{row}");
        }
    }
}

/// One step's row. `outcome` is the step's delta, or the error it was refused with.
pub(crate) struct Row<'a> {
    pub tool: &'a str,
    pub index: Option<usize>,
    pub command: &'a str,
    pub params: &'a Value,
    pub outcome: Result<&'a Value, &'a str>,
    pub expect: Option<&'a Value>,
    pub expectation: Option<&'a Value>,
}

impl Row<'_> {
    pub(crate) fn json(&self) -> Value {
        let mut o = Map::new();
        o.insert("tool".into(), json!(self.tool));
        if let Some(i) = self.index {
            o.insert("index".into(), json!(i));
        }
        o.insert("command".into(), json!(self.command));
        let private = private_data::call(self.command, self.params);
        if private || solidcraft_engine::find_command(self.command).is_none() {
            o.insert("params_omitted".into(), json!(true));
        } else {
            o.insert("params".into(), self.params.clone());
        }
        match self.outcome {
            Ok(delta) => o.insert("delta".into(), delta.clone()),
            Err(error) => o.insert("error".into(), json!(if private { private_data::WITHHELD } else { error })),
        };
        if let Some(e) = self.expect {
            o.insert("expect".into(), e.clone());
        }
        if let Some(e) = self.expectation {
            o.insert("expectation".into(), e.clone());
        }
        Value::Object(o)
    }
}
