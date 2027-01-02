//! SolidCraft's MCP server: its tools, instructions and resources over the shared server
//! (`solidcraft-mcp-server`), with the agent's folders and the output options around each call.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Mutex, mpsc};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use solidcraft_engine::io::vfs::{self, PathScope};
use solidcraft_mcp_server::{Contents, Info, ProgressReporter, Reference, ResourceError, Tools, notification};
#[cfg(not(target_arch = "wasm32"))]
use solidcraft_mcp_server::{Incoming, Work, cancelled_notification, read_message, response};

use crate::backend::{Backend, DesignState};
#[cfg(not(target_arch = "wasm32"))]
use crate::backend::{ChangeEvent, Remote, SubscribeOutcome};
use crate::options::Options;
use crate::tools::{ASSISTANT_TOOLS, CONJURE_TOOLS, CORE_TOOLS, CallContext, call_tool_with_context, tool_definitions_with};
#[cfg(not(target_arch = "wasm32"))]
use crate::tools::{call_tool_with, text_result};

/// Maximum number of resource URIs a single MCP session may subscribe to simultaneously.
pub const MAX_RESOURCE_SUBSCRIPTIONS: usize = 256;

/// Bound on undrained notifications kept in memory when a caller neither runs [`Server::serve`]
/// nor calls [`Server::take_notifications`].
const MAX_PENDING_NOTIFICATIONS: usize = 1024;

/// How often [`Server::serve`] polls a bridged desktop app for external design changes while idle.
#[cfg(not(target_arch = "wasm32"))]
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Backoff after an idle poll cannot reach the bridged app, avoiding repeated reconnect attempts
/// while the app is not running.
#[cfg(not(target_arch = "wasm32"))]
const FAILED_POLL_BACKOFF: Duration = Duration::from_secs(5);

/// Callback receiving server-to-client JSON-RPC 2.0 notifications as they are emitted.
pub type NotificationSink = Box<dyn FnMut(Value)>;

/// Bounded per-session set of subscribed resource URIs (`resources/subscribe`).
pub(crate) struct ResourceSubscriptions {
    uris: BTreeSet<String>,
    limit: usize,
}

impl ResourceSubscriptions {
    pub(crate) fn new(limit: usize) -> Self {
        Self { uris: BTreeSet::new(), limit }
    }

    pub(crate) fn subscribe(&mut self, uri: &str) -> Result<(), ResourceError> {
        if self.uris.contains(uri) {
            return Ok(());
        }
        if self.uris.len() >= self.limit {
            return Err(ResourceError::InvalidParams(format!("resource subscription limit reached (maximum {})", self.limit)));
        }
        self.uris.insert(uri.to_owned());
        Ok(())
    }

    pub(crate) fn contains(&self, uri: &str) -> bool {
        self.uris.contains(uri)
    }

    pub(crate) fn unsubscribe(&mut self, uri: &str) -> bool {
        self.uris.remove(uri)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.uris.is_empty()
    }

    pub(crate) fn uris(&self) -> Vec<String> {
        self.uris.iter().cloned().collect()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.uris.len()
    }

    #[cfg(test)]
    pub(crate) fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }
}

/// Whether `uri` reflects the active design and should receive `notifications/resources/updated`
/// when the design changes. The command catalog, one command's documentation and the bundled skill
/// documents are unaffected by design edits.
fn uri_affected_by_design_change(uri: &str) -> bool {
    uri != "solidcraft://commands" && !uri.starts_with("solidcraft://command/") && !uri.starts_with("solidcraft://skill/")
}

/// Whether calling `name` with `args` may mutate the active design or switch tabs, so post-call
/// change tracking should inspect the design revision afterwards. Purely local/offline tools and
/// read-only queries return `false` to avoid redundant `document.revision` polls.
fn tool_may_change_design(name: &str, args: &Value) -> bool {
    match name {
        "running" | "quit_app" | "find_commands" | "skill_reference" | "list_commands" | "describe_command" | "version" | "crash_reports"
        | "preferences" | "agent_cursor" | "assistant_list" | "assistant_read" | "inspect_design" | "measure" | "body_topology" | "capture_views"
        | "cross_section" | "checkpoint" | "conjure_mode" => false,
        "documents" => args.get("action").is_some_and(|a| !a.is_null() && a.as_str() != Some("list")),
        "execute" => args.get("command").and_then(Value::as_str).is_none_or(|cmd| !crate::tools::is_read_only_command(cmd)),
        "call_command" => args.get("id").and_then(Value::as_str).is_none_or(|cmd| !crate::tools::is_read_only_command(cmd)),
        _ => true,
    }
}

/// Whether `name`/`args` directly invoked `document.revision` on the active design tab, so its
/// reply already carries `(document_id, revision)` without a second `document.revision` call.
fn is_active_document_revision_call(name: &str, args: &Value) -> bool {
    if args.get("document").is_some_and(|v| !v.is_null()) {
        return false;
    }
    let cmd = match name {
        "execute" => args.get("command").and_then(Value::as_str),
        "call_command" => args.get("id").and_then(Value::as_str),
        _ => None,
    };
    cmd.and_then(solidcraft_engine::normalize_command_id).is_some_and(|id| id == "document.revision")
}

/// Extract `(document_id, revision)` from a tool's first JSON text content block, if present.
fn design_state_from_tool_result(result: &Value) -> Option<DesignState> {
    let text = result.get("content")?.as_array()?.first()?.get("text")?.as_str()?;
    let parsed: Value = serde_json::from_str(text).ok()?;
    DesignState::from_revision_reply(&parsed)
}

/// The `document_id` a tool's first JSON text block names, if it names one (`file.new` in a new
/// tab, `document.activate`).
fn document_id_from_tool_result(result: &Value) -> Option<String> {
    reply_of(result)?.get("document_id")?.as_str().filter(|id| !id.is_empty()).map(str::to_owned)
}

/// The id of the design a tool's `result` says the app started beside one with unsaved changes, which
/// it left open (`kept_open`).
fn opened_beside(result: &Value) -> Option<String> {
    reply_of(result)?.get("kept_open").filter(|kept| kept.is_object())?;
    document_id_from_tool_result(result)
}

/// The reply object in a tool's `result`: a note (an `expect` that did not match) can stand before it.
fn reply_of(result: &Value) -> Option<Value> {
    let texts = result.get("content")?.as_array()?.iter().filter_map(|c| c.get("text").and_then(Value::as_str));
    texts.filter_map(|t| serde_json::from_str::<Value>(t).ok()).find(Value::is_object)
}

/// The commands that turn the app to another design tab: an opened or imported file, a switch, Edit
/// in Place going to the part's tab and back. So does a new design in a tab of its own
/// ([`crate::tools::command_turns_tab`]). (A tab closed on its own keeps its id: a later call that
/// would act on it is refused. A new design in the same tab, a reverted and a recovered one stay in
/// their tab, so these name it as any command does: sent to the tab shown, they took the unsaved
/// work of another design.)
const TAB_TURNING_COMMANDS: &[&str] =
    &["doc.open", "file.import", "document.activate", "view.next_tab", "view.previous_tab", "component.edit_in_place", "component.finish_edit"];

/// Whether command `id` (resolved as the engine resolves it) with `params` turns the app to another
/// design tab: one of [`TAB_TURNING_COMMANDS`], `file.new` in a tab of its own, or `document.close` told which
/// tab to show next.
fn turns_tab_command(id: Option<&str>, params: Option<&Value>) -> bool {
    let Some(id) = id.and_then(solidcraft_engine::normalize_command_id) else {
        return false;
    };
    let id = solidcraft_engine::find_command(id).map_or(id, |spec| spec.id);
    TAB_TURNING_COMMANDS.iter().any(|c| c.eq_ignore_ascii_case(id))
        || (id == "file.new" && crate::tools::command_turns_tab(id, params))
        || (id.eq_ignore_ascii_case("document.close") && params.and_then(|p| p.get("then_activate")).is_some_and(|t| !t.is_null()))
}

/// Whether `name`/`args` may turn the app to another design tab (#27584): `new_design`, `open`,
/// `documents` `new` or `switch`, or one of [`TAB_TURNING_COMMANDS`] through `execute`,
/// `call_command` or a `batch` step. A batch from a file reaches here with the file's steps as
/// its `commands`; one still naming its `path` could not be read here, so its steps are unknown.
fn turns_tab(name: &str, args: &Value) -> bool {
    match name {
        "new_design" => args.get("new_tab").and_then(Value::as_bool) == Some(true),
        "open" => true,
        "documents" => matches!(args.get("action").and_then(Value::as_str), Some("new" | "switch")),
        "execute" | "call_command" => {
            let id = args.get(if name == "execute" { "command" } else { "id" }).and_then(Value::as_str);
            turns_tab_command(id, args.get("params"))
        }
        "batch" => {
            args.get("path").is_some_and(|p| !p.is_null())
                || args.get("commands").and_then(Value::as_array).is_some_and(|steps| {
                    steps
                        .iter()
                        .filter_map(crate::tools::batch_step_command)
                        .any(|(id, params)| TAB_TURNING_COMMANDS.contains(&id) || crate::tools::command_turns_tab(id, Some(&params)))
                })
        }
        _ => false,
    }
}

/// Whether `name`/`args` runs an engine command that `is` holds for, by its id and params. What a
/// script runs is not known before.
fn runs(name: &str, args: &Value, is: impl Fn(&str, Option<&Value>) -> bool) -> bool {
    match name {
        "new_design" => is("file.new", Some(args)),
        "restore_checkpoint" => is("edit.restore_checkpoint", None),
        "execute" | "call_command" => args
            .get(if name == "execute" { "command" } else { "id" })
            .and_then(Value::as_str)
            .and_then(solidcraft_engine::find_command)
            .is_some_and(|spec| is(spec.id, args.get("params"))),
        "batch" => args
            .get("commands")
            .and_then(Value::as_array)
            .is_some_and(|steps| steps.iter().filter_map(crate::tools::batch_step_command).any(|(id, params)| is(id, Some(&params)))),
        _ => false,
    }
}

/// Whether `name`/`args` is a `document.close` that says which tab to show next and not which
/// design to close: that is this client's own, not the one shown.
fn closes_own(name: &str, args: &Value) -> bool {
    matches!(name, "execute" | "call_command")
        && runs(name, args, |id, params| id == "document.close" && params.and_then(|p| p.get("document_id")).is_none_or(Value::is_null))
}

/// `args` with `document` set to this client's own tab `own` (#27584), when the tool takes
/// `document` and the client named none; `None` when nothing is added. A call that may turn to
/// another tab acts as before: its later steps must follow the tab it turns to. So do pictures:
/// `screenshot` and `compare_picture` show the window unless a `document` is named.
fn with_own_document(name: &str, args: &Value, own: Option<&str>) -> Option<Value> {
    let own = own.filter(|_| {
        crate::tools::is_document_targeted_tool(name)
            && !matches!(name, "screenshot" | "compare_picture")
            && (!turns_tab(name, args) || closes_own(name, args))
    })?;
    let map = args.as_object()?;
    if map.get("document").is_some_and(|d| !d.is_null()) {
        return None;
    }
    let mut map = map.clone();
    map.insert("document".into(), json!(own));
    Some(Value::Object(map))
}

/// The start of the app's error when no open tab matches a call's `document`.
pub(crate) const NO_TAB_MATCHES: &str = "no open design matches `document`";

/// Tell a call that named no `document` why it was refused, when `own_args` gave it this client's
/// own tab and the app found that tab closed.
fn say_own_tab_gone(result: &mut Value, own_args: Option<&Value>) {
    let Some(own) = own_args.and_then(|a| a["document"].as_str()) else { return };
    if result["isError"] != true || !Agent::result_says(result, NO_TAB_MATCHES) {
        return;
    }
    let text = format!(
        "The design tab this client last created or switched to (document {own}) is no longer open, so the call \
         did not act on another tab. Name a tab with `document`, switch to one with `documents` (action switch), or \
         open or create a design."
    );
    if let Some(content) = result.get_mut("content").and_then(Value::as_array_mut) {
        content.push(json!({"type": "text", "text": text}));
    }
}

/// What every MCP client is told at `initialize`: how to plan, build and verify a part. It stays
/// version-neutral (no workaround for a quirk of the current kernel or solver: those belong in
/// `skills/solidcraft-modeling/reference.md`, which `skill_reference` serves per release), and
/// `tests::instructions_name_only_real_tools` checks every tool and command id it names.
const INSTRUCTIONS: &str = "SolidCraft is an independent parametric 3D CAD app, and these tools drive it: when its window is \
open the user watches the model appear, otherwise a headless session builds it. When asked to design or build a part, do it \
with these tools straight away. Units are millimetres and degrees in expressions, Z is up.\n\n\
Start: for anything beyond one primitive, call `skill_reference {\"skill\":\"solidcraft-modeling\"}` first (command shapes, \
ids, plane axes, worked examples and the known traps of this version; `file: \"SKILL.md\"` has the workflow); when asked for \
Conjure mode, call `conjure_mode {}` first. Then \
`inspect_design {\"measure\":false,\"sketches\":false}` to see what is already there.\n\n\
Build, check, fix: before building, write down the checks the result must pass, each with the number you expect: critical \
dimensions and fits (an M6 clearance hole 6.4 to 6.6 mm), hole count and positions, walls and minimum thickness, clearance \
and interference, joint travel and dof, mass only against a weight budget, capacity only for a container, manufacturability, \
and that it still rebuilds after a parameter change. Build, run the checks with analysis commands (numbers, not screenshots), \
fix and repeat until all pass. Report each result and say plainly what still fails; never say done without a passing check. \
The command for each check: `skill_reference {\"skill\":\"solidcraft-checking\",\"file\":\"reference/check-loop.md\"}`.\n\n\
Each step: before a command, say what it should change; read what it did (`delta: true` on a call, `report: true` on a \
`batch`, or step mode) and compare. Then judge that step: a refusal, a failing feature, or a result that succeeded but is \
wrong. Give the cause in one line and fix the cause.\n\n\
Plan: work the numbers out first (the parameters and the checks above, the world point you will use for each edge or face \
pick). Then build the part in one `run_script` program: TypeScript in which each command is a function, with your own \
loops and maths and an `{expect}` on the steps that matter. It stops at the first wrong step, names its line and puts the \
design back, so fix that line and send the program again (`skill_reference` file `code-mode.md` has examples). For a few fixed \
steps a `batch` call is enough (all-or-nothing; each step is {command, params}; the reply names the failing step; `save`, `measure` and `set_parameter` can be \
steps, never `screenshot` or `body_topology`). Use `verbose: false`. Name every feature. `list_commands {\"filter\": word}` \
gives ids and one-line parameter docs (never unfiltered: it also takes prefix, panel, compact: true and limit); `describe_command {\"id\": \"solid.fillet\"}` gives one command's docs and compact signature (schemas: true returns raw schemas; argument is id, not command).\n\n\
Routes: a plate, block, boss, standoff or hole is cheapest as a primitive with expression fields (`solid.box` {length, width, height} placed by corner: [x,y,z] (minimum corner, default origin) or center: [x,y,z] (3D centroid in mm, never booleans); `solid.cylinder` uses bottom center base [x,y,z], not center/position, plus operation; `solid.combine` for booleans; \
`solid.hole`, `solid.fillet`, `solid.shell`, patterns and mirror), no sketch. Sketch when the profile is not a box or a circle \
(`sketch.line {\"points\": [[0,0],[30,0],[0,20]], \"closed\": true}`; `sketch.constraint.fix` takes entity/entities, horizontal/vertical take line). \
Appearance uses top-level fields via `execute` or `batch`: `appearance.assign {\"bodies\": [\"Body1\"], \"color\": \"#2f353d\", \"opacity\": 1, \"pbr\": {\"metallic\": 0.8, \"roughness\": 0.35, \"dielectric_ior\": 1.5}}` (body is only for faces; appearance is a preset string, never an object). \
Fillet outside edges before shelling, build inside features after the shell, then the holes and cuts through walls. Give a blind \
hole or a hole through one wall of a hollow part its depth.\n\n\
Parametric: a size or position that must follow a parameter is an expression in a feature field (`\"L/2 - 10\"`), a sketch \
dimension to `\"origin\"` or an edge, or a pattern spacing; a plain number never follows a parameter. Every sketch must end at \
dof 0 (`sketch.solve` reports it). A pick (`edges: [[x,y,z]]`, `faces: [[x,y,z]]`) is a number that snaps to the nearest edge \
or face and follows it when parameters change — for edges, give an edge midpoint (from `body_topology`), never a corner vertex where 3 edges meet.\n\n\
Verify: `ok: true` alone proves nothing: a cut whose delta shows no body changed has missed, a join that adds a separate body \
did not touch. Sizes and positions of holes and bosses come from `body_topology` (cylinder origin, axis and radius) or \
`inspect.holes`, walls from `inspect.thickness`, overlaps from `inspect.interference`, extents from `measure {}` (bbox; omit args for all bodies or pass body for one, no bodies arg). \
`screenshot {}` returns a picture of the design as an image, with no window too: look at the shape with it, and use it \
whenever the user asks to see the part. To check \
that the design follows its parameters, `check_parameters {\"set\": {name: value}}` tries the values and puts the design \
back (errors, cylinder axes), or change them in one `batch` with `coalesce_parameters: true` (one rebuild), `measure`, \
then set them back the same way before saving.\n\n\
Fit: you cannot judge fit from pictures. After building a part of two or more bodies, and before a screenshot or \
saving, run the full `inspect.interference {}` and fix or declare every overlap: an unintended one is a mistake (move, \
resize or combine the bodies), and one that is meant to be there is declared with its reason, \
`exclude_pairs: [[a, b, \"why\"]]`. Between steps, `inspect.interference {\"bodies\": [...], \"against\": \"*\"}` checks only \
the bodies a step added or moved against the rest (a call made with `delta: true` names them in its hint), never two \
others against each other, so it does not replace the full check. A result with a non-empty `unchecked: [...]`, \
`budget_exceeded: true` or `truncated: true` is incomplete: `count: 0` does not clear those bodies, so check them \
another way or say which were not checked.\n\n\
Fix, don't rebuild: `set_parameter` is for user parameters only (a feature's field is not a parameter: use `timeline.edit`). To change a feature's field in place, call `execute` with command `timeline.inspect` (params {feature}) to see its stored keys, then `execute` with command `timeline.edit` (params {feature, set: {...}}; Cylinder stores radius, Extrude stores extent.distance, Box stores corner/centred), or `parameters.change` on its input \
(`parameters.list {\"filter\":\"feature\"}` names them); `edit.checkpoint` and `edit.restore_checkpoint` go back exactly.\n\n\
Python: where you can run Python, the solidcraft package from PyPI (`pip install solidcraft`, then `import solidcraft as sc`) \
drives these same commands and tools as typed methods; a script with loops or computed positions costs fewer tokens than \
separate calls. It needs an installed SolidCraft or downloads its CLI once.\n\n\
The user's current selection comes with every reply; when they say 'this', 'these' or 'the selected', use it.\n\n\
A call whose error starts `still running:` was not cancelled: don't send it again; `pending` waits for its result.";

/// [`INSTRUCTIONS`] for the core tool listing ([`Options::core_tools`]): the same guidance, with
/// commands found by `find_commands` and run by `call_command`, and only tools the listing has.
/// `tests::core_instructions_name_only_listed_tools` checks the names.
const CORE_INSTRUCTIONS: &str = "SolidCraft is an independent parametric 3D CAD app, and these tools drive it: when its window is \
open the user watches the model appear, otherwise a headless session builds it. When asked to design or build a part, do it \
with these tools straight away. Units are millimetres and degrees in expressions, Z is up.\n\n\
Start: for anything beyond one primitive, call `skill_reference {\"skill\":\"solidcraft-modeling\"}` first (command shapes, \
ids, plane axes, worked examples and the known traps of this version; `file: \"SKILL.md\"` has the workflow); when asked for \
Conjure mode, call `conjure_mode {}` first. Then \
`inspect_design {\"measure\":false,\"sketches\":false}` to see what is already there.\n\n\
Build, check, fix: before building, write down the checks the result must pass, each with the number you expect: critical \
dimensions and fits (an M6 clearance hole 6.4 to 6.6 mm), hole count and positions, walls and minimum thickness, clearance \
and interference, joint travel and dof, mass only against a weight budget, capacity only for a container, manufacturability, \
and that it still rebuilds after a parameter change. Build, run the checks with analysis commands (numbers, not screenshots), \
fix and repeat until all pass. Report each result and say plainly what still fails; never say done without a passing check. \
The command for each check: `skill_reference {\"skill\":\"solidcraft-checking\",\"file\":\"reference/check-loop.md\"}`.\n\n\
Each step: before a command, say what it should change; read what it did (`delta: true` on a call, `report: true` on a \
`batch`, or step mode) and compare. Then judge that step: a refusal, a failing feature, or a result that succeeded but is \
wrong. Give the cause in one line and fix the cause.\n\n\
Plan: work the numbers out first (the parameters and the checks above, the world point you will use for each edge or face \
pick). Then build the part in one `run_script` program: TypeScript in which each command is a function, with your own \
loops and maths and an `{expect}` on the steps that matter. It stops at the first wrong step, names its line and puts the \
design back, so fix that line and send the program again (`skill_reference` file `code-mode.md` has examples). For a few fixed \
steps a `batch` call is enough (all-or-nothing; each step is {command, params}; the reply names the failing step; `save`, `measure` and `set_parameter` can be \
steps, never `screenshot` or `body_topology`). Use `verbose: false`. Name every feature. `find_commands {\"query\": words}` \
gives the matching command ids with their parameters; `call_command {\"id\", \"params\"}` runs one (argument is id, not command), checked against its schema first.\n\n\
Routes: a plate, block, boss, standoff or hole is cheapest as a primitive with expression fields (`solid.box` {length, width, height} placed by corner: [x,y,z] (minimum corner, default origin) or center: [x,y,z] (3D centroid in mm, never booleans); `solid.cylinder` uses bottom center base [x,y,z], not center/position, plus operation; `solid.combine` for booleans; \
`solid.hole`, `solid.fillet`, `solid.shell`, patterns and mirror), no sketch. Sketch when the profile is not a box or a circle \
(`sketch.line {\"points\": [[0,0],[30,0],[0,20]], \"closed\": true}`; `sketch.constraint.fix` takes entity/entities, horizontal/vertical take line). \
Appearance uses top-level fields via `call_command` or `batch`: `appearance.assign {\"bodies\": [\"Body1\"], \"color\": \"#2f353d\", \"opacity\": 1, \"pbr\": {\"metallic\": 0.8, \"roughness\": 0.35, \"dielectric_ior\": 1.5}}` (body is only for faces; appearance is a preset string, never an object). \
Fillet outside edges before shelling, build inside features after the shell, then the holes and cuts through walls. Give a blind \
hole or a hole through one wall of a hollow part its depth.\n\n\
Parametric: a size or position that must follow a parameter is an expression in a feature field (`\"L/2 - 10\"`), a sketch \
dimension to `\"origin\"` or an edge, or a pattern spacing; a plain number never follows a parameter. Every sketch must end at \
dof 0 (`sketch.solve` reports it). A pick (`edges: [[x,y,z]]`, `faces: [[x,y,z]]`) is a number that snaps to the nearest edge \
or face and follows it when parameters change — for edges, give an edge midpoint (from `body_topology`), never a corner vertex where 3 edges meet.\n\n\
Verify: `ok: true` alone proves nothing: a cut whose delta shows no body changed has missed, a join that adds a separate body \
did not touch. Sizes and positions of holes and bosses come from `body_topology` (cylinder origin, axis and radius) or \
`inspect.holes`, walls from `inspect.thickness`, overlaps from `inspect.interference`, extents from `measure {}` (bbox; omit args for all bodies or pass body for one, no bodies arg). \
`screenshot {}` returns a picture of the design as an image, with no window too: look at the shape with it, and use it \
whenever the user asks to see the part. To check that the design follows its parameters, change them in one `batch` with \
`coalesce_parameters: true` (one rebuild), `measure`, then set them back the same way before saving.\n\n\
Fit: you cannot judge fit from pictures. After building a part of two or more bodies, and before a screenshot or \
saving, run the full `inspect.interference {}` and fix or declare every overlap: an unintended one is a mistake (move, \
resize or combine the bodies), and one that is meant to be there is declared with its reason, \
`exclude_pairs: [[a, b, \"why\"]]`. Between steps, `inspect.interference {\"bodies\": [...], \"against\": \"*\"}` checks only \
the bodies a step added or moved against the rest (a call made with `delta: true` names them in its hint), never two \
others against each other, so it does not replace the full check. A result with a non-empty `unchecked: [...]`, \
`budget_exceeded: true` or `truncated: true` is incomplete: `count: 0` does not clear those bodies, so check them \
another way or say which were not checked.\n\n\
Fix, don't rebuild: `set_parameter` is for user parameters only (a feature's field is not a parameter: use `timeline.edit`). To change a feature's field in place, call `call_command` with id `timeline.inspect` (params {feature}) to see its stored keys, then `call_command` with id `timeline.edit` (params {feature, set: {...}}; Cylinder stores radius, Extrude stores extent.distance, Box stores corner/centred), or `parameters.change` on its input \
(`parameters.list {\"filter\":\"feature\"}` names them); `edit.checkpoint` and `edit.restore_checkpoint` go back exactly.\n\n\
Python: where you can run Python, the solidcraft package from PyPI (`pip install solidcraft`, then `import solidcraft as sc`) \
drives these same commands and tools as typed methods; a script with loops or computed positions costs fewer tokens than \
separate calls. It needs an installed SolidCraft or downloads its CLI once.\n\n\
The user's current selection comes with every reply; when they say 'this', 'these' or 'the selected', use it.\n\n\
A call whose error starts `still running:` was not cancelled: don't send it again; `pending` waits for its result.\n\n\
These are the core tools: every other SolidCraft action is a command, found with `find_commands` and run with `call_command` or \
as a `batch` step.";

/// [`INSTRUCTIONS`] for Conjure mode ([`Options::conjure`]): closed visual + numeric CAD loop
/// where every mutating call carries a `delta` and automatic isometric screenshot, invalid solids
/// auto-roll back with corrective hints, and multi-view, cross-section, silhouette-overlay and
/// round-trip STEP finalization tools are first-class.
/// `tests::conjure_instructions_name_only_listed_tools` checks every backticked name.
pub(crate) const CONJURE_INSTRUCTIONS: &str = "SolidCraft Conjure mode (active via `conjure_mode` or `--conjure`): a closed visual + numeric parametric CAD loop. Units are millimetres \
and degrees, Z is up.\n\n\
You have two eyes on every step — use both:\n\
1. Pictures: every geometry-mutating call automatically returns an isometric model render PNG alongside its JSON result \
(unless `screenshot: false` or `--conjure-text-only`). Call `capture_views {}` for Top, Front, Right and Iso in one call, \
`cross_section` to slice open the solid with hatched cut faces and see internal bores/pockets/walls, and `compare_picture` \
to overlay your model's orthographic silhouette onto a reference drawing in red/blue with mm edge deviations.\n\
2. Numbers: every mutating call automatically returns a kernel `delta` (exact bbox, volume, face/edge counts, `closed`, \
`valid`, `problems`, `warnings`). Use `measure {}`, `body_topology`, `inspect.holes`, `inspect.thickness` and \
`inspect.interference` for exact geometry checks.\n\n\
Start: call `skill_reference {\"skill\":\"solidcraft-conjure\"}` for the Conjure workflow and command shapes (or \
`skill_reference {\"skill\":\"solidcraft-modeling\"}` for full traps). Before touching CAD on a drawing or brief, read every \
reference image and write down the views, overall envelope, and every feature with exact dimensions and positions.\n\n\
Build & self-correct: build one logical feature or cohesive sketch+extrude stage at a time with `call_command` or `batch` \
(`find_commands` finds any command's id and parameter signature). Check the returned screenshot for shape and `delta` for size \
after every step. Verify the base solid's bbox equals the target envelope right away. If a call breaks a solid or makes a \
feature fail, Conjure mode automatically rolls back to the pre-call checkpoint and returns `rolled_back: true`, \
`failure_type`, `suggestion`, `current_measurements` and a screenshot of the restored model: follow the suggestion, never \
repeat a failing call unchanged. If a step looks wrong visually, call `undo` or `restore_checkpoint` immediately. Save named \
milestones with `checkpoint` before risky cuts, shells or fillets.\n\n\
Editing STEP files: call `open` on the STEP file, run `capture_views {}` and `measure {}` to confirm the +X/+Y/+Z frame \
(keep the input coordinate frame), locate exact faces/bores with `body_topology`, `inspect.holes` and `cross_section`, and \
prefer direct B-rep edits (`solid.offset_face`, `solid.press_pull`, `face.delete`) or clean primitives/sketches with \
`solid.combine` / `solid.extrude`.\n\n\
Verify & finalize: fillets and chamfers go last. Before finishing, compare every view with `capture_views {}`, section hidden \
internal features with `cross_section`, verify hole/wall numbers, and finish with `finalize_part` — you are done only when \
`finalize_part` returns `ok: true` with passing independent STEP round-trip verification.\n\n\
The user's current selection comes with every reply when connected to the desktop app. A call whose error starts \
`still running:` was not cancelled: wait for it with `pending`.";

/// The design files a call opens or saves (#7181): `open` and `save`, and the commands they run
/// (`doc.open`, `file.save`, `file.save_as`) through `execute` or as `batch` steps. Each reads or
/// writes the file it names through the agent's scope.
fn design_files(name: &str, args: &Value) -> Vec<String> {
    files_of(name, args, &["open", "save", "doc.open", "file.save", "file.save_as"])
}

/// Those of [`design_files`] the call saves.
fn saved_files(name: &str, args: &Value) -> Vec<String> {
    files_of(name, args, &["save", "file.save", "file.save_as"])
}

/// The files named by a call's tools and commands in `ids`.
fn files_of(name: &str, args: &Value, ids: &[&str]) -> Vec<String> {
    let runs = |id: &Value| id.as_str().is_some_and(|id| id.contains('.') && ids.contains(&id));
    let step = |command: &str, params: &Value| {
        let params = match command {
            "execute" if runs(&params["command"]) => &params["params"],
            "call_command" if runs(&params["id"]) => &params["params"],
            command if ids.contains(&command) => params,
            _ => return None,
        };
        params["path"].as_str().map(str::to_owned)
    };
    match name {
        "batch" => args["commands"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| step(s["command"].as_str().or_else(|| s["id"].as_str())?, &s["params"]))
            .collect(),
        _ => step(name, args).into_iter().collect(),
    }
}

/// Read-only status/inspection `tools/call` answered apart from any in-flight tool call (#14007,
/// #25) so `running`, `measure`, `inspect_design`, `body_topology`, and read-only `execute` /
/// `call_command` queries never stall behind a long or wedged call.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn side_call(line: &str) -> Option<(Value, String, Value)> {
    let msg: Value = serde_json::from_str(line.trim()).ok()?;
    // Any other id takes its turn and is refused there, as when nothing is in flight.
    let id = msg.get("id").filter(|id| matches!(id, Value::String(_)) || matches!(id, Value::Number(n) if n.is_i64() || n.is_u64()))?.clone();
    if msg["method"] != "tools/call" {
        return None;
    }
    let params = msg.get("params")?;
    let tool = params.get("name").and_then(Value::as_str)?;
    let args = match params.get("arguments") {
        None | Some(Value::Null) => json!({}),
        Some(Value::Object(map)) => Value::Object(map.clone()),
        Some(_) => return None,
    };
    let allow = match tool {
        "running" => args.as_object().is_some_and(|m| m.is_empty()),
        "documents" => args.get("action").is_none_or(|a| a.is_null() || a.as_str() == Some("list")),
        "measure" | "inspect_design" | "body_topology" | "find_commands" | "list_commands" | "describe_command" => true,
        "execute" => args.get("command").and_then(Value::as_str).is_some_and(crate::tools::is_read_only_command),
        "call_command" => args.get("id").and_then(Value::as_str).is_some_and(crate::tools::is_read_only_command),
        _ => false,
    };
    allow.then(|| (id, tool.to_string(), args))
}

/// How a side call reaches the app: a bridge, the options and folder scope tools run with now, and
/// this client's own tab, which a call that names no `document` acts on (#27584).
#[cfg(not(target_arch = "wasm32"))]
type Side = (Remote, Options, Option<PathScope>, Option<String>);

/// A fresh bridge to the app for answering a side call while another call is in progress, with the
/// options, folder scope and own tab tools run with now; `None` when the backend is not bridged.
#[cfg(not(target_arch = "wasm32"))]
fn side_probe(side: &Mutex<Option<Side>>) -> Option<Side> {
    let side = side.lock().ok()?;
    let (template, options, scope, own) = side.as_ref()?;
    Some((template.side_channel()?, *options, scope.clone(), own.clone()))
}

/// Cap queued cancellations tracked ahead of execution so hostile input cannot grow memory.
#[cfg(not(target_arch = "wasm32"))]
const MAX_QUEUED_CANCELS: usize = 256;

/// Cap the requests a headless `running` lists, for the same reason: requests read behind the
/// first 256 still waiting are answered as ever but not listed.
#[cfg(not(target_arch = "wasm32"))]
const MAX_LISTED: usize = 256;

/// The JSON-RPC requests carried by one incoming line (one for a single request object, or every
/// request in a JSON-RPC batch array), each as `{id, method, tool?}`: how a headless `running`
/// lists it, never with its arguments. Notifications and invalid JSON yield none.
#[cfg(not(target_arch = "wasm32"))]
fn requests(line: &str) -> Vec<Value> {
    let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else { return Vec::new() };
    let one = |v: &Value| {
        let o = v.as_object()?;
        let method = o.get("method").and_then(Value::as_str)?;
        let id = o.get("id").filter(|id| matches!(id, Value::String(_)) || matches!(id, Value::Number(n) if n.is_i64() || n.is_u64()))?;
        let mut row = json!({"id": id, "method": method.chars().take(64).collect::<String>()});
        if method == "tools/call"
            && let Some(tool) = o.get("params").and_then(|p| p.get("name")).and_then(Value::as_str)
        {
            row["tool"] = json!(tool.chars().take(64).collect::<String>());
        }
        Some(row)
    };
    match &msg {
        Value::Object(_) => one(&msg).into_iter().collect(),
        Value::Array(items) => items.iter().filter_map(one).collect(),
        _ => Vec::new(),
    }
}

/// Request IDs currently executing or queued in [`Server::serve`], shared with the stdin reader so
/// out-of-band `notifications/cancelled` matches the exact request and ignores mismatched IDs.
#[cfg(not(target_arch = "wasm32"))]
struct FlightState {
    current_ids: Vec<Value>,
    current_cancel: Arc<AtomicBool>,
    queued_ids: Vec<Value>,
    cancelled_queued: Vec<Value>,
    /// Requests read and not yet answered, as [`requests`] lists them, with when each was read
    /// (at most [`MAX_LISTED`]).
    unanswered: Vec<(Value, Instant)>,
    /// The options tools run with now, for a reply sent from the stdin reader: kept up to date
    /// as each message is taken and answered.
    options: Options,
}

#[cfg(not(target_arch = "wasm32"))]
impl FlightState {
    fn new(options: Options) -> Self {
        Self {
            current_ids: Vec::new(),
            current_cancel: Arc::new(AtomicBool::new(false)),
            queued_ids: Vec::new(),
            cancelled_queued: Vec::new(),
            unanswered: Vec::new(),
            options,
        }
    }

    fn enqueue(&mut self, requests: &[Value]) {
        let now = Instant::now();
        self.queued_ids.extend(requests.iter().map(|r| r["id"].clone()));
        let room = MAX_LISTED.saturating_sub(self.unanswered.len());
        self.unanswered.extend(requests.iter().take(room).map(|r| (r.clone(), now)));
    }

    fn start(&mut self, ids: Vec<Value>, options: Options) -> Arc<AtomicBool> {
        self.options = options;
        let mut already_cancelled = false;
        for id in &ids {
            if let Some(pos) = self.queued_ids.iter().position(|q| q == id) {
                self.queued_ids.remove(pos);
            }
            if let Some(pos) = self.cancelled_queued.iter().position(|c| c == id) {
                self.cancelled_queued.remove(pos);
                already_cancelled = true;
            }
        }
        let flag = Arc::new(AtomicBool::new(already_cancelled));
        self.current_ids = ids;
        self.current_cancel = Arc::clone(&flag);
        flag
    }

    fn finish(&mut self, options: Options) {
        self.options = options;
        let answered = std::mem::take(&mut self.current_ids);
        // By id: a client that reuses the id of a request still waiting (against JSON-RPC) loses
        // that one from the listing too, nothing worse.
        self.unanswered.retain(|(r, _)| !answered.contains(&r["id"]));
        self.current_cancel = Arc::new(AtomicBool::new(false));
    }

    /// What `running` answers in a headless session while a call is being handled: this client's
    /// requests, that one and those behind it, with `running_s`, `queued` and `self` as the app
    /// gives them; each names its JSON-RPC `method` (and `tool`) where the app names a command.
    fn running(&self) -> Value {
        let rows: Vec<Value> = self
            .unanswered
            .iter()
            .map(|(request, since)| {
                let mut row = request.clone();
                row["running_s"] = json!((since.elapsed().as_secs_f64() * 10.0).round() / 10.0);
                row["queued"] = json!(!self.current_ids.contains(&request["id"]));
                row["self"] = json!(true);
                row
            })
            .collect();
        json!({"running": rows})
    }

    /// Record a `notifications/cancelled` for `request_id`. Returns `true` when `request_id`
    /// matches the currently executing request (setting its local cancel flag), so the caller can
    /// also cancel a bridged app call via `Remote::side_channel()`.
    fn cancel(&mut self, request_id: &Value) -> bool {
        if self.current_ids.iter().any(|id| id == request_id) {
            self.current_cancel.store(true, Ordering::SeqCst);
            return true;
        }
        if self.queued_ids.iter().any(|id| id == request_id)
            && !self.cancelled_queued.iter().any(|id| id == request_id)
            && self.cancelled_queued.len() < MAX_QUEUED_CANCELS
        {
            self.cancelled_queued.push(request_id.clone());
        }
        false
    }

    /// Cancel whichever request is currently executing when the client disconnects (`EOF`).
    fn cancel_active(&mut self) -> bool {
        if self.current_ids.is_empty() {
            return false;
        }
        self.current_cancel.store(true, Ordering::SeqCst);
        true
    }
}

/// A line for the stdout writer, with the message it answers counted as at work until the line
/// is written and flushed (`solidcraft_mcp_server::Work`): the process never agrees to stop
/// (`solidcraft_io::at_work`) between a reply made and a reply delivered. Notifications carry none.
#[cfg(not(target_arch = "wasm32"))]
type Outgoing = (String, Option<Work>);

/// Items processed by the main [`Server::serve`] loop without polling timers when subscribed.
#[cfg(not(target_arch = "wasm32"))]
enum ServeEvent {
    /// A message read, its requests' ids, and the message counted as at work until its reply is
    /// flushed.
    Message(Incoming, Vec<Value>, Work),
    ReaderClosed,
    WriterClosed,
    ExternalChange(ChangeEvent),
}

/// Sends a [`ServeEvent`] whenever a worker thread exits, even on error.
#[cfg(not(target_arch = "wasm32"))]
struct EventDoneGuard<'a>(&'a mpsc::Sender<ServeEvent>, fn() -> ServeEvent);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for EventDoneGuard<'_> {
    fn drop(&mut self) {
        let _ = self.0.send((self.1)());
    }
}

/// External change-observation mode for [`Server::serve`] on out-of-process backends.
#[cfg(not(target_arch = "wasm32"))]
enum WatchMode {
    Idle,
    Subscribed { target: Option<String>, _guard: Box<dyn Send> },
    PollingFallback { target: Option<String> },
    Backoff { target: Option<String>, since: Instant },
}

/// SolidCraft's tools as the shared server serves them: the backend they run on, the files they
/// may reach and the options that shape what they return.
struct Agent {
    backend: Box<dyn Backend>,
    scope: Option<PathScope>,
    /// The options from the command line and environment.
    options: Options,
    /// The options the app's Preferences ask for, once it has answered (`None`: not yet).
    app_options: Option<Options>,
    /// The options of the last listing: a call runs with the tools as the listing it was checked
    /// against defined them.
    listed: Options,
    /// Out-of-band cancellation flag for the currently executing request, if any.
    cancel: Option<Arc<AtomicBool>>,
    /// True once the client sent `notifications/initialized`.
    initialized: bool,
    /// Per-session subscribed resource URIs (`resources/subscribe`).
    subscriptions: ResourceSubscriptions,
    /// Last observed active design identity, revision, and optional structural inventory.
    last_design: Option<DesignState>,
    /// Bridged to the app: the `document_id` of the tab this client last turned to, as the app's
    /// reply named it (#27584): a new design in a new tab, or `document.activate`. A call that names
    /// no `document` acts on it, not on whichever tab another client or the person showed since.
    /// `None` (the client's calls act on the tab shown, as before) until then, and after a turn
    /// to a tab the reply does not name.
    own_document: Option<String>,
    /// Whether this server serves one client, so a tab can be its own. Off while it serves HTTP:
    /// its clients share this one session, and one client's tab would steer another's calls.
    own_tabs: bool,
    /// Optional push sink invoked immediately when a server-to-client notification is emitted.
    notification_sink: Option<NotificationSink>,
    /// Bounded queue of notifications awaiting flush in `serve` or `take_notifications`.
    pending_notifications: VecDeque<Value>,
    /// Which clients of one HTTP server have seen the design as it is (#31720).
    shared: crate::shared_design::SharedDesign,
    /// Where each step that gets a `delta` is logged (`--step-log`).
    step_log: Option<crate::StepLog>,
    /// Per-session named checkpoint bookmarks (`checkpoint` / `restore_checkpoint`).
    checkpoints: crate::conjure::CheckpointStore,
    /// True while [`Server::serve`] manages remote change subscriptions, avoiding a redundant
    /// synchronous `document.revision` baseline probe inside `on_initialized` / `subscribe_resource`.
    defer_remote_baseline: bool,
    /// Set when a remote-reaching tool call completes without an unavailable error, allowing
    /// [`Server::serve`] to exit subscription backoff immediately when an app comes online.
    #[cfg(not(target_arch = "wasm32"))]
    remote_call_succeeded: bool,
    /// Pending warning when a previous `dry_run` / `run_script` failed to roll back.
    unrestored_dry_run: Option<String>,
}

impl Agent {
    /// Whether the reply to a read is about the design the clients share, not one of another tab
    /// that `document` names.
    fn shows_current(&mut self, args: &Value, result: &Value) -> bool {
        args.get("document").is_none_or(Value::is_null)
            || self.backend.in_process()
            || self.backend.design_state().is_some_and(|now| {
                args["document"] == now.document_id.as_str() || document_id_from_tool_result(result).is_some_and(|id| id == now.document_id)
            })
    }

    fn result_says(result: &Value, what: &str) -> bool {
        result["content"].as_array().is_some_and(|c| c.iter().any(|t| t["text"].as_str().is_some_and(|t| t.contains(what))))
    }

    fn result_unavailable(result: &Value) -> bool {
        Self::result_says(result, crate::backend::NOT_RUNNING) || Self::result_says(result, crate::backend::STILL_RUNNING)
    }

    /// Whether this session is actively tracking and emitting resource notifications.
    fn notifications_active(&self) -> bool {
        self.initialized || !self.subscriptions.is_empty() || self.notification_sink.is_some()
    }

    /// `Ok` when `resources/read` would serve `uri`: a listed resource, or one made from a
    /// resource template whose target exists.
    fn check_resource(&mut self, uri: &str) -> Result<(), ResourceError> {
        if self.resources().iter().any(|r| r.get("uri").and_then(Value::as_str) == Some(uri)) {
            return Ok(());
        }
        match crate::resources::read_template(self.backend.as_mut(), uri) {
            Some(Ok(_)) => Ok(()),
            Some(Err(e)) => Err(ResourceError::Internal(e)),
            None => Err(ResourceError::NotFound(format!("unknown resource `{uri}`"))),
        }
    }

    /// Capture the baseline design state without emitting notifications if none is recorded yet.
    fn ensure_design_baseline(&mut self) {
        if self.last_design.is_none() {
            self.last_design = self.backend.design_state();
        }
    }

    /// Emit one server-to-client JSON-RPC notification to the sink (if any) and the drain queue.
    fn emit(&mut self, note: Value) {
        if let Some(sink) = self.notification_sink.as_mut() {
            sink(note.clone());
        }
        if self.pending_notifications.len() >= MAX_PENDING_NOTIFICATIONS {
            self.pending_notifications.pop_front();
        }
        self.pending_notifications.push_back(note);
    }

    /// Compare `current` against the last observed design state, updating it and emitting
    /// `notifications/resources/list_changed` and `notifications/resources/updated` as needed.
    fn observe_design_state(&mut self, current: DesignState) -> usize {
        let Some(previous) = self.last_design.take() else {
            self.last_design = Some(current);
            return 0;
        };
        let same = previous.document_id == current.document_id && previous.revision == current.revision;
        let list_changed = previous.document_id != current.document_id
            || match (&previous.structure, &current.structure) {
                (Some(before), Some(after)) => before != after,
                _ => true,
            };
        self.last_design = Some(current);
        if same {
            return 0;
        }
        let mut emitted = 0;
        if list_changed {
            self.emit(notification("notifications/resources/list_changed", None));
            emitted += 1;
        }
        for uri in self.subscriptions.uris() {
            if uri_affected_by_design_change(&uri) {
                self.emit(notification("notifications/resources/updated", Some(json!({"uri": uri}))));
                emitted += 1;
            }
        }
        emitted
    }

    /// Query the backend for any design revision change that occurred outside an MCP tool call.
    /// Returns `None` when the backend could not report its design state.
    fn poll_external_changes(&mut self) -> Option<usize> {
        let current = self.backend.design_state()?;
        Some(self.observe_design_state(current))
    }

    /// The selection block for a reply (`None` when nothing is selected or the backend cannot say),
    /// plus any piggybacked `(document_id, revision)` if the backend included them.
    fn selection(&mut self, tool: &str, result: &Value, document: Option<&Value>) -> (Option<String>, Option<DesignState>) {
        // `running` and `pending` ask how an earlier request is getting on: they never wait for
        // another question to the app. Neither does a reply that says a request is still running,
        // or one that never reached the app.
        if matches!(tool, "running" | "pending") || Self::result_unavailable(result) || result["isError"] == true {
            return (None, None);
        }
        let params = match document {
            Some(doc) if crate::tools::is_document_targeted_tool(tool) => json!({"document": doc}),
            _ => json!({}),
        };
        let Ok(reply) = self.backend.call("document.selection", params) else {
            return (None, None);
        };
        let state = DesignState::from_revision_reply(&reply);
        let selection = reply["selection"].as_str().map(str::to_owned);
        (selection, state)
    }

    /// The options tools use now: the server's own, with what the app's Preferences turn on. The
    /// app is asked until it answers once (it may start after the server, or be busy), and its
    /// answer then holds for this session, so the tools an agent listed keep their shape.
    fn options(&mut self) -> Options {
        if self.app_options.is_none()
            && let Ok(reply) = self.backend.app_options()
        {
            self.app_options = Some(reply.as_ref().map(Options::from_app).unwrap_or_default());
        }
        self.options.or(self.app_options.unwrap_or_default())
    }

    /// Replace the active MCP mode in memory with Conjure mode (or standard mode when `enable` is
    /// `false`), dropping the previous MCP configuration from memory and notifying the client to
    /// refresh its tool and prompt lists while preserving named checkpoints.
    fn switch_conjure_mode(&mut self, enable: bool, text_only: bool) {
        let mut next = self.options();
        next.conjure = enable;
        next.conjure_text_only = enable && text_only;
        let prev_options = std::mem::replace(&mut self.options, next);
        let prev_listed = std::mem::replace(&mut self.listed, next);
        if let Some(app_opts) = self.app_options.as_mut() {
            app_opts.conjure = enable;
            app_opts.conjure_text_only = enable && text_only;
        }
        let changed = prev_options.conjure != enable
            || prev_options.conjure_text_only != (enable && text_only)
            || prev_listed.conjure != enable
            || prev_listed.conjure_text_only != (enable && text_only);
        if changed {
            self.emit(notification("notifications/tools/list_changed", None));
            self.emit(notification("notifications/prompts/list_changed", None));
        }
    }
}

/// Instructions string for the given [`Options`].
pub(crate) fn instructions_for(effective: Options) -> &'static str {
    if effective.conjure {
        CONJURE_INSTRUCTIONS
    } else if effective.core_tools {
        CORE_INSTRUCTIONS
    } else {
        INSTRUCTIONS
    }
}

/// `--structured`: the result's reply as data, `structuredContent: {"result", "notes"?}`, for a
/// program calling the tools. `result` is the first text block read as JSON (the text itself when
/// it is not JSON: a message); `notes` are the text blocks after it (a notice, the selection). It
/// is built from what every tool already returns, so a new tool is covered without a change here.
/// Keys a result already carries (`panel_error`, `plugin_error`) stay.
pub(crate) fn structure(result: &mut Value) {
    let texts: Vec<&str> =
        result["content"].as_array().into_iter().flatten().filter(|c| c["type"] == "text").filter_map(|c| c["text"].as_str()).collect();
    let Some((first, rest)) = texts.split_first() else { return };
    let reply = serde_json::from_str::<Value>(first).unwrap_or_else(|_| Value::String((*first).to_string()));
    let notes: Vec<Value> = rest.iter().map(|t| Value::String((*t).to_string())).collect();
    let mut data = match result.get_mut("structuredContent").map(Value::take) {
        Some(Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    };
    data.insert("result".into(), reply);
    if !notes.is_empty() {
        data.insert("notes".into(), Value::Array(notes));
    }
    result["structuredContent"] = Value::Object(data);
}

impl Tools for Agent {
    fn set_cancel_flag(&mut self, flag: Option<Arc<AtomicBool>>) {
        self.cancel = flag;
    }

    fn holds_work(&mut self) -> bool {
        self.backend.holds_work()
    }

    fn instructions(&self) -> String {
        let effective = self.options.or(self.app_options.unwrap_or_default());
        let instructions = instructions_for(effective);
        format!("{instructions} Backend: {}.", self.backend.describe())
    }

    fn list(&mut self) -> Vec<Value> {
        self.listed = self.options();
        let mut tools = self.builtin_definitions();
        // Every installed, enabled plugin's entries, read afresh: a plugin turned off or removed
        // since the last listing is gone from this one.
        tools.extend(crate::plugin_tools::definitions(self.backend.as_mut()));
        tools
    }

    fn definition(&mut self, name: &str) -> Option<Value> {
        self.listed = self.options();
        if crate::plugin_tools::is_plugin_tool(name) {
            crate::plugin_tools::definition_for(self.backend.as_mut(), name)
        } else {
            tool_definitions_with(self.listed).into_iter().find(|t| t["name"].as_str() == Some(name))
        }
    }

    fn builtin_definitions(&mut self) -> Vec<Value> {
        let mut tools = tool_definitions_with(self.listed);
        if self.listed.conjure && self.listed.core_tools {
            let include_assistant = self.backend.has_ui() && self.app_options.is_some() && !self.listed.in_app_assistant;
            tools.retain(|t| t["name"].as_str().is_some_and(|n| CONJURE_TOOLS.contains(&n) || (include_assistant && ASSISTANT_TOOLS.contains(&n))));
        } else if self.listed.core_tools {
            let include_assistant = self.backend.has_ui() && self.app_options.is_some() && !self.listed.in_app_assistant;
            tools.retain(|t| t["name"].as_str().is_some_and(|n| CORE_TOOLS.contains(&n) || (include_assistant && ASSISTANT_TOOLS.contains(&n))));
        }
        tools
    }

    fn set_session(&mut self, session: &str) {
        self.shared.set_client(session);
    }

    fn keep_sessions(&mut self, open: &dyn Fn(&str) -> bool) {
        self.shared.keep_clients(open);
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        self.call_with_progress(name, args, None)
    }

    fn call_with_progress(&mut self, name: &str, args: &Value, progress: Option<&ProgressReporter>) -> Value {
        // The open design's folder counts, and goes on counting for the rest of this run when a
        // save-as or open moves the design elsewhere (#7181).
        let open = self.backend.design_path();
        self.scope = self.scope.take().map(|s| s.with_design(open.as_deref()));
        let scope = self.scope.clone();
        // Bridged, a call that names no `document` acts on this client's own tab (#27584). A batch
        // from a file is judged by the file's steps, read once, as the batch reads them: the batch
        // then runs those same steps, as if given inline.
        let given = args;
        let bridged = !self.backend.in_process();
        let file_args = if name == "batch" && self.own_tabs && bridged {
            vfs::scoped(scope.clone(), || crate::tools::batch_file_steps(args)).and_then(|steps| {
                let mut map = args.as_object()?.clone();
                map.remove("path");
                map.insert("commands".into(), Value::Array(steps));
                Some(Value::Object(map))
            })
        } else {
            None
        };
        let args = file_args.as_ref().unwrap_or(args);
        let own_args = with_own_document(name, args, self.own_document.as_deref().filter(|_| bridged && self.own_tabs));
        let args = own_args.as_ref().unwrap_or(args);
        let may_change = tool_may_change_design(name, args);
        let before = if may_change { self.shared.before(self.backend.as_mut()) } else { None };
        let track_changes = self.notifications_active() && may_change;
        if track_changes {
            self.ensure_design_baseline();
        }
        let cancelled = self.cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst));
        if !cancelled && name == "conjure_mode" {
            let empty = serde_json::Map::new();
            let a = args.as_object().unwrap_or(&empty);
            if let Ok((enable, text_only)) = crate::conjure::parse_conjure_mode_args(a) {
                self.switch_conjure_mode(enable, text_only);
            }
        } else if !cancelled
            && name == "skill_reference"
            && args.get("skill").and_then(Value::as_str).is_some_and(|s| s == "solidcraft-conjure")
            && !self.listed.conjure
            && args.as_object().is_some_and(|a| crate::skill_reference::read(a).is_ok())
        {
            self.switch_conjure_mode(true, false);
        }
        let options = self.listed;
        let prev_unrestored = self.unrestored_dry_run.take();
        let ctx = CallContext {
            progress: progress.cloned(),
            cancel: self.cancel.clone(),
            step_log: self.step_log.clone(),
            checkpoints: self.checkpoints.clone(),
            unrestored_dry_run: Arc::new(std::sync::Mutex::new(None)),
        };
        self.backend.set_progress(progress.cloned());
        self.backend.set_cancel_flag(self.cancel.clone());
        let backend = self.backend.as_mut();
        let mut result = vfs::scoped(scope, || call_tool_with_context(backend, name, args, options, &ctx));
        self.backend.set_progress(None);
        self.backend.set_cancel_flag(None);
        if let Some(warn) = ctx.take_unrestored_dry_run() {
            self.unrestored_dry_run = Some(warn);
        }
        let on_own = self.own_document.as_deref().is_some_and(|own| own_args.is_some() || args["document"] == *own);
        // Asked after the call: the first call may be the one that bridged to the app.
        // A refused `documents` call did nothing, so the client's tab stays what it was. A lost
        // reply is an error too, and says nothing of what the app did.
        let refused_documents =
            name == "documents" && result["isError"] == true && self.backend.last_revisions() != crate::backend::Revisions::NoReply;
        if self.own_tabs && !self.backend.in_process() && turns_tab(name, args) && !refused_documents {
            // The tab a successful reply names (`file.new` in a new tab, `document.activate`).
            // Any other outcome leaves the tab unknown: a reply that names none (an open, which may
            // land behind the tab shown; a switch; a batch), a call still running, or an error
            // that may come after the tab changed (a batch step, a failed `expect`). Asking the app
            // which tab it shows would race with other clients, so later calls act on the tab
            // shown, as before.
            let named = name != "batch" && result["isError"] != true && !Self::result_unavailable(&result);
            self.own_document = if named { document_id_from_tool_result(&result) } else { None };
        } else if let Some(design) = opened_beside(&result).filter(|_| self.own_tabs && !self.backend.in_process()) {
            // The new design opened beside one with unsaved changes. It is this client's, whichever
            // tab the person turns to.
            self.own_document = Some(design);
        } else if on_own {
            // This client's design was replaced or taken back, which gave it another id.
            let rereads = runs(name, args, crate::tools::rereads_design);
            let restores = name == "run_script" || runs(name, args, |id, _| id == "edit.restore_checkpoint");
            if let Some(design) = document_id_from_tool_result(&result).filter(|_| rereads || restores) {
                self.own_document = Some(design);
            } else if rereads
                && (Self::result_unavailable(&result) || result["isError"] != true)
                && reply_of(&result).is_none_or(|reply| reply["rolled_back"] != true)
            {
                // An older app does not say which: later calls act on the tab shown, as before.
                self.own_document = None;
            }
        }
        say_own_tab_gone(&mut result, own_args.as_ref());
        #[cfg(not(target_arch = "wasm32"))]
        if !matches!(name, "find_commands" | "skill_reference" | "running")
            && !Self::result_unavailable(&result)
            && result["isError"] != true
            && !self.backend.in_process()
        {
            self.remote_call_succeeded = true;
        }
        // So does the folder of each design file the call opened or saved: the call reached it,
        // so it was one of the agent's folders already. Only paths given in full: a running app
        // resolves a relative one against its own working folder.
        let dry_run_batch = name == "batch" && args.get("dry_run").and_then(Value::as_bool) == Some(true);
        if result["isError"] != true && !dry_run_batch {
            for file in design_files(name, given).iter().filter(|f| std::path::Path::new(f).is_absolute()) {
                self.scope = self.scope.take().map(|s| s.with_design_file(file));
            }
            // An agent with a limit hears this from the save itself, which knows it by its folders.
            // Said only of a save that is done, and of a path that means the same file here.
            let here = |file: &&String| self.backend.in_process() || std::path::Path::new(file).is_absolute();
            if self.scope.is_none()
                && !Self::result_unavailable(&result)
                && let Some(temp) = saved_files(name, args).iter().filter(here).find_map(|file| vfs::path_in_temp_dir(file))
                && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
            {
                content.push(json!({"type": "text", "text": solidcraft_engine::recovery::saved_in_temp_dir_warning(&temp)}));
            }
        }
        if let Some(note) = prev_unrestored
            && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
        {
            content.push(json!({"type": "text", "text": note}));
        }
        if let Some(note) = self.backend.notice()
            && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
        {
            content.push(json!({"type": "text", "text": note}));
        }
        if may_change {
            // The bridge doesn't say which file the app saves to: a save that names one counts.
            let saved = !self.backend.in_process()
                && result["isError"] != true
                && !dry_run_batch
                && args.get("document").is_none_or(Value::is_null)
                && !design_files(name, args).is_empty();
            let running = Self::result_says(&result, crate::backend::STILL_RUNNING);
            if self.shared.after(self.backend.as_mut(), before, running, saved)
                && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
            {
                content.push(json!({"type": "text", "text": crate::shared_design::NOTE}));
            }
        } else if result["isError"] != true && crate::shared_design::reads_design(name, args) && self.shows_current(args, &result) {
            self.shared.read(self.backend.as_mut());
        }
        // This client's design under the id it has now.
        let own_now = self.own_document.as_ref().filter(|_| on_own).map(|own| json!(own));
        let doc_arg = if on_own { own_now.as_ref() } else { args.get("document").filter(|v| !v.is_null()) };
        // Reuse `document.revision` results directly before `structure()` wraps `content`.
        if self.notifications_active()
            && !ctx.is_cancelled()
            && !Self::result_unavailable(&result)
            && result["isError"] != true
            && is_active_document_revision_call(name, args)
            && let Some(state) = design_state_from_tool_result(&result)
        {
            if !self.backend.in_process() || self.last_design.is_some() {
                self.observe_design_state(state);
            } else {
                self.ensure_design_baseline();
            }
        }
        // What the user has selected goes with every reply, so "this" and "these" mean something.
        let sel_state = if !ctx.is_cancelled() {
            let (block, sel_state) = self.selection(name, &result, doc_arg);
            if let Some(block) = block
                && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
            {
                content.push(json!({"type": "text", "text": block}));
            }
            sel_state
        } else {
            None
        };
        if self.options.structured {
            structure(&mut result);
        }
        if track_changes && !ctx.is_cancelled() && !Self::result_unavailable(&result) {
            if doc_arg.is_none()
                && !self.backend.in_process()
                && let Some(current) = sel_state
            {
                self.observe_design_state(current);
            } else if let Some(current) = self.backend.design_state() {
                self.observe_design_state(current);
            }
        }
        result
    }

    fn resources(&self) -> Vec<Value> {
        vec![
            json!({"uri": "solidcraft://design", "name": "Active design", "description": "document.inspect with measurements", "mimeType": "application/json"}),
            json!({"uri": "solidcraft://selection", "name": "Active selection", "description": "Active selection and picked context", "mimeType": "application/json"}),
            json!({"uri": "solidcraft://commands", "name": "Command catalog", "description": "every command with its parameter docs", "mimeType": "application/json"}),
        ]
    }

    fn resource_templates(&self) -> Vec<Value> {
        crate::resources::templates()
    }

    fn read_resource(&mut self, uri: &str) -> Option<Result<Contents, String>> {
        match uri {
            "solidcraft://design" => {
                let read = self.backend.call("document.inspect", json!({"measure": true}));
                if read.is_ok() {
                    self.shared.read(self.backend.as_mut());
                }
                Some(read.map(|v| Contents::json(&v)))
            }
            "solidcraft://selection" => Some(self.backend.call("document.selection", json!({})).map(|v| Contents::json(&v))),
            "solidcraft://commands" => Some(self.backend.call("engine.commands", json!({})).map(|v| Contents::json(&v))),
            _ => crate::resources::read_template(self.backend.as_mut(), uri),
        }
    }

    fn prompts(&self) -> Vec<Value> {
        let conjure = self.options.or(self.app_options.unwrap_or_default()).conjure;
        crate::prompts::definitions(conjure)
    }

    fn get_prompt(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        crate::prompts::get(name, args)
    }

    fn complete(&mut self, reference: Reference<'_>, argument: &str, value: &str) -> Vec<String> {
        crate::resources::complete(self.backend.as_mut(), reference, argument, value)
    }

    fn resource_subscribe(&self) -> bool {
        true
    }

    fn resource_list_changed(&self) -> bool {
        true
    }

    fn tool_list_changed(&self) -> bool {
        true
    }

    fn prompt_list_changed(&self) -> bool {
        true
    }

    fn subscribe_resource(&mut self, uri: &str) -> Result<(), ResourceError> {
        // An existing subscription stays valid after its target is deleted.
        if !self.subscriptions.contains(uri) {
            self.check_resource(uri)?;
        }
        self.subscriptions.subscribe(uri)?;
        if self.backend.in_process() || !self.defer_remote_baseline {
            self.ensure_design_baseline();
        }
        Ok(())
    }

    fn unsubscribe_resource(&mut self, uri: &str) -> Result<(), ResourceError> {
        if self.subscriptions.unsubscribe(uri) {
            return Ok(());
        }
        self.check_resource(uri)
    }

    fn on_initialized(&mut self) {
        self.initialized = true;
        if self.backend.in_process() || !self.defer_remote_baseline {
            self.ensure_design_baseline();
        }
    }

    fn take_notifications(&mut self) -> Vec<Value> {
        self.pending_notifications.drain(..).collect()
    }
}

/// Tests: set while every thread `serve` asks for is to be refused.
#[cfg(all(test, not(target_arch = "wasm32")))]
type Refuse = Arc<AtomicBool>;
/// Outside tests the operating system alone refuses threads.
#[cfg(all(not(test), not(target_arch = "wasm32")))]
struct Refuse;

/// Start `work` on a thread of `scope`. An error when the operating system gives no thread (its
/// thread limit is reached), where `Scope::spawn` would panic and end the session (#26214).
#[cfg(not(target_arch = "wasm32"))]
fn start_thread<'scope, T: Send + 'scope>(
    refuse: &Refuse,
    name: &str,
    scope: &'scope std::thread::Scope<'scope, '_>,
    work: impl FnOnce() -> T + Send + 'scope,
) -> std::io::Result<std::thread::ScopedJoinHandle<'scope, T>> {
    #[cfg(test)]
    if refuse.load(Ordering::SeqCst) {
        return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "failed to spawn thread"));
    }
    #[cfg(not(test))]
    let _ = refuse;
    std::thread::Builder::new().name(name.into()).spawn_scoped(scope, work)
}

/// Spawn a detached thread with the same test-only thread-refusal hook as [`start_thread`].
#[cfg(not(target_arch = "wasm32"))]
fn spawn_thread<T: Send + 'static>(
    refuse: &Refuse,
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<T>> {
    #[cfg(test)]
    if refuse.load(Ordering::SeqCst) {
        return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "failed to spawn thread"));
    }
    #[cfg(not(test))]
    let _ = refuse;
    std::thread::Builder::new().name(name.into()).spawn(work)
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn run_stdin_reader(
    mut input: impl std::io::BufRead + Send,
    in_flight: &AtomicUsize,
    flight: &Mutex<FlightState>,
    side: &Mutex<Option<Side>>,
    shutdown: &AtomicBool,
    reader_tx: &mpsc::Sender<ServeEvent>,
    reader_out: &mpsc::Sender<Outgoing>,
    refuse: &Refuse,
) -> std::io::Result<()> {
    let _done = EventDoneGuard(reader_tx, || ServeEvent::ReaderClosed);
    std::thread::scope(|scope| {
        while let Some(incoming) = read_message(&mut input, solidcraft_engine::MAX_LINE)? {
            if shutdown.load(Ordering::SeqCst) {
                break;
            }
            if let Incoming::Line(line) = &incoming {
                if let Some(cancelled) = cancelled_notification(line) {
                    let cancel_remote = flight.lock().ok().is_some_and(|mut f| f.cancel(&cancelled.request_id));
                    if cancel_remote
                        && !shutdown.load(Ordering::SeqCst)
                        && let Some((mut remote, _, _, _)) = side_probe(side)
                    {
                        let sent = start_thread(refuse, "mcp cancel", scope, move || {
                            if !shutdown.load(Ordering::SeqCst) {
                                let _ = remote.cancel_side_channel();
                            }
                        });
                        // A cancel with no thread of its own is sent from here: it must
                        // reach the app (#26214).
                        if sent.is_err()
                            && !shutdown.load(Ordering::SeqCst)
                            && let Some((mut remote, _, _, _)) = side_probe(side)
                        {
                            let _ = remote.cancel_side_channel();
                        }
                    }
                    continue;
                }
                // A call whose arguments its tool's schema refuses is not answered here: it
                // takes its turn and gets that refusal, as it does when nothing is in
                // flight. Answered here it ran with the argument dropped.
                if in_flight.load(Ordering::SeqCst) > 0
                    && !shutdown.load(Ordering::SeqCst)
                    && let Some((id, tool_name, args)) = side_call(line)
                    && let Some((mut remote, options, scope_paths, own)) = side_probe(side)
                    && let Some(args) = crate::tools::checked_arguments(options, &tool_name, args)
                {
                    let side_out = reader_out.clone();
                    let own_args = with_own_document(&tool_name, &args, own.as_deref());
                    let work = Work::begin();
                    // A side call with no thread of its own takes its turn below, as when
                    // nothing is in flight (#26214).
                    let answered = start_thread(refuse, "mcp side call", scope, move || {
                        if shutdown.load(Ordering::SeqCst) {
                            return;
                        }
                        let args = own_args.as_ref().unwrap_or(&args);
                        let mut result = vfs::scoped(scope_paths, || call_tool_with(&mut remote, &tool_name, args, options));
                        say_own_tab_gone(&mut result, own_args.as_ref());
                        if options.structured {
                            structure(&mut result);
                        }
                        // The client may be gone; the main loop sees that on its own write.
                        let _ = side_out.send((response(id, result).to_string(), Some(work)));
                    });
                    if answered.is_ok() {
                        continue;
                    }
                }
                // No side to ask means a headless session. (`Auto` gets one once it
                // bridges to an app, but `side` is refreshed only around calls: if it
                // bridges during the call in flight, this lists this client's requests
                // only.) The session answers nothing until its call returns, but this
                // server has read that call: `running` lists it at once instead of
                // waiting behind it.
                if in_flight.load(Ordering::SeqCst) > 0
                    && side.lock().is_ok_and(|s| s.is_none())
                    && let Some((id, tool_name, _)) = side_call(line)
                    && tool_name == "running"
                {
                    let (listing, options) =
                        flight.lock().map(|f| (f.running(), f.options)).unwrap_or_else(|_| (json!({"running": []}), Options::default()));
                    let mut result = text_result(&listing, false, options);
                    if options.structured {
                        structure(&mut result);
                    }
                    // The client may be gone; the main loop sees that on its own write.
                    let _ = reader_out.send((response(id, result).to_string(), Some(Work::begin())));
                    continue;
                }
            }
            let requests = match &incoming {
                Incoming::Line(line) => requests(line),
                Incoming::Refused(_) => Vec::new(),
            };
            if let Ok(mut f) = flight.lock() {
                f.enqueue(&requests);
            }
            let ids = requests.into_iter().map(|mut r| r["id"].take()).collect();
            // At work from here, while it waits its turn, to its reply flushed. Once the process
            // has agreed to stop this doesn't return, and the message is not started.
            let work = Work::begin();
            in_flight.fetch_add(1, Ordering::SeqCst);
            if reader_tx.send(ServeEvent::Message(incoming, ids, work)).is_err() {
                break;
            }
        }
        Ok(())
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn cancel_on_broken_writer(flight: &Mutex<FlightState>, side: &Mutex<Option<Side>>, shutdown: &AtomicBool) {
    if !shutdown.load(Ordering::SeqCst)
        && flight.lock().ok().is_some_and(|mut f| f.cancel_active())
        && let Some((mut remote, _, _, _)) = side_probe(side)
    {
        let _ = remote.cancel_side_channel();
    }
}

/// SolidCraft's MCP server over a [`Backend`].
pub struct Server {
    inner: solidcraft_mcp_server::Server<Agent>,
    #[cfg(not(target_arch = "wasm32"))]
    poll_interval: Duration,
    #[cfg(not(target_arch = "wasm32"))]
    last_failed_poll: Option<Instant>,
    /// Tests: while set, every thread `serve` asks for is refused, as at the operating system's
    /// thread limit.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) refuse_threads: Arc<AtomicBool>,
}

impl Server {
    pub fn new(backend: Box<dyn Backend>) -> Self {
        let info = Info { name: "solidcraft", title: "SolidCraft", version: env!("CARGO_PKG_VERSION"), max_line: solidcraft_engine::MAX_LINE };
        let agent = Agent {
            backend,
            scope: None,
            options: Options::default(),
            app_options: None,
            listed: Options::default(),
            cancel: None,
            initialized: false,
            subscriptions: ResourceSubscriptions::new(MAX_RESOURCE_SUBSCRIPTIONS),
            last_design: None,
            own_document: None,
            own_tabs: true,
            notification_sink: None,
            pending_notifications: VecDeque::new(),
            shared: crate::shared_design::SharedDesign::default(),
            step_log: None,
            checkpoints: crate::conjure::CheckpointStore::default(),
            defer_remote_baseline: false,
            #[cfg(not(target_arch = "wasm32"))]
            remote_call_succeeded: false,
            unrestored_dry_run: None,
        };
        Self {
            inner: solidcraft_mcp_server::Server::new(info, agent),
            #[cfg(not(target_arch = "wasm32"))]
            poll_interval: DEFAULT_POLL_INTERVAL,
            #[cfg(not(target_arch = "wasm32"))]
            last_failed_poll: None,
            #[cfg(all(test, not(target_arch = "wasm32")))]
            refuse_threads: Arc::new(AtomicBool::new(false)),
        }
    }
    /// Install a thread-safe sink for server-to-client notifications (`notifications/progress`).
    pub fn with_notifier(mut self, emit: Arc<dyn Fn(Value) + Send + Sync>) -> Self {
        self.inner = self.inner.with_notifier(emit);
        self
    }
    /// Confine the files tool calls may reach to `scope` (`None`: anywhere). `solidcraft-cli mcp`
    /// sets one when started with `--allow-path` (docs/mcp.md).
    pub fn with_path_scope(mut self, scope: Option<PathScope>) -> Self {
        self.inner.tools().scope = scope;
        self
    }
    /// Shape tool output with `options` (default: as always; `solidcraft-cli mcp --compact` or
    /// `SOLIDCRAFT_MCP_COMPACT=1` turn on compact output, docs/mcp.md). The app's Preferences can
    /// turn an option on too ([`Server::options`]).
    pub fn with_options(mut self, options: Options) -> Self {
        let agent = self.inner.tools();
        agent.options = options;
        // Until something is listed, a call shapes its reply by these: one answered on the side
        // channel never asks for a definition first (#30774).
        agent.listed = options;
        self
    }
    #[cfg(test)]
    pub(crate) fn listed_options(&mut self) -> Options {
        self.inner.tools().listed
    }
    /// Log each step that gets a `delta` to `log` (`--step-log`, `crate::step_log`).
    pub fn with_step_log(mut self, log: Option<crate::StepLog>) -> Self {
        self.inner.tools().step_log = log;
        self
    }
    /// Attach a sink that receives every server-to-client JSON-RPC notification as it is emitted.
    pub fn with_notification_sink(mut self, sink: impl FnMut(Value) + 'static) -> Self {
        self.inner.tools().notification_sink = Some(Box::new(sink));
        self
    }
    /// How often [`Server::serve`] polls a bridged desktop app for external design changes while
    /// idle (default: 500 ms).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }
    /// Drain server-to-client notifications queued since the last drain.
    pub fn take_notifications(&mut self) -> Vec<Value> {
        self.inner.take_notifications()
    }
    /// Observe the backend for external design changes (e.g. user or in-app Assistant edits in a
    /// connected desktop app) and emit any resulting resource notifications. Returns the number of
    /// notifications emitted.
    pub fn poll_changes(&mut self) -> usize {
        self.inner.tools().poll_external_changes().unwrap_or(0)
    }
    /// Resource URIs currently subscribed to in this session, in sorted order.
    pub fn subscribed_resources(&mut self) -> Vec<String> {
        self.inner.tools().subscriptions.uris()
    }
    #[cfg(test)]
    pub(crate) fn set_max_subscriptions(&mut self, limit: usize) {
        self.inner.tools().subscriptions.set_limit(limit);
    }
    /// The options tools use now: the server's own, with what the app's Preferences turn on.
    pub fn options(&mut self) -> Options {
        self.inner.tools().options()
    }
    pub fn backend(&mut self) -> &mut dyn Backend {
        self.inner.tools().backend.as_mut()
    }
    pub fn is_initialized(&self) -> bool {
        self.inner.is_initialized()
    }
    /// Serve newline-delimited JSON-RPC until `input` closes (see the shared server). Requests are
    /// handled one at a time, in order, but `input` is read on a thread of its own, so a `running`
    /// call or `notifications/cancelled` that arrives while another call is still being handled
    /// (a long `batch`) is handled at once instead of waiting behind that call (#14007). Progress
    /// notifications (`notifications/progress`) and side-channel `running` replies go out over the
    /// same writer thread as normal responses so lines never interleave. Native only: it needs the
    /// stdin reader thread and the bridge to the app, which the browser build has neither of.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn serve(&mut self, input: impl std::io::BufRead + Send, output: impl std::io::Write + Send) -> std::io::Result<()> {
        let in_flight = AtomicUsize::new(0);
        let flight = Mutex::new(FlightState::new(self.inner.tools().listed));
        let side: Mutex<Option<Side>> = Mutex::new(self.side());
        let (out_tx, out_rx) = mpsc::channel::<Outgoing>();
        let (tx, rx) = mpsc::channel::<ServeEvent>();
        let notify_tx = Arc::new(Mutex::new(out_tx.clone()));
        self.inner.set_notifier(Some(Arc::new(move |msg: Value| {
            if let Ok(tx) = notify_tx.lock() {
                let _ = tx.send((msg.to_string(), None));
            }
        })));
        self.inner.tools().defer_remote_baseline = true;
        #[cfg(test)]
        let refuse: Refuse = Arc::clone(&self.refuse_threads);
        #[cfg(not(test))]
        let refuse = Refuse;
        let shutdown = AtomicBool::new(false);
        let result = std::thread::scope(|outer| {
            let writer_tx = tx.clone();
            let (writer_flight, writer_side, writer_shutdown) = (&flight, &side, &shutdown);
            // With no thread to write or read on there is no session: an error, not a panic (#26214).
            let writer = start_thread(&refuse, "mcp stdout writer", outer, move || -> std::io::Result<()> {
                let _done = EventDoneGuard(&writer_tx, || ServeEvent::WriterClosed);
                let mut output = output;
                // A reply's message stops counting as at work only once it is flushed (`_work`
                // lives to the end of each turn).
                for (line, _work) in out_rx {
                    if let Err(e) = output.write_all(line.as_bytes()).and_then(|()| output.write_all(b"\n")).and_then(|()| output.flush()) {
                        cancel_on_broken_writer(writer_flight, writer_side, writer_shutdown);
                        return Err(e);
                    }
                }
                Ok(())
            });
            let writer = match writer {
                Ok(writer) => writer,
                Err(e) => {
                    self.inner.set_notifier(None);
                    return Err(e);
                }
            };
            let read = std::thread::scope(|scope| {
                let (in_flight, flight, side, shutdown) = (&in_flight, &flight, &side, &shutdown);
                let reader_out = out_tx.clone();
                let reader_tx = tx.clone();
                let refuse = &refuse;
                let reader = start_thread(refuse, "mcp stdin reader", scope, move || {
                    run_stdin_reader(input, in_flight, flight, side, shutdown, &reader_tx, &reader_out, refuse)
                })?;
                self.run_serve_loop(&rx, &tx, &out_tx, in_flight, flight, side, shutdown);
                reader.join().unwrap_or_else(|_| Err(std::io::Error::other("the stdin reader stopped")))
            });
            self.inner.set_notifier(None);
            drop(out_tx);
            let written = writer.join().unwrap_or_else(|_| Err(std::io::Error::other("the stdout writer stopped")));
            written.and(read)
        });
        self.inner.tools().defer_remote_baseline = false;
        result
    }
    /// Like [`Server::serve`] for owned stdio handles (`solidcraft-cli mcp`): if the client closes
    /// stdout while leaving stdin open, this releases every control connection and returns at once
    /// instead of hanging forever in `stdin` (#32652).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn serve_stdio(
        &mut self,
        input: impl std::io::BufRead + Send + 'static,
        output: impl std::io::Write + Send + 'static,
    ) -> std::io::Result<()> {
        let in_flight = Arc::new(AtomicUsize::new(0));
        let flight = Arc::new(Mutex::new(FlightState::new(self.inner.tools().listed)));
        let side: Arc<Mutex<Option<Side>>> = Arc::new(Mutex::new(self.side()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let (out_tx, out_rx) = mpsc::channel::<Outgoing>();
        let (tx, rx) = mpsc::channel::<ServeEvent>();
        let notify_tx = Arc::new(Mutex::new(out_tx.clone()));
        self.inner.set_notifier(Some(Arc::new(move |msg: Value| {
            if let Ok(tx) = notify_tx.lock() {
                let _ = tx.send((msg.to_string(), None));
            }
        })));
        self.inner.tools().defer_remote_baseline = true;
        #[cfg(test)]
        let refuse: Refuse = Arc::clone(&self.refuse_threads);
        #[cfg(not(test))]
        let refuse = Refuse;
        let writer_tx = tx.clone();
        let writer_flight = Arc::clone(&flight);
        let writer_side = Arc::clone(&side);
        let writer_shutdown = Arc::clone(&shutdown);
        let writer = match spawn_thread(&refuse, "mcp stdout writer", move || -> std::io::Result<()> {
            let _done = EventDoneGuard(&writer_tx, || ServeEvent::WriterClosed);
            let mut output = output;
            // A reply's message stops counting as at work only once it is flushed (`_work` lives
            // to the end of each turn).
            for (line, _work) in out_rx {
                if let Err(e) = output.write_all(line.as_bytes()).and_then(|()| output.write_all(b"\n")).and_then(|()| output.flush()) {
                    cancel_on_broken_writer(&writer_flight, &writer_side, &writer_shutdown);
                    return Err(e);
                }
            }
            Ok(())
        }) {
            Ok(writer) => writer,
            Err(e) => {
                self.inner.set_notifier(None);
                self.inner.tools().defer_remote_baseline = false;
                return Err(e);
            }
        };
        let reader_in_flight = Arc::clone(&in_flight);
        let reader_flight = Arc::clone(&flight);
        let reader_side = Arc::clone(&side);
        let reader_shutdown = Arc::clone(&shutdown);
        let reader_tx = tx.clone();
        let reader_out = out_tx.clone();
        #[cfg(test)]
        let reader_refuse = Arc::clone(&refuse);
        #[cfg(not(test))]
        let reader_refuse = Refuse;
        let reader = match spawn_thread(&refuse, "mcp stdin reader", move || {
            run_stdin_reader(input, &reader_in_flight, &reader_flight, &reader_side, &reader_shutdown, &reader_tx, &reader_out, &reader_refuse)
        }) {
            Ok(reader) => reader,
            Err(e) => {
                self.inner.set_notifier(None);
                drop(out_tx);
                let _ = writer.join();
                self.inner.tools().defer_remote_baseline = false;
                return Err(e);
            }
        };
        let reader_closed = self.run_serve_loop(&rx, &tx, &out_tx, &in_flight, &flight, &side, &shutdown);
        self.inner.set_notifier(None);
        drop(out_tx);
        let written = writer.join().unwrap_or_else(|_| Err(std::io::Error::other("the stdout writer stopped")));
        let read = if reader_closed { reader.join().unwrap_or_else(|_| Err(std::io::Error::other("the stdin reader stopped"))) } else { Ok(()) };
        self.inner.tools().defer_remote_baseline = false;
        written.and(read)
    }
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    fn run_serve_loop(
        &mut self,
        rx: &mpsc::Receiver<ServeEvent>,
        tx: &mpsc::Sender<ServeEvent>,
        out_tx: &mpsc::Sender<Outgoing>,
        in_flight: &AtomicUsize,
        flight: &Mutex<FlightState>,
        side: &Mutex<Option<Side>>,
        shutdown: &AtomicBool,
    ) -> bool {
        let mut watch = WatchMode::Idle;
        let mut use_poll_timeout = self.sync_watch(&mut watch, tx, out_tx);
        let mut reader_closed = false;
        while let Some((incoming, ids, work)) = self.next_serve_message(rx, tx, out_tx, &mut watch, &mut use_poll_timeout, &mut reader_closed) {
            let listed = self.inner.tools().listed;
            let cancel_flag = flight.lock().ok().map(|mut f| f.start(ids, listed));
            self.inner.tools().cancel = cancel_flag;
            self.inner.tools().remote_call_succeeded = false;
            if let Ok(mut s) = side.lock() {
                *s = self.side();
            }
            let reply = match incoming {
                Incoming::Line(line) => self.inner.handle_line(&line),
                Incoming::Refused(reply) => Some(reply),
            };
            // Before the reply goes out: a read sent after it, while this call still counts
            // as in flight, acts on the tab the call turned to (#27584).
            if let Ok(mut s) = side.lock() {
                *s = self.side();
            }
            self.inner.tools().cancel = None;
            if let Ok(mut f) = flight.lock() {
                f.finish(self.inner.tools().listed);
            }
            let remote_ok = std::mem::take(&mut self.inner.tools().remote_call_succeeded);
            if remote_ok {
                self.last_failed_poll = None;
                if matches!(watch, WatchMode::Backoff { .. }) {
                    watch = WatchMode::Idle;
                }
            }
            // The message goes on counting as at work with its reply, to the writer's flush.
            let sent = match reply {
                Some(reply) => out_tx.send((reply, Some(work))).is_ok(),
                None => {
                    drop(work);
                    true
                }
            } && self.flush_notifications(out_tx);
            in_flight.fetch_sub(1, Ordering::SeqCst);
            if !sent {
                break;
            }
            use_poll_timeout = self.sync_watch(&mut watch, tx, out_tx);
        }
        shutdown.store(true, Ordering::SeqCst);
        if let Ok(mut s) = side.lock() {
            *s = None;
        }
        drop(watch);
        self.inner.tools().backend.disconnect();
        reader_closed
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn backend_target(&mut self) -> Option<String> {
        self.inner.tools().backend.side_channel().map(|r| r.addr().to_string())
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn sync_watch(&mut self, watch: &mut WatchMode, event_tx: &mpsc::Sender<ServeEvent>, out_tx: &mpsc::Sender<Outgoing>) -> bool {
        let want = {
            let agent = self.inner.tools();
            !agent.backend.in_process() && agent.notifications_active()
        };
        if !want {
            *watch = WatchMode::Idle;
            return false;
        }
        let target = self.backend_target();
        let backoff = FAILED_POLL_BACKOFF.min(self.poll_interval.saturating_mul(10));
        match watch {
            WatchMode::Subscribed { target: current, .. } if *current == target => return false,
            WatchMode::PollingFallback { target: current } if *current == target => return true,
            WatchMode::Backoff { target: current, since } if *current == target && since.elapsed() < backoff => return true,
            _ => {}
        }
        *watch = WatchMode::Idle;
        let tx = event_tx.clone();
        let outcome = self.inner.tools().backend.subscribe_changes(Box::new(move |ev| {
            let _ = tx.send(ServeEvent::ExternalChange(ev));
        }));
        match outcome {
            SubscribeOutcome::Subscribed { initial, guard } => {
                if let Some(state) = initial {
                    self.inner.tools().observe_design_state(state);
                    let _ = self.flush_notifications(out_tx);
                }
                self.last_failed_poll = None;
                *watch = WatchMode::Subscribed { target, _guard: guard };
                false
            }
            SubscribeOutcome::Unsupported => {
                // Capture an initial baseline once before fallback polling begins so the first
                // external edit emits notifications instead of silently seeding `last_design`.
                self.inner.tools().ensure_design_baseline();
                *watch = WatchMode::PollingFallback { target };
                true
            }
            SubscribeOutcome::Unavailable => {
                let now = Instant::now();
                self.last_failed_poll = Some(now);
                *watch = WatchMode::Backoff { target, since: now };
                true
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn next_serve_message(
        &mut self,
        rx: &mpsc::Receiver<ServeEvent>,
        event_tx: &mpsc::Sender<ServeEvent>,
        out_tx: &mpsc::Sender<Outgoing>,
        watch: &mut WatchMode,
        use_poll_timeout: &mut bool,
        reader_closed: &mut bool,
    ) -> Option<(Incoming, Vec<Value>, Work)> {
        loop {
            let item = if *use_poll_timeout {
                match rx.recv_timeout(self.poll_interval) {
                    Ok(ev) => ev,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        self.handle_watch_timeout(watch, event_tx, out_tx, use_poll_timeout);
                        if !self.flush_notifications(out_tx) {
                            return None;
                        }
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                }
            } else {
                match rx.recv() {
                    Ok(ev) => ev,
                    Err(mpsc::RecvError) => return None,
                }
            };
            match item {
                ServeEvent::Message(incoming, ids, work) => return Some((incoming, ids, work)),
                ServeEvent::ReaderClosed => {
                    *reader_closed = true;
                    return None;
                }
                ServeEvent::WriterClosed => return None,
                ServeEvent::ExternalChange(ev) => {
                    if !self.handle_external_change(ev, watch, out_tx, use_poll_timeout) {
                        return None;
                    }
                }
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_watch_timeout(
        &mut self,
        watch: &mut WatchMode,
        event_tx: &mpsc::Sender<ServeEvent>,
        out_tx: &mpsc::Sender<Outgoing>,
        use_poll_timeout: &mut bool,
    ) {
        let backoff = FAILED_POLL_BACKOFF.min(self.poll_interval.saturating_mul(10));
        match watch {
            WatchMode::PollingFallback { .. } => self.poll_external_in_serve(),
            WatchMode::Backoff { since, .. } if since.elapsed() >= backoff => {
                *use_poll_timeout = self.sync_watch(watch, event_tx, out_tx);
            }
            WatchMode::Backoff { .. } => {}
            WatchMode::Idle | WatchMode::Subscribed { .. } => {
                *use_poll_timeout = self.sync_watch(watch, event_tx, out_tx);
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_external_change(
        &mut self,
        ev: ChangeEvent,
        watch: &mut WatchMode,
        out_tx: &mpsc::Sender<Outgoing>,
        use_poll_timeout: &mut bool,
    ) -> bool {
        match ev {
            ChangeEvent::Changed(state) => {
                if self.inner.tools().notifications_active() {
                    self.inner.tools().observe_design_state(state);
                    return self.flush_notifications(out_tx);
                }
            }
            ChangeEvent::Resync => {
                if self.inner.tools().notifications_active() {
                    self.poll_external_in_serve();
                    return self.flush_notifications(out_tx);
                }
            }
            ChangeEvent::Closed => {
                let now = Instant::now();
                self.last_failed_poll = Some(now);
                *watch = WatchMode::Backoff { target: self.backend_target(), since: now };
                *use_poll_timeout = true;
            }
        }
        true
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn poll_external_in_serve(&mut self) {
        let backoff = FAILED_POLL_BACKOFF.min(self.poll_interval.saturating_mul(10));
        if let Some(failed_at) = self.last_failed_poll
            && failed_at.elapsed() < backoff
        {
            return;
        }
        if self.inner.tools().poll_external_changes().is_some() {
            self.last_failed_poll = None;
        } else {
            self.last_failed_poll = Some(Instant::now());
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn flush_notifications(&mut self, out_tx: &mpsc::Sender<Outgoing>) -> bool {
        for note in self.inner.take_notifications() {
            if out_tx.send((note.to_string(), None)).is_err() {
                return false;
            }
        }
        true
    }
    /// A fresh bridge to the app for answering `running` or read-only inspection apart from the
    /// call in progress, with the options, folder scope and own tab tools run with now; `None`
    /// when the backend is not bridged to an app.
    #[cfg(not(target_arch = "wasm32"))]
    fn side(&mut self) -> Option<Side> {
        let agent = self.inner.tools();
        let options = agent.listed;
        let scope = agent.scope.clone();
        let own = agent.own_document.clone();
        agent.backend.side_channel().map(|r| (r, options, scope, own))
    }
    /// One line in, at most one line out (notifications get no reply).
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        self.inner.handle_line(line)
    }
    pub fn handle(&mut self, msg: Value) -> Option<Value> {
        self.inner.handle(msg)
    }
    /// Bind a loopback-only TCP listener on `addr` and serve MCP Streamable HTTP (`POST /mcp`,
    /// `GET /mcp`, `DELETE /mcp`) until `config.shutdown` is triggered.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn serve_http(&mut self, addr: std::net::SocketAddr, config: solidcraft_mcp_server::HttpConfig) -> std::io::Result<()> {
        let config =
            if config.session_id_generator.is_none() { config.with_session_id_generator(solidcraft_control::server::new_token) } else { config };
        self.share_session();
        self.inner.serve_http(addr, config)
    }
    /// Several HTTP clients share this session (#27584): none of them has a tab of its own, so
    /// their calls act on the tab shown.
    #[cfg(not(target_arch = "wasm32"))]
    fn share_session(&mut self) {
        let agent = self.inner.tools();
        agent.own_tabs = false;
        agent.own_document = None;
    }
    /// Give every HTTP session a fresh server made on the dispatch thread. As in shared
    /// HTTP mode, use OS-generated session ids unless the caller supplied a generator.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn serve_http_sessions(
        listener: std::net::TcpListener,
        config: solidcraft_mcp_server::HttpConfig,
        idle: Duration,
        mut make: impl FnMut() -> std::io::Result<Self>,
    ) -> std::io::Result<()> {
        let config =
            if config.session_id_generator.is_none() { config.with_session_id_generator(solidcraft_control::server::new_token) } else { config };
        solidcraft_mcp_server::Server::serve_http_sessions(listener, config, idle, || make().map(|server| server.inner))
    }
    /// Serve MCP Streamable HTTP on an already-bound loopback `listener` until `config.shutdown`
    /// is triggered. Multiple local MCP clients share this warm session in strict FIFO order.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn serve_http_listener(&mut self, listener: std::net::TcpListener, config: solidcraft_mcp_server::HttpConfig) -> std::io::Result<()> {
        let config =
            if config.session_id_generator.is_none() { config.with_session_id_generator(solidcraft_control::server::new_token) } else { config };
        self.share_session();
        self.inner.serve_http_listener(listener, config)
    }
}
