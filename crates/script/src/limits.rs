//! What one run may use (docs/design/scripting.md, section 2). Each caller sets its own values in
//! its [`crate::Profile`]; [`Limits::check`] refuses values the runtime can't hold safely.

use serde::Serialize;

use crate::error::ProfileError;

/// A limit that stopped a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Limit {
    /// Rhai operations: statements, expressions, loop turns, calls.
    Operations,
    /// Script function calls inside each other.
    CallDepth,
    /// Expressions inside each other, at the top level and in functions. The parser enforces it,
    /// so going over is a [`crate::ScriptError::Compile`] with its position, worded with this limit.
    ExpressionDepth,
    /// The bytes of one string, or of all strings inside one value.
    StringSize,
    /// The items of one array, or of all arrays inside one value.
    ArraySize,
    /// The entries of one map, or of all maps inside one value.
    MapSize,
    /// Variables alive at once.
    Variables,
    /// The script's source, in bytes.
    SourceSize,
    /// Arrays and maps inside each other.
    ValueDepth,
    /// What `print` and `debug` wrote, in bytes.
    Output,
    /// Calls to the caller's own functions.
    HostCalls,
}

impl Limit {
    pub fn as_str(self) -> &'static str {
        match self {
            Limit::Operations => "operations",
            Limit::CallDepth => "call_depth",
            Limit::ExpressionDepth => "expression_depth",
            Limit::StringSize => "string_size",
            Limit::ArraySize => "array_size",
            Limit::MapSize => "map_size",
            Limit::Variables => "variables",
            Limit::SourceSize => "source_size",
            Limit::ValueDepth => "value_depth",
            Limit::Output => "output",
            Limit::HostCalls => "host_calls",
        }
    }

    /// What went over, in words: "it ran more than 100000 operations".
    pub fn describe(self, value: u64) -> String {
        match self {
            Limit::Operations => format!("it ran more than {value} operations"),
            Limit::CallDepth => format!("it called functions more than {value} deep"),
            Limit::ExpressionDepth => format!("an expression nests more than {value} deep"),
            Limit::StringSize => format!("a string is longer than {value} bytes"),
            Limit::ArraySize => format!("an array holds more than {value} items"),
            Limit::MapSize => format!("a map holds more than {value} entries"),
            Limit::Variables => format!("it has more than {value} variables at once"),
            Limit::SourceSize => format!("the script is longer than {value} bytes"),
            Limit::ValueDepth => format!("a value nests arrays or maps more than {value} deep"),
            Limit::Output => format!("print and debug wrote more than {value} bytes"),
            Limit::HostCalls => format!("it made more than {value} host calls"),
        }
    }
}

/// The limits of every run on one runtime. Zero is never "unlimited": [`Limits::check`] refuses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    pub operations: u64,
    pub call_depth: usize,
    /// Expression nesting at the top level of a script.
    pub expression_depth: usize,
    /// Expression nesting inside a function.
    pub function_expression_depth: usize,
    pub string_bytes: usize,
    pub array_items: usize,
    pub map_entries: usize,
    pub variables: usize,
    pub source_bytes: usize,
    pub value_depth: usize,
    pub output_bytes: usize,
    pub host_calls: u64,
    /// Wall time of one run, in milliseconds, counted with the run's clock ([`crate::Run`]),
    /// time inside host calls included.
    pub wall_ms: u64,
}

/// The most any profile may set. The call, expression and nesting ceilings stay below what a 1 MiB
/// stack holds (the wasm stack, and less than a desktop worker's): `deepest_script_and_value_fit_on_a_small_stack`.
pub const CEILING: Limits = Limits {
    operations: 1_000_000_000,
    call_depth: 32,
    expression_depth: 64,
    function_expression_depth: 32,
    string_bytes: 64 * 1024 * 1024,
    array_items: 1_000_000,
    map_entries: 1_000_000,
    variables: 4096,
    source_bytes: 1024 * 1024,
    value_depth: 64,
    output_bytes: 16 * 1024 * 1024,
    host_calls: 1_000_000,
    wall_ms: 10 * 60 * 1000,
};

impl Limits {
    /// A part generator (docs/design/scripting.md, section 4): parameters in, a configuration
    /// out. The values are #23175's, plus a 100 ms wall time.
    pub fn generator() -> Limits {
        Limits {
            operations: 100_000,
            call_depth: 16,
            expression_depth: 32,
            function_expression_depth: 16,
            string_bytes: 4096,
            array_items: 1024,
            map_entries: 256,
            variables: 256,
            source_bytes: 32 * 1024,
            value_depth: 16,
            output_bytes: 16 * 1024,
            host_calls: 10_000,
            wall_ms: 100,
        }
    }

    /// An agent's script over MCP (`run_script`, docs/design/scripting.md, section 4): many
    /// commands and the maths between them in one call. Command results come back as values, so
    /// arrays, maps and strings are sized for a whole design's `document.inspect`.
    pub fn agent() -> Limits {
        Limits {
            operations: 10_000_000,
            call_depth: 32,
            expression_depth: 64,
            function_expression_depth: 32,
            string_bytes: 4 * 1024 * 1024,
            array_items: 200_000,
            map_entries: 200_000,
            variables: 1024,
            source_bytes: 64 * 1024,
            value_depth: 48,
            output_bytes: 64 * 1024,
            host_calls: 5_000,
            wall_ms: 60_000,
        }
    }

    /// Refuse a value of zero (Rhai reads it as "unlimited") or one above [`CEILING`].
    pub fn check(&self) -> Result<(), ProfileError> {
        let fields: [(&'static str, u64, u64); 13] = [
            ("operations", self.operations, CEILING.operations),
            ("call_depth", self.call_depth as u64, CEILING.call_depth as u64),
            ("expression_depth", self.expression_depth as u64, CEILING.expression_depth as u64),
            ("function_expression_depth", self.function_expression_depth as u64, CEILING.function_expression_depth as u64),
            ("string_bytes", self.string_bytes as u64, CEILING.string_bytes as u64),
            ("array_items", self.array_items as u64, CEILING.array_items as u64),
            ("map_entries", self.map_entries as u64, CEILING.map_entries as u64),
            ("variables", self.variables as u64, CEILING.variables as u64),
            ("source_bytes", self.source_bytes as u64, CEILING.source_bytes as u64),
            ("value_depth", self.value_depth as u64, CEILING.value_depth as u64),
            ("output_bytes", self.output_bytes as u64, CEILING.output_bytes as u64),
            ("host_calls", self.host_calls, CEILING.host_calls),
            ("wall_ms", self.wall_ms, CEILING.wall_ms),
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
