//! TypeScript code mode (RFC #32260): TypeScript run on QuickJS-NG in a sandbox.
//!
//! oxc's parser blanks the types in place ([`strip`]), so every line and column the engine reports
//! is the author's own, with no source map. The JavaScript left runs on QuickJS-NG (rquickjs), in a
//! fresh runtime per run, with:
//!
//! - an operation budget (counted on QuickJS's interrupt checks, so the same script stops at the
//!   same place on every machine), a heap limit, a stack limit, a wall time and Stop;
//! - no file, network, process, module loader, clock (`Date`, `performance`), randomness
//!   (`Math.random`) or garbage-collector timing (`WeakRef`, `FinalizationRegistry`);
//! - the transcendental `Math` functions from the host's [`crate::Maths`], or none;
//! - the caller's functions ([`TsProfile::function`]), JSON in and JSON out, under dotted names
//!   such as `solid.box`, and its preludes ([`TsProfile::prelude`]), TypeScript run before the
//!   script in the same global scope.
//!
//! A run ends in an [`crate::Outcome`] or a [`crate::ScriptError`], never a panic. Limits, Stop and
//! refusals can't be caught by the script's `try` / `catch`, except the stack: running out of it is
//! the engine's catchable `RangeError`, as in any JavaScript engine (uncaught, it ends the run as
//! [`crate::Limit::Stack`]), and the operation budget still stops a script that keeps catching it.
//! `**` is refused (it would run the platform's `pow`): `Math.pow` is the host's.
//!
//! The Rhai runtime beside it ([`crate::Runtime`]) stays as it is until TypeScript has proven
//! itself (the owner's call on RFC #32260); nothing new goes on it.

#[cfg(any(not(target_arch = "wasm32"), feature = "tsx"))]
mod compact_guard;
#[cfg(not(target_arch = "wasm32"))]
pub mod history;
#[cfg(not(target_arch = "wasm32"))]
pub mod joint_refs;

// QuickJS runs the scripts where rquickjs-sys has bindings for the target; the targets listed here
// (the same list as the rquickjs dependency's in Cargo.toml) get a runtime that refuses every run.
#[cfg(not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd")))]
mod run;
#[cfg(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd"))]
#[path = "unavailable.rs"]
mod run;
#[cfg(not(target_arch = "wasm32"))]
pub mod solid_code;
mod strip;
#[cfg(all(feature = "tsx", not(any(all(target_os = "windows", target_arch = "x86"), target_os = "freebsd"))))]
pub mod tsx;

#[cfg(test)]
mod tests;

pub use run::TsRuntime;
pub use strip::{StripError, strip};

use std::sync::Arc;

use serde_json::Value as Json;

use crate::error::ProfileError;
use crate::{Call, HostError, HostFn, Maths};

/// How many operations one QuickJS interrupt check stands for: QuickJS-NG asks the interrupt
/// handler once every 10 000 function calls and loop turns (`JS_INTERRUPT_COUNTER_INIT`).
pub const OPERATIONS_PER_CHECK: u64 = 10_000;

/// The limits of every TypeScript run on one runtime. Zero is never "unlimited".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TsLimits {
    /// Function calls and loop turns, in steps of [`OPERATIONS_PER_CHECK`].
    pub operations: u64,
    /// The JavaScript heap, in bytes.
    pub memory_bytes: usize,
    /// The native stack the interpreter may use, in bytes.
    pub stack_bytes: usize,
    /// The script's source, in bytes (preludes not counted).
    pub source_bytes: usize,
    /// What `console.log` and `print` wrote, in bytes.
    pub output_bytes: usize,
    /// Calls to the caller's own functions.
    pub host_calls: u64,
    /// Wall time of one run, in milliseconds, time inside host calls included.
    pub wall_ms: u64,
}

/// The most any TypeScript profile may set.
pub const TS_CEILING: TsLimits = TsLimits {
    operations: 100_000_000_000,
    memory_bytes: 1 << 30,
    stack_bytes: 8 << 20,
    source_bytes: 4 << 20,
    output_bytes: 16 << 20,
    host_calls: 1_000_000,
    wall_ms: 10 * 60 * 1000,
};

impl TsLimits {
    /// An agent's model script: up to a few thousand commands, its own maths and loops.
    pub fn agent() -> TsLimits {
        TsLimits {
            operations: 2_000_000_000,
            memory_bytes: 256 << 20,
            stack_bytes: 1 << 20,
            source_bytes: 256 << 10,
            output_bytes: 256 << 10,
            host_calls: 20_000,
            wall_ms: 120_000,
        }
    }

    /// Refuse a value of zero or one above [`TS_CEILING`].
    pub fn check(&self) -> Result<(), ProfileError> {
        let fields: [(&'static str, u64, u64); 7] = [
            ("operations", self.operations, TS_CEILING.operations),
            ("memory_bytes", self.memory_bytes as u64, TS_CEILING.memory_bytes as u64),
            ("stack_bytes", self.stack_bytes as u64, TS_CEILING.stack_bytes as u64),
            ("source_bytes", self.source_bytes as u64, TS_CEILING.source_bytes as u64),
            ("output_bytes", self.output_bytes as u64, TS_CEILING.output_bytes as u64),
            ("host_calls", self.host_calls, TS_CEILING.host_calls),
            ("wall_ms", self.wall_ms, TS_CEILING.wall_ms),
        ];
        for (name, value, ceiling) in fields {
            if value == 0 {
                return Err(ProfileError::LimitZero { name });
            }
            if value > ceiling {
                return Err(ProfileError::LimitAboveCeiling { name, value, ceiling });
            }
        }
        Ok(())
    }
}

/// What a caller's TypeScript gets: limits, maths, its own functions and preludes.
#[derive(Clone)]
pub struct TsProfile {
    pub(crate) limits: TsLimits,
    pub(crate) maths: Option<Maths>,
    pub(crate) functions: Vec<(String, HostFn)>,
    pub(crate) preludes: Vec<(String, String)>,
}

/// Global names a profile's function can't take: the language's and the runtime's own.
const TS_RESERVED: &[&str] = &[
    // The language's reserved words: `if(...)` can't be called. Later parts may be (`solid.if`).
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
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
    "let",
    "static",
    "await",
    "implements",
    "interface",
    "package",
    "private",
    "protected",
    "public",
    // What the bootstrap removes or replaces.
    "Date",
    "performance",
    "WeakRef",
    "FinalizationRegistry",
    "Atomics",
    "SharedArrayBuffer",
    "queueMicrotask",
    "globalThis",
    "Object",
    "Function",
    "Array",
    "Number",
    "String",
    "Boolean",
    "Symbol",
    "Error",
    "TypeError",
    "RangeError",
    "SyntaxError",
    "Math",
    "JSON",
    "Promise",
    "Reflect",
    "Proxy",
    "Map",
    "Set",
    "eval",
    "console",
    "print",
    "undefined",
    "NaN",
    "Infinity",
];

impl TsProfile {
    /// A profile with these limits, no transcendental maths, no functions and no preludes.
    pub fn new(limits: TsLimits) -> TsProfile {
        TsProfile { limits, maths: None, functions: Vec::new(), preludes: Vec::new() }
    }

    /// The transcendental functions `Math` gives scripts (`Math.sin`, `Math.pow`, ...). Without
    /// them those are removed: nothing falls back to the platform's libm.
    pub fn maths(mut self, maths: Maths) -> TsProfile {
        self.maths = Some(maths);
        self
    }

    /// Add a function the script calls as `name(a, b, ...)`. A dotted name (`solid.box`) is a
    /// function on an object (`solid`), made as needed. Arguments arrive as JSON (`undefined`
    /// becomes `null`); the result goes back as JSON. A [`HostError::Command`] is thrown as a
    /// `CommandError` with `command` and `error` fields; uncaught, it ends the run as
    /// [`crate::ScriptError::Command`].
    pub fn function(mut self, name: &str, f: impl Fn(&Call<'_>, &[Json]) -> Result<Json, HostError> + Send + Sync + 'static) -> TsProfile {
        self.functions.push((name.to_owned(), Arc::new(f)));
        self
    }

    /// TypeScript run before every script, in the same global scope: helper verbs written on
    /// top of the functions. `file` is the name its errors carry.
    pub fn prelude(mut self, file: &str, source: &str) -> TsProfile {
        self.preludes.push((file.to_owned(), source.to_owned()));
        self
    }

    pub fn limits(&self) -> &TsLimits {
        &self.limits
    }

    fn check(&self) -> Result<(), ProfileError> {
        self.limits.check()?;
        let mut seen = std::collections::BTreeSet::new();
        for (name, _) in &self.functions {
            let parts_ok = !name.is_empty()
                && name.split('.').all(|p| {
                    p.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
                        && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
                });
            if !parts_ok || name.starts_with("__sc") {
                return Err(ProfileError::BadName { name: name.clone() });
            }
            let root = name.split('.').next().unwrap_or_default();
            if TS_RESERVED.contains(&root) {
                return Err(ProfileError::ReservedName { name: name.clone() });
            }
            if !seen.insert(name.as_str()) {
                return Err(ProfileError::DuplicateFunction { name: name.clone(), arity: 0 });
            }
        }
        Ok(())
    }
}
