//! SolidCraft's one embedded script runtime: Rhai in a sandbox (docs/design/scripting.md).
//!
//! Only this crate depends on `rhai`, and no caller builds a Rhai `Engine`. A caller describes a
//! [`Profile`] (its [`Limits`], the host's [`Maths`] and its own functions), turns it into a
//! [`Runtime`], and runs code on it in one of two ways:
//!
//! - [`Runtime::run`] runs a whole script from the top (agent scripts);
//! - [`Runtime::compile`] once, then [`Runtime::call`] named functions (generators call
//!   `resolve` and `describe`; the top level never runs).
//!
//! Every run is bounded by the profile's limits and the [`Run`]'s Stop and clock, has no file,
//! network, process, environment, clock or `eval`, and ends in an [`Outcome`] or a typed
//! [`ScriptError`], never a panic. The crate is app-agnostic, like `craft-plugin`: it depends on
//! no SolidCraft crate.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod error;
mod limits;
mod maths;
mod run;
pub mod ts;
mod value;

#[cfg(test)]
mod tests;

pub use error::{CancelReason, HostError, ProfileError, ScriptError};
pub use limits::{CEILING, Limit, Limits};
pub use maths::Maths;
pub use run::{Compiled, Outcome, Run, Runtime};

use std::sync::Arc;

use serde_json::Value as Json;

/// What a host function is called with.
pub struct Call<'a> {
    /// The function's name, as the script wrote it.
    pub name: &'a str,
    /// The run's context value ([`Run::context`]): generators pass the matched template here.
    pub context: &'a Json,
    /// Where in the script the call is, as `(line, column)` from 1: TypeScript scripts only, and
    /// only when the call is in the script itself (not made from a prelude's top level).
    pub position: Option<(usize, usize)>,
    pub(crate) stopped: &'a dyn Fn() -> bool,
}

impl Call<'_> {
    /// Whether Stop was pressed or the run's wall time ran out. A host function that can take
    /// long must ask this as it goes and return early: the runtime can't interrupt it.
    pub fn stopped(&self) -> bool {
        (self.stopped)()
    }
}

/// One of the caller's functions: JSON arguments in, a JSON result or a [`HostError`] out.
pub type HostFn = Arc<dyn Fn(&Call<'_>, &[Json]) -> Result<Json, HostError> + Send + Sync>;

/// Names a profile can't take: the runtime's own words and the sandbox's.
const RESERVED: &[&str] = &[
    "print",
    "debug",
    "eval",
    "import",
    "export",
    "exit",
    "sleep",
    "type_of",
    "Fn",
    "call",
    "curry",
    "is_def_fn",
    "is_def_var",
    "is_shared",
    "this",
    "throw",
    "try",
    "catch",
    "fn",
    "let",
    "const",
    "if",
    "else",
    "switch",
    "do",
    "while",
    "loop",
    "until",
    "for",
    "in",
    "return",
    "break",
    "continue",
    "private",
    "global",
    "true",
    "false",
    // Rhai's reserved words: none can name a function a script calls.
    "var",
    "static",
    "shared",
    "is",
    "goto",
    "match",
    "case",
    "default",
    "void",
    "null",
    "nil",
    "public",
    "protected",
    "new",
    "use",
    "with",
    "module",
    "package",
    "super",
    "thread",
    "spawn",
    "go",
    "sync",
    "async",
    "await",
    "yield",
    "as",
];

/// The most arguments a host function takes.
pub const MAX_HOST_ARITY: usize = 16;

/// What a caller's scripts get: limits, maths and the caller's own functions.
#[derive(Clone)]
pub struct Profile {
    limits: Limits,
    maths: Option<Maths>,
    functions: Vec<(String, usize, HostFn)>,
}

impl Profile {
    /// A profile with these limits, no transcendental maths and no host functions.
    pub fn new(limits: Limits) -> Profile {
        Profile { limits, maths: None, functions: Vec::new() }
    }

    /// The transcendental functions and float `**` scripts see. Without them, `sin` and the rest
    /// are unknown functions and float `**` fails: nothing falls back to the platform's libm.
    pub fn maths(mut self, maths: Maths) -> Profile {
        self.maths = Some(maths);
        self
    }

    /// Add a function the script calls as `name(a, b, ...)` with `arity` arguments of any type.
    /// The same name may be added again with another arity. Each call counts toward
    /// [`Limits::host_calls`], and its time toward the wall time.
    pub fn function(
        mut self,
        name: &str,
        arity: usize,
        f: impl Fn(&Call<'_>, &[Json]) -> Result<Json, HostError> + Send + Sync + 'static,
    ) -> Profile {
        self.functions.push((name.to_owned(), arity, Arc::new(f)));
        self
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Refuse limits out of range and function names a script can't call or that would replace
    /// the runtime's own.
    fn check(&self) -> Result<(), ProfileError> {
        self.limits.check()?;
        let mut seen = std::collections::BTreeSet::new();
        for (name, arity, _) in &self.functions {
            let ident = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !ident {
                return Err(ProfileError::BadName { name: name.clone() });
            }
            if RESERVED.contains(&name.as_str()) {
                return Err(ProfileError::ReservedName { name: name.clone() });
            }
            if *arity > MAX_HOST_ARITY {
                return Err(ProfileError::TooManyArguments { name: name.clone(), arity: *arity });
            }
            if !seen.insert((name.as_str(), *arity)) {
                return Err(ProfileError::DuplicateFunction { name: name.clone(), arity: *arity });
            }
        }
        Ok(())
    }
}
