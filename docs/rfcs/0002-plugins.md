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

## Amendment 2: translated plugin text

| | |
|---|---|
| Status | Proposed, open for comment. It grows the plugin API, so nothing is built before the owner says yes. |
| Proposed | 2026-12-09, by EMAXX on the SolidCraft Discord |
| Numbering | Follows Amendment 1 ([#29663](https://github.com/tangency-labs/solidcraft/pull/29663)); the two are independent |

### Why

SolidCraft speaks about 30 languages, but a plugin speaks only one. Its name and description in the manifest, its entry labels, its form titles and its option titles each have one text, so a German user sees German menus with English plugin buttons and forms in them. A plugin cannot add a second language itself: unknown manifest keys are refused, the dialog hook may only send a `hint`, and nothing tells the plugin which language the app is in.

### What changes

A package may carry translation files beside its manifest, and a plugin may ask which language the app uses. Nothing else changes: parameter names, option values, entry names and command ids are the same in every language, so saved operations, scripts, MCP calls and designs keep working whatever language they were made in.

### Translation files

A package may hold a folder `locales/` with one file per language, named by the language's id in SolidCraft's registry (`locales/de.json`, `locales/pt-BR.json`). Each file is a flat JSON object from a key to its text, the same shape as SolidCraft's own catalogs in `assets/locales/`:

```json
{
  "name": "Zahnräder",
  "description": "Stirnräder und Zahnstangen nach Modul",
  "entries.spur.label": "Stirnrad",
  "entries.spur.fields.module.title": "Modul",
  "entries.spur.fields.profile.options.involute.title": "Evolvente",
  "entries.spur.sections.Teeth": "Zähne"
}
```

The keys name the manifest text they replace:

| Key | Replaces |
|---|---|
| `name`, `description` | the plugin's name and description |
| `entries.<entry>.label` | the entry's `label` |
| `entries.<entry>.title`, `entries.<entry>.description` | the entry's input schema `title` and `description` |
| `entries.<entry>.slots.<kind>.<name>.label` | the `label` of the entry's slot of that kind and name, such as `slots.ribbon.Model.label` |
| `entries.<entry>.fields.<field>.title`, `.description` | a field's `title` and `description`; a field inside an object field is `fields.<field>.fields.<inner>` |
| `entries.<entry>.fields.<field>.options.<value>.title` | the `title` of the field's `oneOf` option whose `const` is `<value>` |
| `entries.<entry>.sections.<section>` | a heading named by `x-solidcraft-section` |
| `defs.<def>.title`, `.description`, `.options.<value>.title` | the same for a shared field definition in `$defs`; a field that uses it takes this text unless the field has its own key |
| `ribbon_groups.<label>` | the label of the ribbon group whose manifest `label` is `<label>`; groups have no other name, so the key follows the group when groups are reordered, and a renamed group's old key shows up as naming nothing |

A field, option or shared definition whose name contains a dot, and a ribbon group whose label contains a dot or is shared by another group, cannot be named by a key; `plugin check` says so, and that text stays as in the manifest.

**Which text is shown.** The app looks for the text in the file for its language, then in the file for the base language (`pt` for `pt-BR`), then uses the manifest's text. This is the order SolidCraft uses for its own messages and for the system language. The manifest's text is the fallback in every case, whatever language its author wrote it in, so a package needs no file for the manifest's own language. A missing file, a missing key or a text that breaks a rule below all fall back the same way; a translation never stops a plugin loading or running.

**Rules.**
- A text follows the limit of the text it replaces: a name at most 80 characters, a description at most 240, a label at most 80 and on one line; titles and descriptions the same as in an input schema. Control characters are not allowed.
- A translation file is at most 128 KiB, and a package has at most 64 translation files. They do not count towards the manifest's own size cap; the package's other limits are unchanged.
- Texts are plain: no placeholders and no markup.
- A file that is not a JSON object of strings is ignored whole, with one warning in the plugin's log.
- Changing the app's language redraws the manifest's text (names, labels, titles, options, headings) at once, and no plugin code runs for it. Text the plugin made itself, such as a hint from the dialog hook, stays as it is until the plugin next makes it: for a hint, the hook's next answer.

**`plugin check`** reads every file and warns, without failing the check, about: a key that names no text in the manifest (so a renamed field or option shows up), a text over its limit, a file whose name is neither a registered language nor the base of one (`pt.json` is fine because `pt-BR` is registered), a field or option whose name cannot be keyed, and a file that is not valid. It lists the languages it found.

**What stays in the manifest's language.** `plugin.list`, `engine.describe` and the schemas an agent or script reads keep the manifest's text, so their output is the same on every machine. Search in the command palette finds an entry by its translated label and by its manifest label. The host-drawn parts of a plugin dialog (the plugin badge, the read or edit effect, the grant requests and the approval screen's own words) are SolidCraft's text in the app's language, never the plugin's.

### Asking the app's language

A new import, `locale`, under a new capability `locale@0.1`:

```wit
interface locale {
    /// The app's language: its id in SolidCraft's registry, a BCP 47 tag such as "de" or "pt-BR".
    language: func() -> string;
}
```

A plugin that lists `locale@0.1` may call it from `execute`, `update-fields` and the importer, and translate the text it makes itself: hints from the dialog hook, log lines and error messages. A plugin without the capability links and runs as before.

- With the language preference on `system`, it returns the registered language the system matched, never the raw system tag.
- In headless runs (the CLI, MCP and scripts) and in tests it returns `en`, so a script's results do not depend on the machine it runs on.
- It returns the same value for a whole run; a language change applies from the next run.

We add an import rather than a new argument to `execute` and `update-fields`, because a changed signature would break every plugin built for `craft:plugin` 0.1 and 0.2. The import is additive.

### Tests

1. A package with `locales/de.json` shows its German name, entry label, field titles and option titles in German, and its manifest text in English.
2. With the app in `pt-BR`, a package with only `locales/pt.json` shows the `pt` text; with neither file, the manifest's text.
3. A key missing from a file falls back to the manifest for that text only.
4. A text over its limit, with a control character or with a line break where one line is allowed falls back to the manifest; a file that is not a JSON object of strings is ignored whole with one log warning, and the plugin still loads and runs.
5. Changing the language preference redraws a plugin's ribbon button, menu row and open dialog's labels in the new language without running plugin code; a hint from the dialog hook changes only when the hook answers again.
6. A saved operation and a script made in German run unchanged in English: parameter names and option values are the same.
7. `plugin.list`, `engine.describe` and the schemas read by MCP give the manifest's text whatever the app's language.
8. `plugin check` warns about a key naming no field, a text over its limit, a language file that is neither registered nor a base language, and an unkeyable name, and still passes; it does not warn about `pt.json` when only `pt-BR` is registered.
9. A plugin with `locale@0.1` reads `de` in a German app and `en` in a headless run; a plugin without it links and runs as before, and one that imports `locale` without listing the capability is refused before it runs.
10. A translation file cannot change a command id, a parameter, an option value, an effect or a grant: the run, its saved operation and the approval screen are the same with and without the file.

### Not in this amendment

- Text in panel layout files ([RFC 0015](0015-plugin-ui-workspaces.md)), shader and theme names. They can take the same files later, with their own keys.
- Translations that come separately from the package, such as a language pack. A translation ships inside the package, so it is installed, approved and updated with it.
- Right-to-left layout of plugin text follows the app's own handling of the language, with nothing extra from the plugin.
