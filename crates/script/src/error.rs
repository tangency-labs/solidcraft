//! Every way a run can end badly, as one typed error (docs/design/scripting.md, section 2). The
//! messages are written for whoever wrote the script, often an agent, to fix it in one go: a
//! position, what was wrong and, where there is one, what to write instead.

use serde::Serialize;
use serde_json::Value as Json;

use crate::limits::Limit;

/// How a run ended badly. Lines and columns count from 1.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScriptError {
    /// The script did not parse.
    Compile { line: Option<usize>, column: Option<usize>, message: String },
    /// It failed while running: a type error, an unknown function, an uncaught thrown value.
    Runtime { line: Option<usize>, column: Option<usize>, message: String },
    /// A limit stopped it. `value` is the limit's value; `call` names the host call whose
    /// result went over it, when one did.
    Limit { limit: Limit, value: u64, call: Option<String> },
    /// Stop, or the run's wall time ran out.
    Cancelled { reason: CancelReason },
    /// A host command failed and the script didn't catch it. `error` is the command's own error.
    Command { line: Option<usize>, column: Option<usize>, command: String, error: Json },
    /// The script refused on purpose. `kind` is one of the caller's refusal kinds.
    Refused { kind: String, message: String },
    /// A panic escaped. Always a bug in SolidCraft, never in the script.
    Internal { message: String },
}

/// Why a run was cancelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum CancelReason {
    /// The caller's Stop.
    Stop,
    /// The wall time ran out.
    Deadline { ms: u64 },
}

fn at(line: &Option<usize>, column: &Option<usize>) -> String {
    match (line, column) {
        (Some(l), Some(c)) => format!("line {l}, column {c}: "),
        (Some(l), None) => format!("line {l}: "),
        _ => String::new(),
    }
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptError::Compile { line, column, message } => write!(f, "script does not parse: {}{message}", at(line, column)),
            ScriptError::Runtime { line, column, message } => write!(f, "script failed: {}{message}", at(line, column)),
            ScriptError::Limit { limit, value, call: None } => write!(f, "script stopped: {} (limit {})", limit.describe(*value), limit.as_str()),
            ScriptError::Limit { limit, value, call: Some(call) } => {
                write!(f, "script stopped: the result of {call} is too big: {} (limit {})", limit.describe(*value), limit.as_str())
            }
            ScriptError::Cancelled { reason: CancelReason::Stop } => f.write_str("script stopped: Stop was pressed"),
            ScriptError::Cancelled { reason: CancelReason::Deadline { ms } } => write!(f, "script stopped: it ran longer than {ms} ms"),
            ScriptError::Command { line, column, command, error } => write!(f, "script failed: {}{command} failed: {error}", at(line, column)),
            ScriptError::Refused { message, .. } => f.write_str(message),
            ScriptError::Internal { message } => write!(f, "internal error in the script runtime (a SolidCraft bug): {message}"),
        }
    }
}

impl std::error::Error for ScriptError {}

/// How one of the caller's functions failed. Returned from a [`crate::HostFn`].
#[derive(Clone, Debug, PartialEq)]
pub enum HostError {
    /// The call was wrong (a missing table, a bad argument). The script can catch it, as text.
    Failed(String),
    /// A command failed with its own typed error. The script can catch it as `#{ command, error }`;
    /// uncaught, it ends the run as [`ScriptError::Command`].
    Command { command: String, error: Json },
    /// End the run with a refusal ([`ScriptError::Refused`]). `try` / `catch` can't stop it.
    Refused { kind: String, message: String },
}

impl HostError {
    pub fn failed(message: impl Into<String>) -> HostError {
        HostError::Failed(message.into())
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::Failed(m) => f.write_str(m),
            HostError::Command { command, error } => write!(f, "{command} failed: {error}"),
            HostError::Refused { kind, message } => write!(f, "refused ({kind}): {message}"),
        }
    }
}

impl std::error::Error for HostError {}

/// A mistake in a [`crate::Profile`], found when its [`crate::Runtime`] is built: a host bug,
/// never a script's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileError {
    /// A limit of 0 (Rhai would read it as "unlimited").
    LimitZero { name: &'static str },
    /// A limit above [`crate::CEILING`].
    LimitAboveCeiling { name: &'static str, value: u64, ceiling: u64 },
    /// A function name that is not a script identifier.
    BadName { name: String },
    /// A function name a script can't call (a Rhai keyword or reserved word) or one of the
    /// runtime's own.
    ReservedName { name: String },
    /// More than [`crate::MAX_HOST_ARITY`] arguments.
    TooManyArguments { name: String, arity: usize },
    /// The same name and arity added twice.
    DuplicateFunction { name: String, arity: usize },
    /// A TypeScript prelude that doesn't strip to JavaScript.
    Prelude { file: String, line: usize, column: usize, message: String },
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProfileError::LimitZero { name } => write!(f, "the script limit {name} is 0; every limit needs a value of 1 or more"),
            ProfileError::LimitAboveCeiling { name, value, ceiling } => {
                write!(f, "the script limit {name} is {value}, above the most the runtime allows ({ceiling})")
            }
            ProfileError::BadName { name } => write!(f, "the host function name `{name}` is not a script identifier (letters, digits and _)"),
            ProfileError::ReservedName { name } => {
                write!(f, "the host function name `{name}` is a script keyword, a reserved word or the runtime's own")
            }
            ProfileError::TooManyArguments { name, arity } => {
                write!(f, "the host function `{name}` takes {arity} arguments; the most is {} (pass a map instead)", crate::MAX_HOST_ARITY)
            }
            ProfileError::DuplicateFunction { name, arity } => write!(f, "the host function `{name}` with {arity} arguments is added twice"),
            ProfileError::Prelude { file, line, column, message } => {
                write!(f, "the prelude {file} is not erasable TypeScript at line {line}, column {column}: {message}")
            }
        }
    }
}

impl std::error::Error for ProfileError {}
