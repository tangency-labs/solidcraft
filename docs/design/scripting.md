# One scripting runtime: Rhai

Status: asked for by the owner on 2026-11-28. This note is the plan; nothing in it is built yet.
It changes decision 2 of [RFC 0002](../rfcs/0002-plugins.md) ("no embedded script interpreter to
start") for Rhai only. WebAssembly stays the plugin runtime.

## Why

Three pieces of work want an embedded script language, and each would bring its own engine:

- **Part generators** ([#23175](https://github.com/tangency-labs/solidcraft/pull/23175)) read an
  ordering code such as `MGN15C2R600` and choose a configuration with a small Rhai script. Today
  that PR builds its own Rhai `Engine` with its own limits.
- **scx**, script-first MCP ([#12522](https://github.com/tangency-labs/solidcraft/pull/12522)):
  an agent sends one script that runs many commands and calculations, instead of one tool call
  each. The prototype cut tool calls by 58% and cost by 59% on a 23-task benchmark. Its built-in
  form, [#12642](https://github.com/tangency-labs/solidcraft/pull/12642), embedded Python and was
  closed.
- **Plugin scripting**: a plugin written as a script, not compiled to WebAssembly.

If each of these sets up its own engine, we get three sets of limits, three error formats and
three vocabularies, and every new limit has to be fixed three times. So there will be **one**
runtime, Rhai, in **one** crate, with one sandbox and one API, and these three are its callers.

Why Rhai and not Python: Rhai is written in Rust and built to be embedded. It has no file, network,
process or clock access unless the host adds it, and it has built-in limits on operations, call
depth and data sizes. An interpreter runs inside the app's process, so a bug in it takes the
app down. Monty, the sandboxed Python we looked at, is young and has a much larger language to
cover, so the risk of it crashing the app is higher. Agents write Python better, though. Section 5
covers how we close that gap.

## 1. One crate

`crates/script` (package `craft-script`) owns everything Rhai: building the engine, the sandbox,
converting values, the error type and the command binding. Only this crate depends on `rhai`.
Callers never build an `Engine`. They describe a `Profile`: the limits, the commands it may reach,
and any functions of their own. The crate turns that into a `Runtime` and runs code on it.

- It is app-agnostic, like `craft-plugin` ([RFC 0002](../rfcs/0002-plugins.md) §6b): no
  SolidCraft crate below it. The app hands it its command catalog as the same `CommandSchema`
  list the plugin host takes (name, input and output schema, effect, group), plus a function
  that runs one command. This is the `craft-plugin-script` crate that §6b.3 left room for,
  renamed because it serves more than plugins. `xtask/src/layers.rs` lists it as shared next to
  `craft-plugin`, and the layers check fails if any other crate depends on `rhai`.
- `crates/engine` depends on it. That is where the catalog and the command runner come from.
- The `rhai` line in the root `Cargo.toml` keeps #23175's settings (`default-features = false`,
  `std`, `sync`, `no_time`, `no_custom_syntax`) with two changes:
  - `no_module` comes off, because command namespaces (section 3) need static modules. To make
    up for it, the engine is built with `Engine::new_raw()`, which installs no file module
    resolver. `import` is disabled as a symbol as well, and a test checks that `import` fails.
  - `no_closure` comes off, so agents can write `list.filter(|x| x > 2)`.

  The `unchecked` feature is never on. Without it, the limit setters don't exist, so the crate
  doesn't compile.
- Callers can add a few functions of their own through the profile. Generators add
  `code_template`, `table` and `refuse`, for example.
- A runtime can run code in two ways: run a whole script from the top (scx), or compile once and
  call named functions (generators call `resolve` and `describe`, and the top level never runs).
  Calls take a small context value, so generators pass the matched template per call instead of
  keeping one engine per template.
- It must build for `wasm32-unknown-unknown` (`cargo xtask wasm`).

## 2. The sandbox

A script must not be able to crash the app, hang it, or reach anything the caller couldn't.

**Limits.** Every run has limits on:

- operations
- call depth
- expression depth, which also protects the parser
- string, array and map sizes
- number of variables
- source size
- the nesting of values, inside the script as well as passed in and out
- captured output (`print` and `debug`), in bytes
- host command calls
- wall time

Each profile sets its own values (section 4). Starting values come from #23175 (100,000 operations,
call depth 16, strings 4 KiB, arrays 1,024 items, maps 256 entries, source 32 KiB). We tune them by
measuring real scripts, not by guessing. A command result bigger than the script's array or map
limits (`model.faces` on a large body) is a `Limit` error naming the command and the limit.

Rhai checks sizes, but not how deeply values nest inside a running script. A loop of `a = [a]`
builds a value thousands of levels deep, and copying, printing or dropping it then recurses that
deep. The runtime refuses a value nested deeper than the limit, wherever it is built. Rhai's sizes
also skip what a closure captured, so the runtime counts each captured value as an array item,
with its contents, and a closure as one level of nesting.

**Wall time and cancellation.** Rhai calls a progress hook as it runs. Every few hundred
operations, the hook checks a cancellation token and a deadline. When either has passed, it
returns "stop". The host provides the clock because wasm has no `std::time`. The token is the same
Stop the app already offers for agent work. Time spent inside a host command counts toward the
deadline. Stop also stops a running command the way it does today ("before its next feature or
boolean", `docs/control-protocol.md`), then ends the script. A limit, Stop and stack overflow
can't be caught by the script's own `try` / `catch`, so Stop always works.

**No host access.** The runtime has no file, network, process, environment, clock or `eval`.
`Engine::new_raw()` starts with nothing, and the crate adds only the packages it has checked:

- Rhai's core package has `sleep`, which blocks without calling the progress hook and would beat
  the deadline. It is replaced with a function that throws.
- `exit(value)` ends the run, and its value is returned like a normal return value.
- `print` and `debug` are captured up to the output limit, never written to stdout.

Anything else a script does goes through host commands, under the caller's existing permissions
(section 4). A script can never do more than its caller could do by calling the same commands one
by one.

**Deterministic maths.** The transcendental functions a script sees (`sin`, `cos`, `exp`, `ln`,
the `**` operator and the rest) are SolidCraft's own `math::det` versions, not the platform
libm's. That way, a generator or an scx calculation gives the same bits on every machine, the
same as the kernel ([#13866](https://github.com/tangency-labs/solidcraft/issues/13866)).

- The runtime doesn't load Rhai's basic maths package. It registers the det versions in every
  integer and float form.
- Fast operators are turned off, because otherwise `**` would use the built-in `powf`.
- The crate takes the maths functions from the host, so it does not depend on solidcore.
- `math::det` is not reachable from the app today. `solidcore-ops` needs to re-export it, and
  that is a small `solidcore/` PR. The seam list (`xtask/solidcore-seam.txt`) gets no new line.

There is no random number source. A script that depends only on its inputs gives the same result
every time.

**Typed errors, never a panic.** Every way a run can end badly comes back to the caller as a
`ScriptError`:

| Kind | Meaning |
|---|---|
| `Compile { line, column, message }` | The script did not parse. |
| `Runtime { line, column, message }` | It failed while running: a type error, an unknown function, an uncaught thrown value. |
| `Limit { limit, value }` | A limit stopped it: which limit, and its value. |
| `Cancelled` | Stop or the deadline. |
| `Command { line, column, command, error }` | A host command failed and the script didn't catch it. `error` is that command's own typed error, unchanged. |
| `Refused { kind, message }` | The script refused on purpose. `kind` is a string each caller defines (generators: `invalid`, `not_modelled`). |
| `Internal { message }` | A panic escaped. It is always a bug for us to fix. |

Inside the script, a failing command throws `#{ command, error }`. If the script catches it, the
run goes on, and the failure never reaches the caller as `ScriptError::Command`.

The crate follows the crash-safety rules (no `unwrap`, no `panic!`). As a last line of defence,
every native run sits under `catch_unwind`, as `Session::execute` does. wasm builds abort on a
panic, so there the defence is the limits alone. A Rust stack overflow can't be caught anywhere.
So the call, expression and nesting limits are set below what the worker thread's fixed stack
(and the wasm stack) can hold. A test runs the deepest script and builds, prints, copies and
drops the deepest value the limits allow, on both stacks.

**Off the window thread.** On the desktop, a script runs on a worker against a copy of the
design, the way slow agent commands are already evaluated ahead (`docs/control-protocol.md`,
"Slow commands and the window"). The worker records every command the script ran. When the
script finishes, the window thread applies that list as one step, reusing what the worker
computed. Its reply, undo step, autosave and crash journal are the same as for a `batch`.

The script's reads and decisions were made on the design as it was when it started. If a person
edits the design meanwhile, or the design is replaced, nothing is applied. The reply says the
design changed and nothing was applied, and the agent runs the script again. The headless CLI has
no window and runs scripts directly. The web build runs programmatic calls directly today, so
there a script runs on the window thread, bounded by its limits and deadline. Running it in a web
worker comes later.

## 3. The API comes from the command registry

Scripts don't get their own API. Every engine command (every registered `CommandSpec`, the set
MCP lists, without `planned` ones) becomes a Rhai function with the same name and the same
parameters:

```rhai
sketch::create(#{ plane: "XY" });
sketch::rectangle::two_point(#{ p0: [0, 0], p1: [60, 40] });
sketch::finish(#{});
let plate = solid::extrude(#{ distance: 8 });

let holes = [[8, 8], [52, 8], [8, 32], [52, 32]];
for h in holes {
    solid::hole(#{ position: [h[0], h[1], 8], direction: [0, 0, -1], diameter: 6 });
}

let m = inspect::measure(#{ bodies: plate.created_bodies });
print(`plate volume: ${m.total.volume_mm3}`);
```

**Names.** A command id's dots become Rhai's `::`, so `sketch.rectangle.two_point` is
`sketch::rectangle::two_point`.

- A segment that is a Rhai keyword or reserved word gets a trailing `_`. Today that covers
  `file.new`, `file.import`, the `*.import` and `*.export` commands, `surface.match`,
  `sketch.break` and `solid.thread`: `file.export` is `file::export_`, for example.
- The generated reference lists every such name. A test checks that no renamed name collides
  with a real one.
- `cmd("file.export", #{...})` reaches a command by its exact id.

**Parameters.** A command takes one object map, with the same keys and values as its JSON
parameters.

- Some keys are Rhai reserved words, such as `thread`, `with`, `shared`, `default`, `static`
  and `export`. They are written quoted: `#{ "thread": ... }`, and read back as `r["thread"]`.
  The cheat sheet says so, and the parse error for an unquoted one suggests the quoted form.
- A command with a contract has its map checked against the input schema before it runs. A wrong
  key or type is reported with the script's line and column, the field, and what was expected.
- A command still listed in `crates/engine/src/schema/unconverted.txt` gets the engine's own
  parameter check, with the line and column added.

**Results.** A command returns its JSON result as a Rhai map (the same result `execute` gives
over MCP). Keys come back sorted, not in the order the command wrote them. A failing command
throws, as section 2 describes.

**Generated, never hand-written.** The binding is built from the registry at startup. A new
command, or a change to a command's schema, reaches scripts without touching the script crate.
The reference that agents read (section 5) is generated the same way, so it never drifts from the
code.

**Reads count.** Read-only queries and measurements are commands too, so they are bound as
well: `document::inspect`, `inspect::measure`, `model::faces`, `model::edges`, parameters. With
them an scx script can measure, calculate and decide in one round trip ("make the wall thinner
until the volume is under 20 cm³"). `batch` can't do that.

**One vocabulary.** A script, an MCP call and a plugin all name a command the same way and pass
the same parameters. Learning one teaches the others.

**One filter for every way in.** The profile decides which commands a script may reach. The same
filter applies to bound names, to `cmd()`, and to calls through `Fn` / `call`, so `cmd()` is never
a way around it.

These are never reachable:

- Commands that only make sense as an interactive tool. No `CommandSpec` field marks them
  today, so the binding step adds one and leaves the marked commands out.
- `script.run` itself, and `plugin.run` / `plugin.install` from scx and plugin scripts, so
  nothing recurses.

## 4. Three callers, and what each may do

The runtime has no permissions of its own. Each caller gets exactly what that caller already has.

| Caller | Commands it can reach | Effect on the design | Starting limits |
|---|---|---|---|
| Generators | None. Parameters in, a configuration out; the host builds the part. | None while the script runs | 100k operations, 100 ms |
| Plugins | Ungrouped commands, plus the sensitive groups the plugin was granted, filtered by its entry's effect (RFC 0002 §6c.3) | The entry's declared effect | From the manifest budget (below) |
| scx (`script.run`) | Everything the connected agent can already call over MCP | Edit; the whole script applies as one step | 10M operations, 60 s, Stop |

**Generators.** A generator's script gets its parameters (the fields read from an ordering
code, or the values the user chose) and returns data: which configuration row, which parameter
values, a line of description, or a refusal. It calls no design commands. The host inserts the
part from the generator's `.sc`, so the result is an ordinary parametric part that stays
editable. This is how #23175 already works.

**Plugins.** A script plugin is one more runtime on the plugin host's trait, next to
`craft-plugin-wasm`. It uses the same manifest, the same permissions (`command_groups`, file
grants, no network), the same typed `HostError`s and the same `plugin test` harness. A `read`
entry is refused edit commands, however its script was written.

The manifest budget maps onto the runtime like this:

- `deadline_ms` becomes the wall time.
- `host_calls` becomes the command-call limit.
- `fuel` becomes operations, at a fixed rate the plugin docs state.
- `stack_kib` becomes the depth limits.
- `memory_mib` has no direct counterpart, because Rhai doesn't count memory. The size and nesting
  limits stand in for it.

Adding a script plugin runtime grows the plugin API, so it is a later, separate change with its
own yes from me.

**scx.** `script.run {code, rollback?}` is a control and MCP method, like `batch`. It isn't a
`CommandSpec`, because it runs many commands rather than being one. MCP, the CLI and the control
channel all get it. It runs with the connected agent's existing MCP permissions. A connected agent
can already drive everything the user can, and a script is just many of those calls in one round
trip, so it gets no extra gate and no smaller set.

The reply has:

- the script's captured `print` output
- its return value
- what changed: bodies created, changed and removed, with volumes and bounding boxes, as scx does

With `rollback` (on by default), an error leaves the design as it was. `batch` refuses some
commands up front, because they can't be rolled back. A script's commands are only known as it
runs, so with `rollback` on these are refused at the call instead:

- commands with the `Open` effect
- commands that open or switch design tabs
- `form.prototype.validate`

Inside the app, the agent chat's existing permission modes still apply. A read-only mode runs the
script with a read profile, where only `Read` commands are bound, so an edit fails as a refused
command. Otherwise the chat asks once, showing the script, at the confirmation level of an edit.

## 5. Agents and Python

Agents write Python better than Rhai. A sandboxed Python inside the app means one more large
interpreter in our process, and every bug in it is a crash in SolidCraft. So rather than run
Python, we make Rhai easy for agents to write.

**A bundled agent skill** (`skills/solidcraft-scripting`, served over MCP through
`skill_reference`). It holds:

- a one-page reference of the Rhai that matters here
- a cheat sheet of how Rhai differs from Python, such as integer `/` truncating, quoted reserved
  keys and sorted maps
- a dozen worked scripts: a plate with holes, a measured edit loop, a parameter sweep, a pattern
  from a table

The command list in it is generated from the registry.

**Python-like names.** Commands and their keys are already snake_case. The runtime adds the
helpers an agent reaches for first: `len`, `range`, `abs`, `min`, `max`, `round`, `sum`, `print`.
Rhai's `for x in list`, `if` / `else`, closures, string interpolation and `try` / `catch` look
close enough to Python that the cheat sheet can stay short.

**Errors an agent can fix in one go.**

- Every error has a line and column, and the reply quotes the line.
- An unknown function names the closest commands ("no `solid::extrud`; did you mean
  `solid::extrude`?").
- A bad parameter names the field, what it got and what it expects.
- A limit names which one and its value.
- A failing command passes on the command's own error unchanged.

#23175 raises its errors without a position, so the line and column need new code in the shared
crate.

The out-of-process Python client
([#23024](https://github.com/tangency-labs/solidcraft/pull/23024)) stays the Python path. It
runs in the agent's own Python, outside SolidCraft, so it can't crash the app. An agent that
wants Python uses it. An agent that wants one round trip uses `script.run`.

## 6. Migration

**1. The shared crate.** Add `crates/script` with the sandbox, value conversion, typed errors and
the profile. Part of it comes from #23175's `crates/engine/src/generator/script.rs`, with Ray
credited:

- the engine limits (`MAX_OPERATIONS` through `MAX_MAP_SIZE`, `set_max_variables`, the
  `MAX_SCRIPT_BYTES` check in `compile`) and `disable_symbol("eval")`
- the JSON-to-Rhai value conversion with its depth cap (`to_dynamic`, `from_dynamic`)
- `failure`, and the general half of `map_error`. There, a stop becomes `Cancelled` rather than
  a limit, and the line and column are kept.

The `print` and `debug` hooks are new code, because #23175's discard their output. The same goes
for line and column positions, the progress hook, the module and package setup, and the det
maths.

Tests: infinite loops, deep recursion, huge strings and arrays, deeply nested values, `sleep`,
`exit` and `import`, Stop, the deadline, deterministic maths, and the deepest script and value
that fit on the worker's stack.

**2. #23175 builds on it.** Its generator half stays in the generator module and is registered
through a generator profile:

- `code_template`, `table` and `refuse`
- `resolve` and `describe`
- `RefusalKind`, the decoding of a refusal in `map_error`, `params_of` and `read_code`

The matched template is passed as call context instead of one engine per template. The engine
crate drops its direct `rhai` dependency, and the root `Cargo.toml` line gets the feature changes
from section 1.

**3. scx becomes `script.run` with Rhai.** This step adds:

- the command binding (section 3)
- the `script.run` method and its MCP listing
- the change summary
- the agent skill

The scx prototype's gains came from its high-level words (`box`, `hole`, `fillet`) as much as from
running a script. So we rerun the #12522 benchmark against `script.run` with raw command bindings
before calling it done. If the gain doesn't hold, the fix is helper functions written in Rhai and
shipped in the skill, not a second API.

**4. Plugin scripting, later.** A script runtime on the plugin host's trait, after the plugin API
change it needs is agreed.

## Not in this plan

- Python of any kind inside the app, including Monty.
- Scripts that open files, reach the network or keep state between runs. Plugin storage stays
  in the plugin host.
- A second script language, or a script editor in the UI.
