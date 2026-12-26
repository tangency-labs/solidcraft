# RFC 0002: Plugins, sandboxed WebAssembly extensions

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-10-14 (when #1221 opened) |
| Apps | SolidCraft |
| Discussion | [#1221](https://github.com/tangency-labs/solidcraft/issues/1221) |
| Related | [RFC 0015](0015-plugin-ui-workspaces.md) (plugin panels, workspaces and viewport content), [#8987](https://github.com/tangency-labs/solidcraft/pull/8987) (native Wasm command plugin runtime, the base for phase 1), [#15100](https://github.com/tangency-labs/solidcraft/issues/15100) (design forms, the plugin UI mechanism), [#4933](https://github.com/tangency-labs/solidcraft/pull/4933) (plugin commands in Utilities), [#5586](https://github.com/tangency-labs/solidcraft/pull/5586) (install from a GitHub link) |

This RFC replaces `docs/plugins.md` and folds in what the 37 comments on #1221 settled. Only the Preferences page exists today. No plugin runs.

## Decisions

These are settled and override older text in this RFC, in #1221 and in the draft PRs.

1. **One API.** The plugin API is the MCP engine command surface. There is no second surface.
2. **WebAssembly is the plugin runtime.** No CPython, no pip, and no embedded script interpreter to start. Monty or Rhai may come later, on the same command surface.
3. **No network to start.** The linker has no fetch, sockets or HTTP, and a manifest that asks for `net` is refused. `net` stays a reserved permission name. It can be granted later only to signed official plugins from the curated index (phase 6), with named `https` origins and requests made by the host, never by the plugin.
4. **Plugin UI is host-drawn, and only where the app allows it.** Forms come from declared input schemas drawn with the design-forms mechanism in [#15100](https://github.com/tangency-labs/solidcraft/issues/15100). A plugin ships no UI code.
5. **Phase 1 sets the shape, so it gets a design review.** The phase 1 PR is reviewed on its design (WIT, manifest, permissions, limits) before phase 2 starts. See section 8.
6. **Examples and converters live outside this repository.** The repo carries the WIT, the host and the tests, not each plugin.
7. **Agent-first.** Plugins are written by agents from a spec, docs and the API. See section 6a.
8. **Shared across Craft apps.** The plugin host is an app-agnostic crate that SolidCraft, PCBCraft and other Craft apps each plug their own commands into. See section 6b.

## 1. Goals and non-goals

**Goals**
- Drop in a file and get a new command, importer, exporter or sketch tool, without rebuilding the app.
- Sandboxed by default. A plugin can do only what its manifest asks and the user allows. A crash or a hang cannot take down the app or the model.
- Any language that compiles to a WebAssembly component. Rust first.
- One command surface. Plugins change the model only through the engine commands that MCP and the control channel already use, so every edit is undoable and journaled. No private geometry API.
- A plugin built for API 1 keeps loading after app updates.

**Non-goals**
- Not a way to override core commands. Overrides would make a model behave differently depending on what is installed.
- Not where core features go. CAM may ship as a plugin (see [RFC 0015](0015-plugin-ui-workspaces.md)); plugins add vendor posts, niche strategies and importers on top.
- No plugin-to-plugin calls. If plugins ever cooperate, it goes through host events, and a failing listener never fails the caller.

## 2. The WIT contract

World `craft:plugin@0.1.0`. The interface stays thin: a few typed functions plus the JSON command set, so the WIT stays small while the commands keep growing.

| Host import | Notes |
|---|---|
| `run(command, args) -> result<string, string>` | The engine commands, JSON in and out, exactly as over MCP. Filtered by the plugin's permissions. |
| `log`, `progress` | Always available. |
| `read-file`, `write-file` | Only inside folders the user granted. |
| `fetch` | Reserved, not in the phase 1 linker. Later, only with the `net` permission, only for signed official plugins, only to origins named in the manifest, made by the host. |

| Export | Notes |
|---|---|
| `manifest() -> string` | JSON: id, name, version, kind, permissions, parameters. |
| `execute(params) -> result<string, string>` | A command or one-shot feature. |
| `import(...)` / `export(...)` | File formats. See below. |

**Settled in the comments**
- Plugin commands are namespaced `plugin_id.function`. They appear in `list_commands` and the Assistant's tool list with their parameter docs.
- Importers need the file name, not just bytes (the extension picks the format), and return a design plus a loss report. Assemblies need read access to the input's folder, granted as a permission. #4980 streams the input to keep each host call small.
- A trap fails that one call ("the importer failed on this file") and the next call gets a fresh instance.
- Entries declare `effect: read | edit`. A `read` entry is limited to query commands, so the agent chat can run it without asking.
- Entry inputs should be schemas built from the same field types as the command contracts (#2829), so one declaration gives a native dialog, strict MCP checks and generated tests. A one-line `params` doc is accepted until 1.0.

**Permissions** sit in the manifest, are shown on an approval screen, and are approved before any plugin code runs. A change to what was approved stops the plugin until the user approves again. A code-only update never adds an entry or surface silently.

| Permission | Grants |
|---|---|
| (none) | `run`, `log`, `progress` |
| `files` | Named folders, read or write |
| `net` | Reserved. A manifest that asks for it is refused until phase 6. Then: named `https` origins for signed official plugins only, requested by the host. On the web build, only through a host-approved fetch. |
| `clock` | Wall clock. Without it, it reads a fixed epoch. |

## 3. Runtime and sandbox

| Item | Decision |
|---|---|
| Runtime | wasmtime on desktop, with the component model |
| CPU | Fuel or epoch interruption; the loop is stopped and the call fails |
| Memory | A per-plugin limit; a configurable stack (a real decoder needed about 16 MiB, wasmtime's default is 512 KiB) |
| WASI | None unless a permission grants a narrow slice |
| Failure | A fresh instance per call after a trap. The design and undo stack are untouched. |

**Binary-size trade-off.** wasmtime with Cranelift adds several MB to the app. wasmi is much smaller but runs core modules, not components. Options are wasmtime with Winch or Pulley, or accepting the size. Not decided.

**Component size.** #4980 caps components at 16 MiB. A real converter measured 28 MB (built for size) to 42 MB. Compiling happens in the app's process with no sandbox limit on the compiler, and the project forbids `unsafe`, so compiled code cannot be cached (`Component::deserialize` is `unsafe`). One plugin per format avoids most of this.

Rhai was proposed instead. The comments favour one runtime, WebAssembly, for isolation and language choice.

## 4. Plugin kinds

| Kind | Timeline | When |
|---|---|---|
| One-shot command | Optional. It may emit ordinary native features inside one undo step. | First |
| Importer / exporter | None. Opens as a new unsaved design. | First |
| Parametric feature | One `Plugin` feature row per instance, rebuilt when parameters change | Later |
| Panels, overlays, workspaces | Host-drawn from a declared schema | Later, see questions |

**Parametric features** (from `docs/plugins.md`). A host-owned `FeatureKind::Plugin` row stores `plugin_id`, `api_version`, the plugin's JSON `params`, and a `PluginDisplay` (label, icon id from the app's registry, tooltip, type name), all recorded in the file. The timeline draws any such row through one code path. On rebuild the host calls `evaluate(params, ctx)`, which uses the same `run` import, and merges the result like a native feature. An optional `parameter_schema()` lets the host draw sliders and dimension rows.

**SolidCraft never refuses to open a file.** Every parametric plugin declares a recorded fallback, so a design opens without the plugin:

| Fallback | Behaviour without the plugin |
|---|---|
| `recorded_script` | Replays a stored list of native commands, when every command is built in |
| `recorded_mesh` | Shows a stored B-rep or mesh; editing is disabled |
| `suppress_with_warning` | Feature is suppressed with a clear message |
| `error_on_rebuild` | Hard error; for strict teams only |

Shared designs should use one of the first two. A plugin's output should come from native features (sketches, extrudes, holes), so it works without the plugin. If a plugin cannot reach its goal that way, core is missing a building block. Opening a design never downloads or runs a missing package. Each instance keeps its plugin revision until the user updates it, and the update is undoable.

Design metadata under `plugin.<id>` survives a missing, disabled or newer plugin. Plugin store data is read additively across versions, and the first call after an update is told the previous version.

## 5. Distribution and signing

- **Now:** a folder per plugin, `{data}/plugins/<id>/plugin.json`.
- **Next:** Install Plugin from a file or GitHub release. An Add-on Manager lists tools, versions and permissions, with enable, disable and remove.
- **Later:** a curated index. Anyone can sideload. Network access for a plugin is decided here and only here: it needs a signature from the index and named origins. To be listed, a plugin must be open source and signed. The comments favour GitHub Releases as the artifact source and keeping packages independent of one host.
- **Tools:** `solidcraft-cli plugin check <dir>` validates the manifest and schemas; `plugin test <dir>` runs every entry on the real host; `--plugin-dev <dir>` loads an unapproved folder, marked as dev, and reloads on change. The `plugin.json` schema is generated from the host's types.

## 6. Web build

wasmtime does not run in the browser tab. Options are jco-transpiled components, or desktop-only plugins at first. The same WIT world and manifest should serve both, with the same permission checks before `run` reaches the engine. Parametric features offline on the web need the module cached, so only plugins whose fallback allows it. Network access on the web goes through a host-approved fetch, never the page's own.

## 6a. Agent-first

Plugins will mostly be written by agents working from a spec, docs and the API, not typed by people. The design serves that reader first.

1. **Machine-readable API.** The WIT and the engine command schemas (the same ones MCP serves) are the API reference. The reference is generated from them and never copied by hand, so it cannot drift.
2. **A plugin skill file.** A `skills/<name>/SKILL.md` written for agents, covering the API, the manifest, permissions, packaging and how to test. It links to the generated reference instead of repeating it.
3. **A headless test harness.** `solidcraft-cli plugin test <dir>` runs a plugin against a design with no UI and prints machine-readable pass or fail per entry (JSON), with the resulting design and journal available for assertions. An agent can edit, run and iterate without a person.
4. **Typed, actionable errors.** Every host failure names its cause as data: the permission that was missing, the command that failed and why, the limit that was hit (fuel, memory, size), and the manifest field at fault. A trap or a denial never comes back as a bare string.
5. **Rust and TypeScript are first-class.** Any language that compiles to a WebAssembly component works, but these two are supported and documented.
   - TypeScript is built with ComponentizeJS (`jco componentize`), which compiles a TS or JS plugin into a component with the JS engine inside the plugin. SolidCraft embeds no JS engine, and the same sandbox, limits and permissions apply.
   - Typed bindings for both come from the same WIT (`jco types` for TypeScript, `wit-bindgen` for Rust), so they never drift.
   - The skill file has a TypeScript quickstart and a Rust quickstart. A tiny example plugin in each language lives in the plugins repo, not in SolidCraft.
   - `plugin test` works the same for both.

Plugin inputs are schemas (section 2), so the app draws the values and variables editor through the design-forms work in #15100. A user changes numbers without touching code.

## 6c. Plugins as agent tools

An installed plugin should be usable from the assistant chat and over MCP without opening it first: install a converter, then say "convert my file". Today `tools/list` is built from a fixed set of definitions (`crates/mcp/src/server.rs`, `tool_definitions_with`), and a plugin entry can only be reached through generic commands such as `plugin.run` or `doc.open`, so an agent can't discover what a plugin offers.

1. **Every enabled plugin's entries are named tools.** Each entry appears in `tools/list` and in the assistant's tool list as `<plugin>.<entry>`, with the manifest's description and the entry's input schema (section 2), so the same strict argument checks apply as for engine commands. A disabled or uninstalled plugin's tools disappear from the next listing.
2. **Importers and exporters get generated tools.** An importer slot appears as, for example, "Open .f3d files with Dutchman", taking a path and the slot's options; an exporter slot as "Save the design as .<ext> with <plugin>". The schema comes from the slot's declaration (RFC 0015 section 4).
3. **Headless, under existing grants.** A tool call runs with none of the plugin's own dialogs, under the grants the plugin already has, and is journaled and undoable like any command (one call, one undo step). A `read` entry stays read-only in every way: the host refuses it both edit commands and the file-writing host imports (`write-file` and any later import that changes something outside the design), whatever folder grants the plugin holds, and the refusal is a structured error naming the import. The same check applies when a person runs the entry, so a tool call can't do more than the entry's declared effect.
4. **The assistant's approval still applies.** When the in-app assistant calls a plugin tool, the call goes through the same chat approval gate as any other assistant tool call, at the confirmation level of the entry's effect: `edit` and above ask first. "Headless" means only that the plugin opens no dialog of its own; a plugin tool can never skip the assistant's approval.
5. **A missing grant is an error, never a prompt.** If a call needs a grant the plugin doesn't have (a file outside its granted folders, a memory request above the approved limit), the tool returns a structured error naming the plugin, the grant and how to approve it (the app's approval screen, or `plugin.install --approve` / the stored-grant commands headlessly). Nothing waits for a hidden dialog.
6. **The listing stays honest.** Plugin tools are marked as plugin tools (name prefix and a `plugin` field), so an agent and a person can tell them from built-in commands, and their descriptions reach agents as plugin text, as for panels in RFC 0015.

## 6d. Background plugins

A converter should keep its compiled component and parsing caches between conversions.
A CAM plugin should keep analysis and toolpath caches while the user works.
An optional background role gives both a warm instance, without permission to edit on its own.
This extends the tools in section 6c and their declarations
([#18741](https://github.com/tangency-labs/solidcraft/pull/18741)).

1. **Declare one lifetime in the manifest.** `background.scope` is either `design` or `app`.
   The host keeps one instance per plugin per open design session, or one per plugin per app.
   Design scope suits CAM caches; app scope lets an importer serve successive new designs.
   An omitted role keeps ordinary entries unchanged. An unknown scope returns
   `InvalidManifest { field, reason }`, naming `background.scope`.

2. **Start only after approval; stop with the owner.** An enabled, approved role starts
   when its design session or app starts, or after install approval if that session already exists.
   Closing a design stops its design-scoped instance; app quit, disable or uninstall stops either scope.
   Design close also cancels that session's calls and pending events in an app-scoped instance.
   Preferences > Plugins shows the scope and Running, Stopped or Trapped, with Stop and Start/Restart.
   Stop cancels active calls, drops queued events and frees the instance without waiting for plugin code.
   Calls cancelled this way return `Cancelled`; calls to a stopped or closed instance return the proposed
   typed `BackgroundUnavailable { state: stopped | trapped | closed }`. A tool call never undoes Stop.

3. **Reuse the instance, never the authority of a previous call.** The existing declared
   tools reach this instance, with the same names, schemas, effects and approval gates as section 6c.
   Events and tools run serially on a worker, away from the window thread, with no nested calls.
   Own memory survives successful calls; it is volatile and is lost on stop, restart or trap.
   Every event or call concerning a design carries its session and revision. App scope gets only
   the current call's design access, never ambient access to all open designs.
   An importer creating a design runs with no design context until the host adopts its result.
   Design-dependent cached results must match that session and revision before use; outdated results
   return `stale` as in RFC 0015. Design-independent results, such as an importer's parse of a source
   file, are keyed by the source's content digest and the approval hash instead, so they can serve any
   new design and are never matched against a session or revision. A trap returns `Trap { reason }`, rolls back the call and marks the instance Trapped.
   Explicit Restart creates a clean instance under the existing approval, with no automatic retry.
   This lifetime replaces sections 2 and 3's fresh-instance rule only for the background role.

4. **Subscribe to declared host events.** `background.events` lists `design.changed`,
   `selection.changed`, `file.opened` or `file.saved`, each naming a read-only manifest entry.
   Events let a plugin invalidate caches or refresh its own panel without polling.
   `design.changed` reuses RFC 0015 section 1's phase 3 signal
   ([#18727](https://github.com/tangency-labs/solidcraft/pull/18727)); it adds no per-feature hooks.
   These subscriptions work with panels closed. Ordinary panel listeners keep their open-panel lifetime.
   Successful file events carry session and revision, not file contents or a new folder grant.
   Delivery follows finished host actions, coalesced at the design-changed rate (at most 10 a second).
   Keep at most one pending event per kind per session; another change replaces its revision.
   No replay is promised: a handler reads the latest snapshot. A listener failure appears in
   Preferences > Plugins and never fails the action that triggered it. Unknown events return
   `InvalidManifest { field, reason }`; missing grants return `PermissionDenied { permission }`.

5. **Budget each event and each tool call separately.** The manifest declares fuel,
   memory and deadline budgets for events and tools, within the existing approved host ceilings.
   Startup and any lifecycle callback use the event budget; forced stop needs no callback.
   Reset fuel and the deadline for each invocation; memory limits include retained memory and host buffers,
   rather than granting fresh extra memory on every call. Background idle memory has its own declared
   ceiling within the approved memory ceiling. If retained memory exceeds it when a call ends,
   stop the instance and discard that call's staged result. No plugin code runs while idle.
   Requests above ceilings return `OverCeiling { limit, requested, allowed }` before execution;
   a spent budget returns `Exhausted { limit, allowed }` and stops the instance, with no edit adopted.
   The limit identifies event or tool fuel, memory or deadline, or idle memory.

6. **No timers in the first background phase.** There is no tick, sleep callback or
   self-scheduled work. Host events and explicit tool calls are enough for cache invalidation
   and conversions, and avoid a permanent stream of work from an idle plugin.
   Busy loops exhaust the current invocation's fuel or deadline. A manifest asking for timers
   returns `UnsupportedCapability { capability, reason }`; the host never silently adds a timer.

7. **Background adds no grant.** The same sandbox, folder grants and no-network rule apply.
   The existing approval hash covers the component and manifest, including the role, scope,
   events, tools and budgets. A change stops the instance until the user approves again.
   Unapproved starts return `PermissionDenied { permission }`, naming the changed approval.
   Missing grants are errors through the same headless path as section 6c, never hidden prompts.

8. **Only an explicit tool call may edit.** Startup, shutdown and event callbacks may
   query granted data, keep private memory and update their own declared panel data.
   They may not edit the design, plugin storage or files, or start another tool or job to do so.
   The host refuses write imports and edit commands with `PermissionDenied { permission }`,
   naming the forbidden import or command, even when the plugin holds a write grant.
   A tool call made by the user or the assistant gets only its declared effect and existing grants;
   the assistant's approval still applies. Each successful editing call is one Undo step.
   A file a background call writes is staged: the host writes it beside the target and renames it into
   place only when the call succeeds, so a call that fails, traps, runs out of budget or is stopped
   leaves existing files as they were and no partial output.
   CAM can refresh an analysis cache on a change; saving a toolpath needs an explicit editing call.

9. **Ship after phase 2, separately from parametric features.** Phase 2a below is the first
   background phase. Design-changed subscriptions additionally wait for RFC 0015 phase 3;
   requesting an event unavailable in the host returns `UnsupportedCapability { capability, reason }`.
   It does not bring timers, network or automatic edits forward. Stop, trap and budget failures
   leave the design, the undo stack and files untouched; typed errors identify the plugin and event or tool,
   plus the denied grant or exhausted budget. This amendment specifies behaviour only, not an implementation.

## 6b. Shared across Craft apps

[RFC 0001](0001-craft-bridge.md) hands work between Craft apps. Plugins should not need a second implementation per app either, so the host is built once and each app supplies its own commands.

1. **App-agnostic core crate `craft-plugin`.** No CAD and no SolidCraft knowledge. It owns the manifest, permissions, limits (fuel, memory, no network), install and signing, and the headless test harness. The app implements one trait: its command catalog as schemas, plus "run this command". SolidCraft implements it with the MCP engine command surface. PCBCraft and other Craft apps implement their own.
2. **Declarative UI contributions.** A plugin declares entries, placed in named slots (menu or ribbon), and inputs as schemas. The app draws them through the [#15100](https://github.com/tangency-labs/solidcraft/issues/15100) forms. A plugin ships no UI code, and each app decides which slots exist.
3. **Runtimes are sub-crates on the same trait.** `craft-plugin-wasm` is wasmtime on desktop and jco on the web, and it is the runtime. A `craft-plugin-script` crate (Monty or Rhai) is optional, is not part of phase 1, and is not added unless the owner decides to revisit decision 2.
4. **The WIT world is generic:** run a command, log, progress, cancel, granted files. App commands are data (schemas), not WIT types, so one WIT serves every Craft app. The `craft:plugin@0.1.0` world in section 2 becomes this generic world, with SolidCraft's commands as its catalog.
5. **Location.** The crates start in this repository as `crates/craft-plugin*`, and `cargo xtask layers` forbids any dependency on SolidCraft crates. They move to their own repository, as solidcore did, when a second app needs them.

Phase 1 therefore builds the host as `craft-plugin` plus `craft-plugin-wasm` against that trait, not hard-coded to SolidCraft.

## 7. What exists today

**Built**
- Preferences > Plugins (`crates/ui-egui/src/plugins.rs`, #2718): lists `{data}/plugins/<id>/plugin.json` folders, searches them, and turns each off. Turned-off ids are saved in `disabled_plugins`. Folders that are not plugins are listed with the reason.
- The manifest it reads has only `id`, `name`, `version` and `description`. It is checked and capped at 16 KiB.

**Not built**
- No wasmtime, no WIT file, no host, no example plugin, no permissions, no signing, no install flow (#4330 was closed), no `Plugin` feature kind. Nothing in the folder is loaded or run.
- #4980 (draft WIT and a gear pilot) was closed as superseded by this RFC. Its streaming importer design and threat model stay useful reading for phase 2.

## 8. Phases

| Phase | Delivers | Who and where |
|---|---|---|
| 1 | WIT `craft:plugin@0.1.0`, a wasmtime host with fuel and memory limits, `execute`, permissions in the manifest, no network in the linker, a manifest asking for `net` refused, tests: no file access without a grant, a runaway loop is stopped, a crash leaves the model untouched, undo works | Builds on [#8987](https://github.com/tangency-labs/solidcraft/pull/8987) |
| 2 | Importers and exporters, author guide, `plugin check` and `plugin test`. Measurements (component size, compile memory, binary growth) go in a #1221 comment. | After the phase 1 design review |
| 2a | Optional background role: one approved instance per design session or app, declared events and tools on that instance, invocation and idle budgets, Stop and Restart (section 6d). Design-changed events also require RFC 0015 phase 3. | After phase 2; independent of parametric features |
| 3 | `FeatureKind::Plugin`, `evaluate`, recorded fallbacks, generic timeline row | |
| 4 | Install from file or GitHub, Add-on Manager, plugin dialogs drawn from input schemas through [#15100](https://github.com/tangency-labs/solidcraft/issues/15100) | [#5586](https://github.com/tangency-labs/solidcraft/pull/5586), [#4933](https://github.com/tangency-labs/solidcraft/pull/4933) |
| 5 | Web host on the same WIT | |
| 6 | Curated, signed index; `net` for signed official plugins; panels and overlays if agreed | |

**Phase 1 design review.** The phase 1 PR sets the shape that every later phase builds on: the WIT, the manifest fields, the permission names, the limits and the error model. Before phase 2 starts, the owner reviews that design in the PR itself, and changes that come out of it land before any importer or example depends on them. A phase is done when its tests pass and, for phase 1, that review is recorded in the PR.

## 9. Open questions

1. **Wasmtime size and component limit.** Accept the binary growth, and raise the 16 MiB limit after measuring compile memory?
2. **Plugin UI.** Settled for forms: host-drawn through #15100. Viewport overlays and workspaces are answered in [RFC 0015](0015-plugin-ui-workspaces.md).
3. **Defaults.** Are newly installed plugins on or off until approved?
4. **Local network.** Not before phase 6, and under the same rule as any network: signed official plugins only. Starting a print would also need a confirmation level above `edit`.
5. **Extending core commands.** Data-driven extension points, such as thread standards in the Hole dialog, later. Never overrides.
6. **Signing and the index.** What signs, who hosts the index, and who reviews listings?
7. **Web.** jco, or desktop only?
8. **Result annotations.** Text a plugin adds to command results can steer a model, so it needs its own threat model.
9. **Recorded macros.** A plugin kind or a core feature?
10. **Version numbers.** Decided: `craft:plugin@0.1.0`.

## Amendment 1: plugin features, two versions of the same design side by side

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-12-09 |
| Discussion | [#20885](https://github.com/tangency-labs/solidcraft/issues/20885) |
| Implements | `features@0.1`, the first part of phase 3 |

Section 4 plans parametric plugin features for "Later", and phase 3 lists them without a shape.
This amendment proposes the smallest first part, so the cases waiting on it can start. It is a
design proposal and needs the owner's yes before any code.

Five plugins have asked for it in #20885: pipe routing, a PCB board body, woodworking joinery,
cabinets, and a thread-modelling plugin. The thread case shows the gap most plainly: someone makes
thread A, adds features after it, and later wants thread B. Today the plugin's output is plain
features with no memory of how they were made, so the only way is to remove the newer history,
run the plugin again and redo what came after. What they want is one step in the timeline whose
parameters they can open and change, with everything after it rebuilt and kept, as for a native
feature.

The heart of this proposal is that a design file carries **two versions of the same design side by
side**: the plugin's parameters, which someone with the plugin can open and edit, and the plain
SolidCraft steps those parameters last produced, which anyone can open. The plain version is what
every reader's model is built from, so a design gives the identical model with or without the
plugin, and nobody ever has to convert anything before sharing it.

### What a plugin declares

```json
"capabilities": ["features@0.1"],
"entries": [
  {"name": "thread", "kind": "feature", "label": "Thread",
   "input_schema": {"type": "object", "x-solidcraft-icon": "icons/thread.svg",
                    "properties": {
                      "face":  {"type": "array", "title": "Face", "minItems": 1, "maxItems": 1,
                                "x-solidcraft-selection": {"version": 1, "accept": ["face"]}},
                      "size":  {"type": "string", "title": "Size"},
                      "pitch": {"type": "number", "title": "Pitch"}}}}
]
```

An entry of `"kind": "feature"` is placed in slots and run like any entry. The difference is what
it leaves behind: one timeline row instead of loose features. Its input schema is an ordinary
entry schema, so the same form, checks and MCP contract apply. The schema's `x-solidcraft-icon`
is the row's icon, as it is the entry's icon today.

### The row

| | |
|---|---|
| What is stored | A `Plugin` feature row holds two versions side by side (below): the parameters, which are the smart version, and the plain version, the native commands its last successful run issued. With them, the label and icon, the entry name, the `api_version`, and the plugin it was made with: its id, exact version and the SHA-256 of its package. One new file in `crates/doc/src/format/pending/`, as for any format change. |
| Parameters | Stored as the form left them, expressions included (`Tall - 100 mm`), and picks (fields marked `x-solidcraft-selection`) as persistent names, as a native feature stores them. A field that takes several picks keeps them in the order they were picked, and an item picked twice stays twice. A pick on no geometry (a free point, a `vertex` item with an empty `body`) has no name to store: the row stores its coordinates, and it always counts as resolved. The host works out the values and the current references before each run, so a change to a design parameter behind an expression reaches the plugin. |
| Expressions | Today's plugin form turns a number field into a number. In a feature entry's form, every `"type": "number"` field also takes an expression, as a native dimension field does: the row stores the text, the host works it out against the design's parameters, and the schema's checks (type, minimum, maximum) run on the worked-out number, both when the form is confirmed and before each run. The plugin only ever receives numbers. An expression that can't be worked out leaves the row failed with a message naming the field. |
| Place | The row is added where the timeline's roll marker is, like any feature, and keeps its place. Later rows stay later. |
| Look | Drawn by the timeline's one code path for rows: the plugin's icon and label, a plugin badge, and the usual failed, suppressed and rolled-back states. |
| The selection | A form that reads the selection when a pick field is left empty gets it at confirm instead: when a feature entry's form is confirmed, each empty pick field takes the current selection's items of the kinds its `accept` lists, and the row stores them as persistent names like any other pick. So a row stores picks either way, and the plugin's run reads them from its parameters. A required pick field still empty after that is refused at confirm, naming the field. |
| Editing | Edit on the row opens the entry's form, filled with the stored parameters, through the same mechanism that reopens a native command's form. OK changes the stored parameters as one undo step, and the timeline rebuilds from that row through its normal path: everything after it is rebuilt, nothing is removed. |
| Picks and Preview while editing | The form works on the model as it is just before the row, as a native feature's edit does. Stored picks are checked there, new picks are made there, and Preview runs there. So a face the row itself has cut is whole again while its form is open, and a pick inside an opening the row made still finds its face. |

### Running on rebuild

Whenever the timeline rebuilds through the row (the row was created or edited, or anything before
it changed), the host calls the entry's `evaluate(params, ctx)` with the worked-out values. The
plugin builds its result with ordinary model commands through `run`, as a one-shot command does.

| | |
|---|---|
| Output | The commands a run issues become the row's own steps, kept inside the row. Each run replaces the row's previous steps and nothing else, so edits the row makes to existing bodies (a cut, a lengthened board) are replayed in place, as a native cut's are. |
| Names | Each of the row's steps gets an ordinary numeric feature id from the design, stored with the plain version. A later run gives its first step the id the previous run's first step had, its second step the second id, and so on; only steps beyond the previous count get new ids, and ids of steps a run no longer issues are retired, never reused. So a run that issues the same kinds of command in the same order gives its faces and edges the same names, and a chamfer or pattern after the row that points at them keeps working when the parameters change, under the existing naming rules. |
| What a run may do | Read the model and run model commands. Nothing else: no dialogs, forms, files, plugin storage writes or notices, and no `selection.get`: the selection is not an input a rebuild can repeat. A run is a pure function of its inputs, so rebuilding twice gives the same result. |
| Limits | The same fuel, memory and host-call limits as an ordinary call: what the approved manifest asks for in `runtime.limits` (`host_calls`, 256 when it names none), within the ceilings the user set in Preferences > Plugins. Each run of a row has the whole budget, also when several rows rebuild together. A run that traps, runs out, or issues a command that fails leaves the row failed with the plugin's message and none of its steps applied. Later rows rebuild as they do after any failed feature. Nothing crashes, and the design still saves and opens. |

**A component that moves later.** A row can have picks on a component that is moved afterwards. Capture
Position adds its step after the row, and `occurrence.move` adds none, so nothing before the row has
changed and it doesn't run by itself. The row stores where each component it has picks on stood at its
last run. When one of them stands somewhere else now, the row is marked "Out of date" and names it.
**Run again** on the row's menu runs it with those picks at the components' current places and stores
these, as one undo step. Every later rebuild uses the stored places, so it gives the same result until
someone runs the row again. Run again is refused where a picked component's place depends on the row's
own output, for example through a joint.

### Listing a plugin's rows

A plugin's panel or one-shot entry can list its own rows with `features.list` (part of `features@0.1`, read-only, refused during a run): for each row of this plugin in the open design, its feature id, entry name, stored parameters (expression text and worked-out values; picks as persistent names and whether each still resolves), and state (built, out of date with the components that moved, failed with its message, suppressed or rolled back). It never returns another plugin's rows. With it a panel such as a list of joints reads the rows themselves instead of a record kept in plugin storage, which a run may not write.

### Two versions side by side

Every plugin row always carries both versions, saved together every time a run succeeds:

- **The smart version**: the parameters, as the form left them. Someone with the plugin sees and
  edits the row as a thread with a size and a pitch.
- **The plain version**: the exact model commands the last successful run issued, in order,
  with their worked-out values and their feature ids. Queries (`model.faces`,
  `inspect.classify_points`) change nothing and are not stored. These are ordinary SolidCraft steps, which section 4
  already asks a plugin's output to be.

A run that fails never touches the plain version: none of its commands are kept, not even the
ones that worked before it failed. The row is saved as failed, with the parameters that failed and
the plugin's message, and a failed row replays nothing on open, with or without the plugin, so
everyone sees the same failed row. The plain version from the last successful run stays in the
row, so Undo, or putting the parameters back, restores it exactly.

Opening a design replays the plain version, with or without the plugin. The plugin runs only when
the row or something before it changes. So the same file gives the same model whoever opens it,
by construction: the same commands on the same inputs. Saving without the plugin keeps the smart
version untouched for the next person who has it.

It is the same idea as live text and outlined text in design tools: the editable form travels with
its plain result, and someone without the font still sees the right shapes.

**What a stored step made.** Each step lists the ids it made, each with its kind. This phase writes
one kind, `feature`, and refuses a run that inserts a component, naming the command. Components
from a parts library (elbows and valves in a pipe run) can then come later as another kind, with
rows saved before that unchanged. A build that finds a kind it doesn't know shows the row as saved,
read-only, and keeps the stored step when it saves.

**Sketches inside a row.** The row's own sketches are hidden unless the run shows them, so helper
sketches never fill the view. During a run, `browser.visibility` may name only what the row itself
made. That choice is stored with the plain version; for anything else the call is refused.

**Size.** The plain version is saved in the design file, which is compressed, and has no limit of its
own per command. One row's plain version may take up to 16 MiB before compression, enough for many
sketches inserted as DXF text. A run that goes over fails with the size and the limit. Nothing is
ever cut short.

### Which version you get

| On open | What happens |
|---|---|
| The same plugin, same version and package hash | The row is live: Edit opens its form, and changes re-run the plugin. |
| The plugin is missing or turned off | The plain version is what the row is. Its parameters can be read but not edited, and a one-line notice names the plugin and version it was made with. |
| The plugin is installed in another version or with another package hash | The stored result is kept: nothing is rebuilt silently. The row says "Made with <plugin> <version>, you have <version>". **Update to installed version** re-runs the row with the installed plugin as one undo step, and the notice lists what changed in its faces, edges and bodies. |
| A change before the row while the plugin can't run | The plain version replays on the new inputs, as recorded steps do. If that fails, the row fails with a message. The row is marked as made from older inputs, so the next person with the plugin can re-run it. |

Opening a design never downloads, installs or runs a plugin it doesn't have.

### Removing plugin data (optional)

Nothing ever needs to be converted: a design with plugin rows opens the same for everyone. A
designer who would rather not share the plugin's parameters can remove them:

- **Remove plugin data** on a row's menu, or on the whole design from the Plugins menu, replaces
  each plugin row with its plain version as ordinary timeline rows, in place, as one undo step.
- **Save a Copy** offers "Without plugin data", which does the same in the copy only and leaves
  the open design as it is.

The new rows keep the numeric feature ids the row's steps had, so features after them keep
their references, and the model is unchanged. Afterwards the design no longer mentions the plugin.
Undo brings the rows back.

### Not in this phase

`recorded_mesh`, `suppress_with_warning` and `error_on_rebuild` (the plain version is the only
fallback); rows that insert components or
library parts (the routing case; the stored steps keep room for them, above); re-running when the plugin's own design data changes rather
than the timeline (the PCB case); following a component moved later without being asked (the row is
marked, above); more host calls per run than an ordinary call may ask for in its manifest; installing the version a
row was made with; skipping a run whose inputs have not changed; turning features a plugin made before rows existed (for example a timeline folder with the parameters kept in plugin storage) into a row, so until then a plugin keeps its own update entry for those designs; and the web build. Each
is a later step on the same row.

### Tests

The repository's tests use a small test plugin, built in the tests, whose feature entry cuts a
helical groove into a picked cylindrical face from a size and a pitch.

1. **One row, one undo.** Running the entry adds one row with the plugin's icon and label at the
   roll marker. One Undo removes it and its geometry.
2. **Edit in place.** With a chamfer on the groove's end and a pattern of the grooved hole after
   the row, changing size and pitch in the row's form rebuilds both, keeps every later row, and
   gives the groove's faces the same names. One Undo brings the old groove back.
3. **Expressions.** A pitch of `P / 4`: changing `P` in Parameters re-runs the row with the new
   value.
4. **Upstream changes.** Changing the cylinder's diameter before the row re-runs it.
5. **The same model with or without the plugin.** The same file opened with the plugin and
   without it gives byte-equal models and byte-equal STEP and STL exports. Without the plugin the
   row shows its notice and Edit is refused with a message.
6. **The smart version survives.** A design saved without the plugin, then opened with it, has
   the row's parameters byte-equal to before, and Edit works.
7. **Pinned versions.** The same plugin at another version, and the same version with a changed
   package, each open with the stored result unchanged and the "Made with" notice. Update to
   installed version re-runs the row; one Undo brings back the stored result exactly.
8. **Removing plugin data.** Remove plugin data on the grooved row gives ordinary rows with the
   same ids and a byte-equal model; the chamfer and pattern after it still build; the saved file
   names no plugin. One Undo brings back the row exactly. Save a Copy "Without plugin data" writes
   the same file and leaves the open design's row untouched.
9. **Failures.** A run that traps, loops past its fuel, or issues a failing command leaves the row
   failed with its message and none of its steps applied, later rows rebuild, and nothing panics.
10. **A run stays pure.** Opening a form, writing storage, reading a file or calling `selection.get` during a run is refused. A form confirmed with an empty pick field and a face selected stores that face as a persistent name, and the row rebuilds the same with nothing selected. A field with several picks, one of them picked twice and one a free point, reaches the run in the order picked, with the repeat, and with the free point at its coordinates, also after a save and reopen.
11. **Hostile parameters.** The row's stored parameters edited to nonsense in the file never panic
   on open or rebuild.
12. **Listing rows.** `features.list` from the plugin's panel returns its own rows with their parameters and states, including a failed one with its message, and none of another plugin's rows; called during a run it is refused.
13. **Editing works on the model before the row.** With the groove cut through the picked point, Edit
   opens with the pick valid, Preview shows one groove and not two, and Cancel leaves the model as it was.
14. **What the plain version holds.** A run with queries, a helper sketch and an extrude stores the two
   edits and no query. The sketch is hidden with and without the plugin. Hiding a body from before the
   row is refused.
15. **Room and limits.** A stored step with an unknown kind of id opens as saved and is still in the
   file after a save. A run that inserts a component is refused, and so is one over 16 MiB, each with a
   message. A manifest that asks for 400 host calls gets them on a rebuild when the user's ceiling
   allows it.
16. **A component that moves later.** A row has a pick on a face of a component. The component is moved by
   300 mm, once with Move and Capture Position and once with `occurrence.move`. Each time the row is
   marked and names the component, and its result stays as it was. Run again puts the result on the
   face, also after a save and reopen, and a rebuild from before the row leaves it there. One Undo
   brings back the earlier result and the mark.

The public plugins that offered to test this in #20885 (the joinery and woodwork plugins, whose
output is already native features) are the first real test beds once the host side exists.

### Alternatives considered

- **Keep today's way: plain features plus an "update" entry.** It is what plugins do now, and it
  is the problem: the update deletes and re-adds its features at the end of the timeline, so
  order and later references break.
- **A recorded macro as a core feature.** It would replay commands but couldn't change them, so
  thread A could never become thread B.
- **All four fallbacks at once.** The plain version (section 4's `recorded_script`) covers every
  case in #20885 whose output is native features, which section 4 asks for anyway. The others wait
  until a plugin needs them.
- **The plain version only as a fallback, written when the plugin goes missing.** Then a file
  could give different models to people with and without the plugin. Storing both every time,
  and opening from the plain one, makes them the same.
- **Re-run on open when the plugin is there.** It would make the model depend on which plugin
  version the reader has. Pinning the version and package hash, and updating only when asked,
  keeps a design what its author saved.
