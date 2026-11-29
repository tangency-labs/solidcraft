# craft-script

The one embedded script runtime in Craft apps: Rhai in a sandbox (docs/design/scripting.md). This
crate is the only one that depends on `rhai`, and no caller builds a Rhai engine. It has no
SolidCraft or CAD dependency: callers hand it their limits, maths and functions as plain data.

## Public API

| Item | Purpose |
|---|---|
| `Profile` | Limits, the host's deterministic maths and the caller's own functions (JSON in, JSON out) |
| `Runtime` | Built from a profile; `run` a whole script, or `compile` once and `call` named functions |
| `Compiled` | A script's functions only (`defines`, `functions`); its top level never runs |
| `Run` | Per run: a context value for host functions, a Stop, a clock |
| `Outcome` | The script's value and what `print` and `debug` wrote |
| `Limits`, `Limit`, `CEILING` | Operations, depths, sizes, variables, source, nesting, output, host calls, wall time |
| `Maths` | The transcendental functions and float `**` scripts see |
| `Call`, `HostFn`, `HostError` | What a host function gets, and how it fails, throws a command error or refuses |
| `ScriptError`, `CancelReason` | Every way a run ends badly, with positions; serialises to JSON |

## The sandbox

No file, network, process, environment, clock, randomness, `eval`, `import` or `this`; `sleep`
throws. Limits, Stop and refusals can't be caught by a script's `try` / `catch`. Each run sits under
`catch_unwind`, so an escaped panic becomes `ScriptError::Internal`.
