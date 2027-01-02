//! MCP tool definitions and dispatch. Every tool is a thin wrapper over engine commands
//! (`engine.execute`) and the inspection / rendering control methods.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde_json::{Map, Value, json};
use solidcraft_engine::io::vfs;
use solidcraft_engine::schema::ParamCheck;
use solidcraft_engine::timing;

use solidcraft_mcp_server::{Effect, object, string, tool};

use crate::backend::{Backend, STILL_RUNNING};
use crate::options::Options;
use crate::own_steps::{self, OwnSteps};

/// Most commands in one `batch` call.
const MAX_BATCH: usize = 10_000;

/// The largest script file `batch` reads (`path`).
const MAX_SCRIPT_BYTES: usize = 32 << 20;
/// Largest image returned by `screenshot`.
const MAX_IMAGE_BYTES: usize = 32 << 20;
/// Relative tolerance on an expected volume (`expect.tol`) when the call gives none.
const EXPECT_VOLUME_TOL: f64 = 0.002;
/// Absolute tolerance on each expected bounding-box coordinate, mm.
const EXPECT_BBOX_TOL_MM: f64 = 0.05;

const VIEWS: &[&str] = &["iso", "home", "front", "back", "top", "bottom", "left", "right", "fit"];
/// What `check_parameters` can report.
const REPORTS: &[&str] = &["measure", "cylinders", "errors"];

/// The `expect` argument of `execute` and `batch`: what the design should measure once the
/// call has gone through.
fn expect_schema() -> Value {
    json!({
        "type": "object",
        "description": "Check the design after the call against the numbers you computed: {volume_mm3?, tol? (relative, default 0.002), \
                        bodies?, bbox?: {min: [x,y,z], max: [x,y,z]} (each coordinate within 0.05 mm)}. The reply gains `expectation`: \
                        {ok, measured: {volume_mm3, bodies, bbox}, expected, mismatch: [\"volume: measured X, expected Y (+Z %)\", ...]}. \
                        A mismatch is a tool error that names it first; the design is kept as built, so inspect it and fix it or carry on",
        "properties": {
            "volume_mm3": {"type": "number", "description": "Total volume of the closed bodies, mm³"},
            "tol": {"type": "number", "description": "Relative tolerance on the volume (default 0.002)"},
            "bodies": {"type": "integer", "description": "Number of bodies"},
            "bbox": {
                "type": "object",
                "description": "Bounding box of all bodies together, mm, each coordinate within 0.05 mm",
                "properties": {
                    "min": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                    "max": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                },
                "required": ["min", "max"],
                "additionalProperties": false,
            },
        },
        "additionalProperties": false,
    })
}

/// The `delta` argument of `execute` and `call_command`: what the command did, to check one step
/// before the next (`crate::step_delta`). `step_mode`: the server adds it unless told not to.
fn delta_schema(step_mode: bool) -> Value {
    let description = [
        "Add `delta`: what the command did to the design, measured before and after. {bodies: {added: [{name, closed, \
                        volume_mm3, area_mm2, faces, edges, bbox}], removed: [names], changed: [{name, and of each figure that moved its new \
                        value and change: volume_mm3 and volume_change_mm3, area_mm2 and area_change_mm2, faces and faces_change, edges and \
                        edges_change, bbox, closed}]}, total: {bodies, volume_mm3, volume_change_mm3}, valid, problems: [a body that no longer \
                        encloses a volume or can no longer be measured, a feature that fails now and did not before], warnings: [the \
                        command's warning, note or notice and the measure's notes on the bodies it touched]}. A command that keeps no undo \
                        step (a read, a view change) gets none. Costs one measure and one timeline read before and after; bodies the \
                        command did not touch keep their measure, so on a design measured at the step before only new geometry is \
                        measured (default ",
        default_word(step_mode),
        ")",
    ]
    .concat();
    json!({"type": "boolean", "description": description})
}

/// How a tool description gives the default of `delta`.
fn default_word(step_mode: bool) -> &'static str {
    if step_mode { "true: this server runs in step mode" } else { "false" }
}

/// The tools `solidcraft-cli mcp` lists by default ([`Options::core_tools`]): the command search
/// and call pair, which reach every command, and the session tools an agent uses on most calls,
/// `screenshot` among them: an agent asked for a picture of the design must see this server's own
/// tool, or it reaches for another server's. The others still answer when called by name, and `--all-tools` lists them.
pub const CORE_TOOLS: &[&str] = &[
    "find_commands",
    "call_command",
    "batch",
    "run_script",
    "inspect_design",
    "measure",
    "body_topology",
    "screenshot",
    "conjure_mode",
    "pending",
    "skill_reference",
];

/// The tools `solidcraft-cli mcp --conjure` lists by default ([`Options::conjure`]): SolidCraft's
/// command search/execution and inspection core upgraded with Conjure's visual verification,
/// milestone checkpointing, STEP opening, and round-trip STEP finalization tools.
pub const CONJURE_TOOLS: &[&str] = &[
    "find_commands",
    "call_command",
    "batch",
    "inspect_design",
    "measure",
    "body_topology",
    "screenshot",
    "capture_views",
    "cross_section",
    "compare_picture",
    "finalize_part",
    "conjure_mode",
    "pending",
    "undo",
    "redo",
    "checkpoint",
    "restore_checkpoint",
    "open",
    "skill_reference",
];

/// External-client tools for driving the desktop app's built-in per-tab Assistant.
/// Unlike CAD commands, these are not in the engine command registry (so `find_commands`
/// never discovers them); they are listed alongside [`CORE_TOOLS`] when bridged to the
/// desktop app for external MCP clients.
pub const ASSISTANT_TOOLS: &[&str] = &["assistant_list", "assistant_read", "assistant_send", "assistant_stop", "assistant_reset", "assistant_wait"];

/// Every tool, with its JSON schema, as the server has them by default. The same list serves the
/// headless and the bridged backend.
pub fn tool_definitions() -> Vec<Value> {
    tool_definitions_with(Options::default())
}

/// Every tool, with its JSON schema, for these [`Options`] (`compact` changes `inspect_design`'s
/// arguments).
pub fn tool_definitions_with(opts: Options) -> Vec<Value> {
    let mut defs = vec![
        tool(
            "version",
            "SolidCraft version",
            "The SolidCraft build answering this session: {version, commit, mode}. Connected to an app, reports that app's \
             version and source commit with mode app; otherwise reports this headless build with mode headless. \
             The commit is unknown when unavailable. Reads metadata without opening Help or returning diagnostics.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "list_commands",
            "List commands",
            "The command catalog: id, label, toolbar tab/panel, shortcut, one-line parameter docs and whether the command is \
             enabled right now. Ids are dotted and lower-case (solid.extrude, sketch.create, \
             solid.fillet, sketch.inspect, timeline.rollback). Optional case-insensitive \
             substring `filter` over id, label, tab and panel (not the parameter docs, so a command id \
             finds that command rather than every command whose docs mention it). Narrow it further with `prefix` \
             (start of the id) and `panel` (a whole panel or tab name); shrink each entry with `compact` (id and label) \
             or `fields`; page it with `limit` and `offset`, which make the reply {commands, total, offset, next_offset}. \
             With none of these the reply defaults to a compact id-only list (`[{id}, ...]`, about 37 KB); pass `compact: false` for the full catalog (about 1 MB).",
            object(
                json!({
                    "filter": string("Substring to match, e.g. \"sketch\", \"fillet\", \"pattern\""),
                    "prefix": string("Case-insensitive start of the command id, e.g. \"sketch.\""),
                    "panel": string("A whole toolbar panel or tab name, case-insensitive, e.g. \"Modify\" or \"SKETCH\""),
                    "compact": {"type": "boolean", "description": "true: only {id, label}; false: full entries even when unfiltered (unfiltered default without `compact` or `fields`: id-only list)"},
                    "fields": {
                        "type": "array",
                        "items": {"type": "string", "enum": COMMAND_FIELDS},
                        "description": "Keep only these keys of each entry; overrides `compact`",
                    },
                    "limit": {"type": "integer", "minimum": 1, "description": "At most this many commands; the reply becomes {commands, total, offset, next_offset}"},
                    "offset": {"type": "integer", "minimum": 0, "description": "Skip this many matches first (default 0); with it the reply is paged as with `limit`"},
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "describe_command",
            "Describe a command",
            "One command's parameter docs and compact input signature (pass `{\"id\": \"<command>\"}` — argument is named `id`, not `command`). \
             Set `schemas: true` for the full JSON Schemas (2020-12) of `input` and `output`.",
            object(
                json!({
                    "id": string("Command id (named `id`, not `command`), e.g. \"solid.extrude\""),
                    "schemas": {"type": "boolean", "description": "Include full raw JSON Schemas for input and output (default false: compact signature)"},
                }),
                &["id"],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "find_commands",
            "Find commands",
            "Search SolidCraft's commands (sketch, solid, surface, sheet metal, assembly joints, parameters, file, view…) by \
             words. Returns the best matches, each {id, label, input, types, doc} (or only `fields` if given): `input` is its \
             parameters as a short signature (`name?` optional, `a|b` the choices, `T[]` a list), `types` spells out each named \
             type once, and `doc` is the start of its parameter notes (`detail: true` for all of them). For one known command \
             id, use `describe_command`. Run one with call_command or as a batch step.",
            object(
                json!({
                    "query": string("Words to look for in command ids, labels and notes, e.g. \"fillet\", \"sketch circle\", \"revolute joint\""),
                    "limit": {"type": "integer", "minimum": 1, "maximum": crate::find::MAX_LIMIT, "description": "At most this many matches (default 5)"},
                    "detail": {"type": "boolean", "description": "Each match's full parameter notes (default false)"},
                    "fields": {
                        "type": "array",
                        "items": {"type": "string", "enum": crate::find::ALLOWED_FIELDS},
                        "minItems": 1,
                        "description": "Fields to keep in each match (default: all present). Allowed: id, label, planned, input, types, doc"
                    },
                }),
                &["query"],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "call_command",
            "Call a command",
            "Run any SolidCraft command by id (find_commands finds it) with JSON params, exactly as the toolbar does; never \
             opens a dialog. The params are checked against the command's schema first: a mismatch is refused, naming the \
             field, and nothing runs. Lengths are mm; numbers may be expressions (\"w / 2\", \"30 deg\"). Feature commands \
             return the feature's id and the bodies it created, changed and removed; sketch commands return the ids they \
             created, usable right away. A failure leaves the design unchanged.",
            object(
                json!({
                    "id": string("Command id, e.g. \"solid.box\""),
                    "params": {"type": "object", "description": "The command's parameters"},
                    "delta": delta_schema(opts.effective_step_mode()),
                    "wait_s": {"type": "number", "minimum": 0, "description": "Only with render.status: wait up to this many seconds \
                        (at most 300) for the render to end (the job's phase completed, cancelled or failed; with no job, an empty \
                        queue) before replying, instead of asking again and again; not in a batch step"},
                    "screenshot": {"type": "boolean", "description": "Attach an isometric model screenshot after a geometry mutation (default true in Conjure mode unless --conjure-text-only, false otherwise)"},
                    "auto_rollback": {"type": "boolean", "description": "Roll back automatically and return corrective hints if the command leaves an open solid or failing feature (default true in Conjure mode, false otherwise)"},
                }),
                &["id"],
            ),
            Effect::Files,
        ),
        tool(
            "execute",
            "Execute a command",
            "Run one command with JSON parameters, exactly as the toolbar, palette and scripts do. Never opens a dialog. \
             Examples: sketch.create {plane: \"XY\"}; sketch.line {points: [[0,0],[30,0],[0,20]], closed: true}; sketch.rectangle.two_point {p0: [0,0], p1: [40,30]}; sketch.circle.center \
             {center: [20,15], radius: 5}; sketch.dimension {entities: [curve id], value: \"width\"}; sketch.finish {}; solid.extrude \
             {distance: 20, operation: \"cut\"}; solid.fillet {edges: [[0,15,30]], radius: 3}; solid.box {length, \
             width, height}; timeline.edit {feature: \"Cylinder1\", set: {radius: 7}}; appearance.assign {bodies: [\"Body1\"], color: \"#2f353d\", opacity: 1, pbr: {metallic: 0.8, roughness: 0.35, dielectric_ior: 1.5}}. Lengths are mm; expressions may use parameters and units (\"width / 2\", \"30 deg\"). Returns \
             the command's result; failures leave the design unchanged. Sketch commands that add geometry return \
             created: {points, curves, constraints, dimensions}: the ids of what they added, stable and not reused \
             after a delete (undo rewinds the counters with the design), usable right away \
             in sketch.dimension, sketch.constraint.* and sketch.delete. Feature commands return the feature's id \
             and name, every body (bodies) and the bodies the feature created, changed and removed (created_bodies, changed_bodies, removed_bodies). \
             view.pick {rays: [{origin, dir}…]} answers, for each world ray, the body, face, exact world point, outward normal and depth where it first meets \
             the design (null where it meets nothing), headless too; all: true lists every body it meets, nearest first, and bodies: [names] picks among those bodies only. \
             Connected to the running SolidCraft app, view.pick {pixels: [[x,y]…]} answers the same \
             under pixels of a screenshot; pixels are unavailable in headless MCP, including with frame: \"model\" (read-only; docs/control-protocol.md). \
             `expect` {volume_mm3, tol, bodies, bbox} checks the design after the command (as `batch` does) and flags a mismatch.",
            object(
                json!({
                    "command": string("Command id (see list_commands)"),
                    "params": {"type": "object", "description": "The command's parameters"},
                    "verbose": {"type": "boolean", "description": "false: omit the full feature body list and sketch ids repeated outside `created`; keep created_bodies, changed_bodies and removed_bodies. When a sketch command creates more points than its new curves have ends (spline poles), `created.points` becomes `created.point_count`. A `created` list of more than 20 ids (a drawing of many curves) is left out and counted instead: `curve_count`, `constraint_count`, `dimension_count` (and `point_count`); `sketch.inspect` lists every id. An export's repeated mesh warnings become one line per kind with their count and the worst, and `warning_count` then gives how many lines there were (it is absent when no two warnings were of one kind: use the length of `warnings`). `timeline.export_script` with a `path` leaves the script out when the reply has `bytes` (the file's size); a reply without `bytes`, from an older app, keeps the script (default true)"},
                    "expect": expect_schema(),
                    "delta": delta_schema(opts.effective_step_mode()),
                    "screenshot": {"type": "boolean", "description": "Attach an isometric model screenshot after a geometry mutation (default true in Conjure mode unless --conjure-text-only, false otherwise)"},
                    "auto_rollback": {"type": "boolean", "description": "Roll back automatically and return corrective hints if the command leaves an open solid or failing feature (default true in Conjure mode, false otherwise)"},
                }),
                &["command"],
            ),
            Effect::Files,
        ),
        tool(
            "batch",
            "Run several commands",
            "Run commands in order, stopping at the first error. Each step is {command, params}: an engine command id \
             (as list_commands lists them). A step may also name one of these tools with that tool's arguments as params, \
             and runs the engine command it stands for: set_parameter (parameters.change; `value` or `expression`), \
             list_commands (engine.commands, narrowed by its arguments), describe_command (engine.describe), execute ({command, params}), \
             measure (inspect.measure), compare_picture (inspect.compare_picture, numbers only: no overlay PNG), \
             inspect_design (document.inspect), undo, redo, export, save, open, new_design, crash_reports; screenshot, \
             body_topology, batch and pending can't be steps. Before the first step runs, every step's params are checked \
             against its command's schema as call_command checks them: a mismatch refuses the batch, naming the step and \
             the field (a server run with --param-check warn runs such steps and adds param_warnings instead). On an \
             error the steps already run are undone (unless \
             rollback: false). Connected to the desktop, rollback batches refuse known commands that open or switch design tabs. \
             If the steps must run one at a time, this server must recognize every command in a rollback batch. \
             The reply names the failing step (index from 0), its error, \
             every result before it, whether the design really went back (rolled_back), the steps whose changes are in the \
             design (applied) and those never sent (not_run). With rollback_refused or restore_error the design did not go back, \
             or that is not known: inspect it before sending the batch again. Steps that all go through but leave a feature failing \
             that did not fail before the batch (a parameter change can) make an error that names it first (failing); \
             the design stays as built (a dry run is still rolled back). The usual way to build a part: sketch, draw, dimension, \
             finish, extrude, fillet… in one call. A long one (a polyline of hundreds of points) can be written to a JSON \
             file and passed as `path` instead of `commands`. Give `expect` {volume_mm3, tol, bodies, bbox} with the numbers \
             you computed beforehand: after the last step the design is measured and compared, so no separate measure call is \
             needed; a mismatch is flagged as an error naming it, and the design is kept as built (unless `dry_run: true`). \
             With `dry_run: true`, every step runs normally (so measure and inspect steps see the edits, and `expect` checks \
             the simulated result) and then all document, model and undo/redo history changes are unconditionally rolled back \
             (`dry_run: true`, `rolled_back: true`), unless someone else changed the design meanwhile (`restore_error`); commands with disk or external side effects (such as `save` and `export`), \
             application layout steps and `rollback: false` are refused before anything runs.",
            object(
                json!({
                    "commands": {
                        "type": "array",
                        "description": "Steps: [{\"command\": id, \"params\": {...}}, ...]",
                        "items": {"type": "object", "properties": {"command": {"type": "string"}, "params": {"type": "object"}}, "required": ["command"]},
                    },
                    "path": string("Instead of `commands`: a JSON file holding the steps, an array or {\"commands\": [...]} (as \
                     `solidcraft-cli run` takes and `solidcraft-cli script` writes), read by this server within the folders the \
                     agent may use; the steps run as if they had been sent here"),
                    "rollback": {"type": "boolean", "description": "Undo completed steps when one fails (default true)"},
                    "dry_run": {"type": "boolean", "description": "Run all steps normally (including measure/inspect and `expect`), then unconditionally roll back all document, model and undo/redo history changes so the session is unchanged (`dry_run: true`, `rolled_back: true`), unless someone else changed the design meanwhile (`restore_error`). Refuses disk-writing/external steps such as save and export, layout steps and `rollback: false` before anything runs (default false)"},
                    "report": {"type": "boolean", "description": "Add `report` to the reply: what the batch changed, measured before and after (also with `dry_run: true`, where it is built before the rollback): `bodies` {added, removed, renamed, changed: per body the volume, mass, centre of mass, bounding box, area and face count that moved by more than a relative 1e-9 (an absolute 1e-9 floor), with `turned_or_mirrored: true` when volume, area and face count are unchanged and the inertia tensor's invariants are kept but the tensor or the centre of mass seen from the box's middle changed: second moments cannot tell a mirror from a turn, and a body symmetric under it is not caught; material moved inside a body is not flagged}, `features` and `joints` {`newly_in_error` (conflicts and errors, with their reasons), `no_longer_in_error`, `reason_changed`}, `changed` and `unavailable` (what could not be read). A name made by another feature is a removed and an added body. Costs one measure and one `component.properties` of every body before and one after (the second is skipped when the design's revision did not move). Without it the reply is as before (default false)"},
                    "coalesce_parameters": {"type": "boolean", "description": "Set each run of consecutive plain parameter edits (parameters.change or set_parameter with a name and a value, or changes) together, rebuilding the design once for the run instead of once per edit; a run that is refused goes step by step, naming the refused step. Other steps still see the design up to date. Each step keeps its own result; the run is one undo step (default false)"},
                    "coalesce_edits": {"type": "boolean", "description": "Defer design rebuilds across consecutive edits on the strict positive list (parameters.change / set_parameter, timeline.edit, timeline.delete) so a mixed run rebuilds fewer times: before a timeline.delete, at a parameter change that has a sketch or a copy to settle, before the next step that reads the model and at the end; if a combined run fails, replay it step by step so the reply names the failing step with the same error and state. Disabled when `delta: true` (default false)"},
                    "timings": {"type": "boolean", "description": "Add `timings`: [{index, command, ms}] for every step run (the failing one included) and `total_ms` (default false). With `delta`, each row also has `delta_ms`, the time the step's delta took"},
                    "delta": {"type": "boolean", "description": format!("Add `delta` to the result of every step that keeps an undo step: what that step did, as `execute`'s `delta` gives it, measured against the step before (step N's after is step N+1's before, so each step costs one read of the design). A step that opens or switches to another design gets none. A run of parameter edits that `coalesce_parameters` sets together gets one delta, on its last step. Bridged, the steps then go one by one, not as one request; a batch with application layout steps and a rollback runs as one request and gets no per-step delta (`delta_note` says so) (default {})", default_word(opts.effective_step_mode()))},
                    "profile": {"type": "boolean", "description": "Like timings, and each step's `profile`: {boolean_ms, tessellate_ms, other_ms}, its time in kernel booleans, in tessellation and the rest (default false)"},
                    "verbose": {"type": "boolean", "description": "false: a compact reply. Feature steps leave out the full body list (created_bodies, changed_bodies and removed_bodies stay), sketch steps the ids they repeat outside `created`, and `created.points` becomes `created.point_count` when there are more points than the new curves have ends; a `created` list of more than 20 ids is left out and counted instead (`curve_count` and the like); `sketch.inspect` lists every id. An export's repeated mesh warnings become one line per kind with their count and the worst, and `warning_count` then gives how many lines there were (it is absent when no two warnings were of one kind: use the length of `warnings`). `timeline.export_script` with a `path` leaves the script out when the reply has `bytes` (the file's size); a reply without `bytes`, from an older app, keeps the script (default true)"},
                    "expect": expect_schema(),
                    "screenshot": {"type": "boolean", "description": "Attach an isometric model screenshot after the batch (default true in Conjure mode unless --conjure-text-only, false otherwise)"},
                    "auto_rollback": {"type": "boolean", "description": "In Conjure mode, roll back the batch automatically if it leaves newly failing features or an open solid (default true in Conjure mode, false otherwise)"},
                }),
                &[],
            ),
            Effect::Files,
        ),
        tool(
            "run_script",
            "Run a TypeScript script",
            crate::code_mode::RUN_SCRIPT_DESCRIPTION,
            object(
                json!({
                    "source": string("The TypeScript program"),
                    "dry_run": {"type": "boolean", "description": "Measure every step, then put the design back unless someone else changed it meanwhile (rollback_refused); no files written (default false)"},
                    "rollback": {"type": "boolean", "description": "Go back to the start when the script fails (default true)"},
                    "rollback_on_read_error": {"type": "boolean", "description": "Roll back prior edits when a pure read-only step fails (default true; pass false to keep valid edits after a trailing inspect.* error)"},
                    "steps": {"type": "boolean", "description": "List every step (default true); false lists only steps with a problem or warning; all are still checked, unless `deltas` is false"},
                    "deltas": {"type": "boolean", "description": "A delta per step (default true)"},
                    "allow_invalid": {"type": "boolean", "description": "Carry on past a step that leaves the design invalid (default false)"},
                    "report": {"type": "boolean", "description": "Add batch's `report` of what changed (default false)"},
                    "timeout_ms": {"type": "integer", "minimum": 1, "maximum": 600000, "description": "Stop the script after this many milliseconds, the time in its commands included; a command that is running then finishes first (default 120000)"},
                }),
                &["source"],
            ),
            Effect::Files,
        ),
        inspect_design_tool(opts),
        tool(
            "measure",
            "Measure bodies",
            "Volume (mm³), surface area (mm²), centre of mass, bounding box and face/edge/vertex counts of one body or all \
             bodies, with totals. With `items` (one or two selections, as `execute` takes them: faces, edges, vertices, \
             sketch curves, profiles): one item's length, area or position, a circle's, arc's or cylinder's `diameter` and \
             `radius` (with `circumference`, or an arc's `arc_length` and `angle_deg`), a slot's `slot` sizes; two items' \
             `min` and `max` distance and, where one is round, `center_distance` (centre to centre, or from its axis). \
             `summary: true` keeps one short object per body (name, volume_mm3, bbox, faces, closed) and the total volume: \
             enough to check a stage against the numbers you computed, at a fraction of the size.",
            object(
                json!({
                    "body": string("Body name (default: all bodies)"),
                    "names_only": {"type": "boolean", "description": "Only each body's name (assembly occurrences included) and its definition's, without measuring (default false)"},
                    "count_only": {"type": "boolean"},
                    "limit": {"type": "integer"},
                    "offset": {"type": "integer"},
                    "items": {"type": "array", "items": {"type": "object"}, "description": "One or two selections to measure instead of bodies, e.g. {\"type\": \"face\", \"body\": \"Body1\", \"index\": 3, \"point\": [x,y,z]}; or 3 to 64 round edges or hole faces with parallel axes, for the spacing along a row or round a bolt circle (gaps, span, pitch, pitch-circle diameter)"},
                    "summary": {"type": "boolean", "description": "Per body only name, volume_mm3, bbox {min, max}, faces and closed, plus total.volume_mm3 and total.bbox (default false: the full reply)"},
                    "within": {"type": "object", "properties": {
                        "min": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                        "max": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}
                    }, "required": ["min", "max"], "additionalProperties": false, "description": "Filter bodies by their world-coordinate bounding box (mm)"},
                    "mode": {"type": "string", "enum": ["intersects", "inside"], "description": "With within: include boxes that touch or overlap (intersects, default), or only boxes fully inside"},
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "body_topology",
            "List edges and faces",
            "The edges (index, midpoint, length, endpoints) and faces (index, name, area, centroid, plane normal, a `point` that lies \
             on the face, and for a cylindrical face its `cylinder`: origin, axis, radius; `surface_type`: plane, cylinder, cone, \
             sphere, torus, spline or other; for a cone, sphere or torus face its `cone` {apex, axis, half_angle_deg}, `sphere` \
             {center, radius} or `torus` {center, axis, major, minor}) of a body. Use an edge midpoint as the \
             [x,y,z] point that picks the edge for fillet and chamfer; a face's point or its name picks the face for the face commands. \
             `faces: \"cylinders\"` lists only the cylindrical faces, as `cylinders`, with the halves the kernel splits one cylinder \
             into merged: {radius, origin, axis, extent, names}, `extent` the [min, max] distance along `axis` from `origin` that \
             the cylinder spans, and no edges. That is enough to check where every hole and boss is, at a fraction of the size.",
            object(
                json!({
                    "body": string("Body name, e.g. \"Body1\""),
                    "faces": {"type": "string", "enum": ["all", "cylinders"], "description": "\"all\" (default): every edge and face. \"cylinders\": only the cylindrical faces, merged, with their extent along the axis, and no edges"},
                    "face_normal": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Only planar faces with this outward normal [x,y,z]; omit edges unless requested"},
                    "edges": {"type": "object", "properties": {
                        "min_length": {"type": "number", "minimum": 0},
                        "max_length": {"type": "number", "minimum": 0}
                    }, "additionalProperties": false, "minProperties": 1, "description": "Edge length range in mm, inclusive; omit faces unless requested"},
                }),
                &["body"],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "set_parameter",
            "Set a parameter",
            "Create or change a user parameter (a feature's field such as Cylinder1.diameter is not a parameter: \
             to edit an existing feature's field in the timeline, use execute/call_command with `timeline.edit` `{\"feature\": ..., \"set\": {...}}` after `timeline.inspect`) and re-evaluate the timeline. `value` is a number (mm) or an expression \
             (\"40 mm\", \"width * 2\", \"30 deg\"); `expression` is the same thing under the name the parameters.change command \
             uses. Give one of the two (both only when they agree). Returns the new value, the features recomputed (`recomputed`), the \
             features whose earlier result for the same inputs was reused instead (`restored`, e.g. after setting a value back), any \
             features that now fail, and the features whose warning the change gave, changed or ended (`warnings`: [{feature, \
             warning}], the warning now, null when it ended), and each sketch whose corners of lines the change turned the other way \
             (`sketch_notes`: check that it is intended).",
            object(
                json!({
                    "name": string("Parameter name"),
                    "value": {"anyOf": [{"type": "number"}, {"type": "string"}], "description": "Number or expression (or give it as `expression`)"},
                    "expression": {"anyOf": [{"type": "number"}, {"type": "string"}], "description": "Same as `value` (the parameters.change name); give one of the two"},
                    "unit": string("mm, deg or \"\" (unitless); default from the expression"),
                    "comment": string("Comment shown in the parameters table"),
                    "screenshot": {"type": "boolean", "description": "Attach an isometric model screenshot after the change (default true in Conjure mode unless --conjure-text-only, false otherwise)"},
                    "auto_rollback": {"type": "boolean", "description": "Roll back automatically if the parameter change causes a feature to fail or opens a solid (default true in Conjure mode, false otherwise)"},
                }),
                &["name"],
            ),
            Effect::Edits,
        ),
        tool(
            "check_parameters",
            "Try parameter values",
            "Try parameter values without keeping them: set every parameter in `set` with one rebuild, report what `report` \
             asks for, and put the design back exactly as it was (undo history included). `measure`: volume, bbox, bodies and \
             faces per body as the measure tool reports them; `errors`: the features that fail or warn and the parameters that \
             don't evaluate; `cylinders`: every cylindrical face as {body, radius, origin, axis, faces, name}, the halves the \
             kernel splits one cylinder into merged (origin is the axis point closest to the world origin). The reply ends with \
             `restored: true`; if the design could not be put back, also because someone else changed it meanwhile, the call is \
             an error with `restored: false`: the tried values may still be in the design, and `previous` has the expressions from before. An \
             unknown parameter name is an error and nothing changes. Replaces the loop set_parameter, measure, body_topology, \
             set_parameter back. On a large design keep the reply small with `bodies` (only those bodies are measured and \
             their cylinders listed) and `summary: true` (measure as the measure tool's summary).",
            object(
                json!({
                    "set": {
                        "type": "object",
                        "description": "Values to try, by parameter name: a number (mm) or an expression (\"140 mm\", \"wall * 2\"), as set_parameter's `value`",
                        "additionalProperties": {"anyOf": [{"type": "number"}, {"type": "string"}]},
                    },
                    "report": {
                        "type": "array",
                        "items": {"type": "string", "enum": REPORTS},
                        "description": "What to report: measure, cylinders, errors (default all three)",
                    },
                    "bodies": {"type": "array", "items": {"type": "string"}, "description": "Only these bodies, by name, for measure and cylinders (default: all)"},
                    "summary": {"type": "boolean", "description": "measure as the measure tool's `summary: true`: per body only name, volume_mm3, bbox {min, max}, faces and closed, and total.volume_mm3 (default false: the full reply)"},
                }),
                &["set"],
            ),
            Effect::Edits,
        ),
        tool(
            "screenshot",
            "Look at the design",
            "A picture of the SolidCraft design: renders it and returns the PNG in the reply as an image, to look at or show \
             the user. Call it with no arguments whenever an image, render, preview or screenshot of the part is wanted; it needs \
             no window. Headless: the whole model fitted to a 960 x 600 picture from the iso view, drawn on a GPU \
             with the viewport's pipelines (a software GPU driver where there is no GPU), or by the CPU rasterizer, without \
             analysis colours, where no GPU driver can draw it or SOLIDCRAFT_GPU=cpu. \
             Connected to the app: a screenshot of the window (source \"window\", the default) or a render of the model \
             with the app's camera (source \"model\"). Both show an active section (inspect.section) with its cut face \
             capped. A model render's reply names what drew it in `renderer` (`gpu`, `gpu-software` or `cpu`, with a \
             `warning` for `cpu`). `view` first turns the camera to a standard view or a saved named view (view.save), \
             `camera` to any camera (as view.apply). \
             `grid: false` and `axes: false` leave the ground grid (on Z 0) and the origin's axes out of a model render. \
             `threads: true` draws the marks of cosmetic threads in a headless render; connected to the app, a model render draws \
             them unless `threads` is false. \
             `labels: \"bodies\"` adds names or numbered callouts to a model render and reports the labelled, unlabelled and hidden bodies. \
             A model render shows the bodies the design shows, as browser.visibility and browser.opacity set them; \
             `isolate`, `hide` and `opacity` change that for this one picture only (the design, what it shows and its undo history stay as they are): \
             to look at parts inside others, hide the outer bodies or fade them with `opacity`. \
             A body whose appearance is see-through (appearance.assign with an `opacity` below 1) is drawn see-through, \
             so what is inside it shows: that is how to look at the body a cut would remove inside the material it meets.",
            object(
                json!({
                    "view": string(
                        "Standard view (iso, home, front, back, top, bottom, left, right, fit) or the name of a saved named view (default: keep the current one; headless starts at iso)"
                    ),
                    "camera": screenshot_camera_schema(),
                    "fit": {"type": "boolean", "description": "true: frame the whole model, or with `isolate` or `hide` the bodies this picture shows, keeping the direction (after `camera`, a saved view or home; as view \"fit\"). A standard view already frames it, and a headless render starts framed"},
                    "path": string("Also keep the PNG at this path"),
                    "width": {"type": "integer", "description": "Render width in pixels (model renders; default 960)"},
                    "height": {"type": "integer", "description": "Render height in pixels (model renders; default 600)"},
                    "source": {"type": "string", "enum": ["window", "model"], "description": "window = app screenshot, model = model render"},
                    "grid": {"type": "boolean", "description": "false: leave the ground grid out of the render. It lies on Z 0 and cuts through a part that straddles it. Model renders only: default true, or as the app shows it when connected; with `grid` or `axes` a connected screenshot is a model render, and source \"window\" is an error"},
                    "axes": {"type": "boolean", "description": "false: leave the origin's three axes out of the render (see `grid`). Axes hidden with browser.visibility stay hidden"},
                    "threads": {"type": "boolean", "description": "Draw the marks of cosmetic threads. Model renders only: default false headless, true when connected (as the app draws them); with `threads` a connected screenshot is a model render, and source \"window\" is an error"},
                    "labels": {"type": "string", "enum": ["bodies"], "description": "Label visible bodies or placed parts. Implies source \"model\"; source \"window\" is an error"},
                    "transparent": {"type": "boolean", "description": "true: no background, clear pixels around the model (as `solidcraft-cli snapshot --transparent`). Implies source \"model\"; source \"window\" and `labels` are errors"},
                    "isolate": {"type": "array", "description": "This picture only: show just these, as browser.visibility with isolate: true: body names, or occurrence paths ([ids]), not both. Implies source \"model\"", "items": {}},
                    "hide": {"type": "array", "description": "This picture only: leave these out, as browser.visibility with visible: false: body (or other Browser item) names and occurrence paths ([ids]). Applied after `isolate`. Implies source \"model\"", "items": {}},
                    "opacity": {"type": "array", "description": "This picture only: draw these see-through, each entry as browser.opacity's parameters, e.g. [{percent: 25, bodies: [\"Shell\"]}] (paths: [[ids]] for placements; 0 leaves them out). Implies source \"model\"", "items": {"type": "object"}},
                }),
                &[],
            ),
            Effect::Files,
        ),
        tool(
            "capture_views",
            "Capture multiple standard views",
            "Capture the model from multiple standard orthographic and isometric views in one call (default: top, front, right, iso). \
             Returns a JSON summary followed by labelled PNG image blocks (`--- top ---`, `--- front ---`, ...) rendered directly \
             from the model (headless or bridged), then restores isometric framing. Use this to compare every orthographic view \
             against an engineering drawing or verify an edit from all sides.",
            object(
                json!({
                    "views": {
                        "type": "array",
                        "items": {"type": "string", "enum": ["iso", "home", "front", "back", "top", "bottom", "left", "right"]},
                        "description": "Ordered list of standard views to capture (default: [\"top\", \"front\", \"right\", \"iso\"])",
                    },
                    "width": {"type": "integer", "minimum": 16, "maximum": 4096, "description": "Render width in pixels per view (default 640)"},
                    "height": {"type": "integer", "minimum": 16, "maximum": 4096, "description": "Render height in pixels per view (default 400)"},
                    "grid": {"type": "boolean", "description": "Include the ground grid (default false)"},
                    "axes": {"type": "boolean", "description": "Include the origin axes for XYZ orientation (default true)"},
                    "labels": {
                        "type": "string",
                        "enum": ["bodies"],
                        "description": "Optional body callouts: \"bodies\" draws each shown body's name on every captured view and lists labelled, unlabelled and hidden bodies in each view's summary entry",
                    },
                    "isolate": {
                        "type": "array",
                        "description": "Show only these items across all captured views (as browser.visibility with isolate: true): body names, or occurrence paths ([ids]), not both",
                        "items": {},
                    },
                    "hide": {
                        "type": "array",
                        "description": "Hide these items across all captured views (as browser.visibility with visible: false): body (or other Browser item) names and occurrence paths ([ids]). Applied after `isolate`",
                        "items": {},
                    },
                    "opacity": {
                        "type": "array",
                        "description": "Draw these items see-through across all captured views, each entry as browser.opacity's parameters, e.g. [{percent: 25, bodies: [\"Shell\"]}] (paths: [[ids]] for placements; 0 hides them)",
                        "items": {"type": "object"},
                    },
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "cross_section",
            "Inspect a cross-section view",
            "Non-destructively slice the model on a plane, render a cut-open hatched screenshot looking perpendicular to the cut plane, \
             report which bodies the plane intersects vs misses (with signed distance ranges in mm), and restore the prior section state \
             and undo history cleanly. Use this wherever a drawing shows hidden lines, internal bores, stepped holes, pockets, or walls.",
            object(
                json!({
                    "plane": {
                        "anyOf": [
                            {"type": "string"},
                            {
                                "type": "object",
                                "properties": {
                                    "origin": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                                    "normal": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                                },
                                "required": ["normal"],
                            },
                        ],
                        "description": "Section plane: \"XY\", \"XZ\", \"YZ\", a construction plane name/id, or {\"origin\": [x,y,z], \"normal\": [x,y,z]}",
                    },
                    "at": {"anyOf": [{"type": "number"}, {"type": "string"}], "description": "World coordinate on the named plane's axis (XY: Z, XZ: Y, YZ: X; default 0)"},
                    "offset": {"anyOf": [{"type": "number"}, {"type": "string"}], "description": "Distance against the plane normal instead of `at`"},
                    "flip": {"type": "boolean", "description": "Hide the opposite half of the part (default false)"},
                    "slice": {"anyOf": [{"type": "number"}, {"type": "string"}], "description": "Optional slab thickness >= 0 to keep centred on the plane"},
                    "hatch": {"type": "boolean", "description": "Hatch the cut solid faces (default true)"},
                    "view": {"type": "string", "enum": ["iso", "home", "front", "back", "top", "bottom", "left", "right"], "description": "Camera view (default: perpendicular to the cut plane)"},
                    "width": {"type": "integer", "minimum": 16, "maximum": 4096, "description": "Render width in pixels (default 800)"},
                    "height": {"type": "integer", "minimum": 16, "maximum": 4096, "description": "Render height in pixels (default 600)"},
                    "grid": {"type": "boolean", "description": "Include the ground grid (default false)"},
                    "axes": {"type": "boolean", "description": "Include the origin axes (default true)"},
                }),
                &["plane"],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "compare_picture",
            "Compare with a reference picture",
            "Compare the model's outline with the part in a reference picture — a concept render, a product photo, one view off a design board. \
             The model's outline is `inspect.silhouette` from `view` (default front), `camera` and `bodies`; the picture's part is found by growing \
             the background in from the border, so a backdrop's gradual shading stays background. The compare is outline only: holes are not \
             compared — both the picture's and the model's holes are filled. `reference` is a PNG or JPEG inside the server's \
             folders. `crop_px` / `crop_fraction` take one view off a board: [x, y, w, h] in pixels or as fractions 0..1 of the picture; \
             `part_fills_crop: true` says the crop box is the part itself, for a crop that tightly frames it. `fit` names \
             the dimension the scale comes from (\"width\", \"height\", \"both\"; default \"width\") — one uniform scale, never stretched per axis; \
             \"both\" scales by width and reports `aspect_mismatch` when the shapes differ. Returns as text the overlap (0..1) and the model's top, \
             bottom, left and right edges against the picture's in mm at nine stations (positive where the model reaches past the picture), and as \
             an image the overlay PNG: model red, picture blue.",
            object(
                json!({
                    "reference": string("PNG or JPEG to match, inside the server's folders"),
                    "view": string("Standard view (front, top, right, iso, ...) the picture is seen from (default front)"),
                    "camera": {"type": "object", "description": "Look from this camera instead: {target: [x,y,z], yaw, pitch, distance, fov?} (radians, mm; as view.apply). A photo taken in perspective gets an fov"},
                    "bodies": {"type": "array", "items": {"type": "string"}, "description": "Body names to outline (default: the visible bodies)"},
                    "crop_px": {"type": "array", "items": {"type": "number"}, "description": "[x, y, w, h] in pixels"},
                    "crop_fraction": {"type": "array", "items": {"type": "number"}, "description": "[x, y, w, h] as fractions 0..1 of the picture"},
                    "part_fills_crop": {"type": "boolean", "description": "true: the crop box is the part itself and no background search runs, for a crop that tightly frames it (default false)"},
                    "fit": {"type": "string", "enum": ["width", "height", "both"], "description": "The dimension the one uniform scale comes from (default width); both scales by width and reports aspect_mismatch"},
                    "rows": {"type": "integer", "description": "The model outline's height in pixels (default 240)"},
                }),
                &["reference"],
            ),
            Effect::Files,
        ),
        tool(
            "export",
            "Export",
            "Export bodies to STEP (.step/.stp), IGES (.iges/.igs), 3MF (.3mf), binary STL (.stl), ASCII STL (format stla), OBJ or GLB (.glb: binary glTF \
             in metres with Y up, with each body's colours, metallic, roughness and opacity, render-setup Glass as glTF transmission, and each \
             occurrence a named node holding its part's bodies) or OpenUSD (.usda text, .usdc or .usd binary, .usdz package: in metres \
             with Z up, or meshes only with Y up with purpose distribution, as a .usdz for an iPhone needs; each body, named, as its exact B-rep and its mesh, with its looks' colour, opacity, metallic and roughness, \
             and the assembly as prims named after the occurrences, a part placed twice written once) or Rhino (.3dm, Rhino 8: \
             each body where the design shows it, as its exact shape, named and in its colour, when every face is planar and every \
             edge straight, else as its mesh, without its name or colour; warnings say what the file left out; FreeCAD .FCStd cannot be written yet). \
             The format comes from the extension unless given; for OpenUSD the path's extension picks text, binary or package, and a \
             format naming another encoding is refused. URDF (.urdf) exports the whole assembly for robot simulators: a link per \
             component placement with mass and inertia, joints from the assembly's joints, and STL meshes in metres written \
             next to it, or where mesh_prefix points with place_meshes (docs/urdf.md); RViz needs mesh_prefix such as package://robot/meshes/. SDF (.sdf) writes a Gazebo \
             model folder at the path (a .sdf ending dropped): model.config, model.sdf, meshes/ with an STL per body and an OBJ quad \
             per decal, and textures/ with each decal's image, its visual's albedo map (docs/sdf.md). MJCF (format mjcf, any path such as robot.xml) exports the whole \
             assembly as a MuJoCo model at its current joint values: a body per component placement with mass and inertia, a \
             joint per joint value (ball joints as one), loops and motion links as equality constraints, and STL meshes written next to it \
             (docs/mjcf.md). With expand_linked, pose or kinematics a robot export's reply also carries report: the joints expanded from \
             linked designs, the joints left out with their reasons, and the components held as one welded block.",
            object(
                json!({
                    "path": string("Output file"),
                    "format": {"type": "string", "enum": ["step", "stp", "iges", "igs", "3mf", "3mf-tagged", "stl", "stla", "obj", "osd", "glb", "usd", "usda", "usdc", "usdz", "3dm", "urdf", "mjcf", "sdf", "scad"]},
                    "bodies": {"type": "array", "items": {"type": "string"}, "description": "Body names (default: all; not with urdf or mjcf)"},
                    "writer": {"type": "string", "enum": ["solidcraft", "cadmpeg"], "description": "STEP and IGES only: SolidCraft's own writer (default), or cadmpeg's, which writes STEP AP242 with the components and colours but no solid names, and IGES 5.3 with each body where the design shows it; refused for other formats"},
                    "quality": {"type": "string", "enum": ["standard", "fine", "finest"], "description": "stl, stla, obj, osd, 3mf, glb, usd, 3dm, urdf and sdf: how closely the mesh follows curved faces, a chord tolerance of 2e-4, 5e-5 or 1e-5 of each body's size (default standard)"},
                    "chord": {"type": "number", "minimum": 0.001, "maximum": 1000, "description": "Instead of quality, for the same formats: one chord tolerance for every body, in mm; coarser gives fewer triangles (a simulator's limit on triangles per mesh file). Refused with quality"},
                    "lay_on_print_faces": {"type": "boolean", "description": "stl, stla and 3mf: write each body that has a print face (body.print_face) laid on it, as a slicer export lays it; the reply's print_faces names the bodies laid (default false: as they lie in the design)"},
                    "side_by_side": {"type": "boolean", "description": "stl, stla and 3mf: lay the parts out beside each other in rows, 5 mm apart, each on Z = 0 and on its print face if it has one, so none lies over another; the design is not changed; the reply's side_by_side gives how many parts and the size of the whole in mm (default false: where they lie in the design)"},
                    "mesh_prefix": string("urdf: put before each mesh file name (default: none, so relative to the .urdf)"),
                    "place_meshes": {"type": "boolean", "description": "urdf: write the meshes where mesh_prefix points, making its folder (default false: next to the .urdf)"},
                    "effort": {"type": "number", "description": "urdf: effort limit for joints with none saved, N or N m (default 1000)"},
                    "velocity": {"type": "number", "description": "urdf: velocity limit for joints with none saved, m/s or rad/s (default 10)"},
                    "face_ids": {"type": "boolean", "description": "glb: true gives every vertex the number of the B-rep face it is on, as the attribute _FACE_ID (0-based, as 3mf-tagged numbers them); refused for other formats (default false)"},
                    "hierarchy": {"type": "boolean", "description": "glb: false writes every body flat under the root in world coordinates, as SolidCraft 0.40 did (default true: a named node per occurrence)"},
                    "instance_suffix": {"type": "boolean", "description": "step: false omits the :1, :2 occurrence index suffix on exported STEP assembly occurrence names to preserve clean base names (default true: keep :n suffixes)"},
                    "sketch_curves": {"anyOf": [{"type": "boolean"}, {"type": "string"}, {"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]}}], "description": "step and iges, SolidCraft's own writer: also write the curves of sketches, each sketch one named set at its place in the assembly: true for every sketch the view shows, or one sketch by name or a list of them by name or id, shown or not (default false). A design with no bodies then exports too"},
                    "sketch_curves_only": {"type": "boolean", "description": "With sketch_curves: write the curves alone, without a body; refused with bodies (default false)"},
                    "images": {"type": "boolean", "description": "urdf and usd: also write each picture shown on the model as a textured visual; usd writes it only in a .usdz package (default false)"},
                    "physics": {"type": "boolean", "description": "usd: also write the joints, grounded parts and each component's mass as OpenUSD physics, for a simulator (default false)"},
                    "render_setup": string("usd: the saved render setup whose image textures a .usdz package holds (default: none)"),
                    "purpose": {"type": "string", "enum": ["interchange", "distribution"], "description": "usd: what the file is for: interchange (exact shapes beside meshes, for CAD) or distribution (meshes only with the pictures shown on the model, a grey material on each body with no colour and Y up, for viewers such as AR Quick Look on an iPhone, and game engines; Z up with physics); exact_brep and images override it (default interchange)"},
                    "exact_brep": {"type": "boolean", "description": "usd: write each body's exact shape beside its mesh (default: true for interchange, false for distribution)"},
                    "base_frame": string("usd physics: a joint origin on a part placed in the design itself; that part's link is written about the origin's point, its axes kept (default: the part's own frame)"),
                    "self_collision": {"type": "boolean", "description": "usd physics: whether an articulation's links collide with each other (default: not written, the simulator decides)"},
                    "read_back": {"type": "boolean", "description": "usd physics: read the written file again and say in joint_settings which joint values it holds (default false)"},
                    "floating_base": {"type": "boolean", "description": "usd physics: leave grounded parts free, not fixed to the world; the articulation stays rooted there (default false)"},
                    "physics_scene": {"type": "boolean", "description": "usd physics: write a physics scene (default true)"},
                    "couplings": {"type": "string", "enum": ["joints", "mimic"], "description": "usd physics: motion links as PhysX gear and rack-and-pinion joints beside the articulation (joints, the default) or as mimic constraints on the driven joints, which Newton and Isaac Sim read (mimic)"},
                    "follower_margin": {"type": "number", "minimum": 0, "maximum": 360, "description": "usd physics with couplings: mimic: how far past its driver's range a driven joint without limits may move, degrees (mm for a slider) (default 0)"},
                    "link_names": {"type": "string", "enum": ["occurrence", "component"], "description": "usd: name each part placed once after its component (component) or as the design names the placement (occurrence, the default)"},
                    "tendons": {"anyOf": [{"type": "boolean"}, {"type": "array", "minItems": 1, "items": {"type": "string", "minLength": 1}}], "description": "mjcf: the cable routes written as spatial tendons through a site at each anchor: true for every route, or a list of route names (default: none)"},
                    "mimic": {"type": "boolean", "description": "urdf: write <mimic> for motion links (default false)"},
                    "name": string("sdf: the model's name (default: the folder's name); usd: the root prim's name (default: the design's name)"),
                    "static": {"type": "boolean", "description": "sdf: scenery Gazebo never moves (default true; false with kinematics); false gives it the bodies' mass"},
                    "gravity": {"type": "boolean", "description": "sdf: false writes <gravity>false</gravity> on every link, so Gazebo does not pull them down (default true)"},
                    "mesh_uris": {"type": "string", "enum": ["relative", "model", "file", "both"], "description": "sdf: how model.sdf names its meshes and images: relative to model.sdf (default), model://<folder>/<file> for Gazebo, file:// and the model folder's full path for RViz, or both (model.sdf with model://, model_file_uris.sdf with file://)"},
                    "model_uris": {"type": "boolean", "description": "sdf, older: true is mesh_uris: model, false relative; refused when it disagrees with mesh_uris"},
                    "simple_collisions": {"type": "boolean", "description": "sdf with kinematics: each closed body whose collision shape is Automatic collides as the box, cylinder or sphere that fits it best (default false: as its mesh)"},
                    "expand_linked": {"type": "boolean", "description": "urdf, mjcf and sdf: read the designs linked components name and put their links, joints, motion links, joint dynamics and mass overrides in the robot, each element named behind its placement path, instead of one welded block each (default false; a design that cannot be read stays welded, its reason in the reply's report; sdf: implies kinematics)"},
                    "pose": {"type": "string", "enum": ["current", "reference"], "description": "urdf, mjcf and sdf: the joint values the file is written at: current (default) or reference, every joint at its zero moved into its limits (a urdf has no starting pose: both give the same file)"},
                    "kinematics": {"type": "boolean", "description": "sdf: write every link and joint of the assembly with limits and dynamics instead of one link, as File > Export SDF Model does: a link per placement, each copy of a sub-assembly with joints of its own, each mesh once, the decals on their links (default false; static then defaults to false)"},
                }),
                &["path"],
            ),
            Effect::Files,
        ),
        tool(
            "finalize_part",
            "Validate and export a finished part",
            "Machine-verify and export the final STEP part: confirms zero failing timeline features and a single closed, positive-volume \
             valid solid (unless `allow_multiple: true`), optionally transforms a temporary copy to canonical pose (bbox centered at the \
             origin with Lx >= Ly >= Lz via a proper rotation, plus optional `flip_z: true` 180 deg about X, leaving the live design \
             untouched), writes the STEP file, and re-opens it in a completely fresh headless SolidCraft session to confirm round-trip \
             validity, volume agreement (0.5%) and bbox agreement (0.1 mm). Automatically falls back to the alternate STEP writer if \
             the default writer fails round-trip verification. Returns `ok: true` only when every check passes.",
            object(
                json!({
                    "path": string("Output STEP file path (e.g. output.step), in any folder the agent may use"),
                    "body": string("Optional body name to export (default: all bodies; strict single-solid check unless allow_multiple: true)"),
                    "canonical_pose": {"type": "boolean", "description": "Center bbox at origin and align Lx >= Ly >= Lz with a proper rotation (det=+1) for export without mutating the live model (default false)"},
                    "flip_z": {"type": "boolean", "description": "With canonical_pose: true, also rotate 180 deg about X so a mounting face sits on the bottom (default false)"},
                    "writer": {"type": "string", "enum": ["solidcraft", "cadmpeg"], "description": "Force a specific STEP writer (default: solidcraft with automatic cadmpeg fallback on round-trip failure)"},
                    "allow_multiple": {"type": "boolean", "description": "Allow exporting more than one solid body (default false: requires strictly 1 closed solid)"},
                    "verify_views": {"type": "boolean", "description": "Attach a final isometric verification screenshot of the exported orientation (default true)"},
                    "max_bytes": {"type": "integer", "description": "Maximum allowed STEP file size in bytes (default 50000000 / 50 MB)"},
                }),
                &["path"],
            ),
            Effect::Files,
        ),
        tool(
            "conjure_mode",
            "Switch to Conjure mode",
            "Switch this MCP session into Conjure mode in memory (or back out with `enable: false`), replacing the standard MCP \
             toolset in memory and emitting `notifications/tools/list_changed` so the client drops the previous MCP tool list and loads \
             Conjure mode (`capture_views`, `cross_section`, `compare_picture`, `checkpoint`, `restore_checkpoint`, `finalize_part`, \
             auto step `delta`, auto isometric screenshots, and automatic rollback on broken solids). Call this immediately whenever the \
             user asks to use Conjure mode.",
            object(
                json!({
                    "enable": {"type": "boolean", "description": "Enable (true, default) or disable (false) Conjure mode for this session"},
                    "text_only": {"type": "boolean", "description": "Keep Conjure mode's numeric loop, rollback and tools while skipping automatic per-step screenshots (default false)"},
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "crash_reports",
            "Crash reports",
            "SolidCraft's crash reports on this computer (the app's when connected to it). Without `id`: the list, newest \
             first (id, kind, time, message, command, count, version, path, replayable). With `id`: the whole report: \
             message, location, backtrace, app version and commit, system, the command that crashed and the recent ones, \
             and design_path / replay_path when it can be replayed: `solidcraft-cli crashes replay <id>`, or \
             `solidcraft-cli run <replay_path> --in <design_path>`. Reports never leave this computer.",
            object(
                json!({
                    "id": string("A report id from the list"),
                    "limit": {"type": "integer", "description": "Reports to list (default 20)"},
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "documents",
            "Design tabs",
            "The desktop app's open design tabs: their names, which is active, which have unsaved changes, and any prompt waiting on a person. \
             With no action, lists them. `action` `switch` and `index` turn to that tab; `close` closes the tab at `index` (the active one when \
             omitted); `new` opens a new empty design. Closing a tab that has unsaved changes is refused, naming the design, unless `force: true` \
             says to discard them. Programmatic calls never open a \"save changes?\" dialog. External MCP clients only; not available in the in-app Assistant. Needs the desktop app: headless returns an error.",
            object(
                json!({
                    "action": {"type": "string", "enum": ["new", "switch", "close"], "description": "new, switch or close (default: just list the tabs)"},
                    "index": {"type": "integer", "description": "Which tab (switch and close; close: the active one when omitted)"},
                    "force": {"type": "boolean", "description": "close: discard unsaved changes in the closed tab (refused otherwise, naming the design)"},
                }),
                &[],
            ),
            Effect::Replaces,
        ),
        tool(
            "quit_app",
            "Quit the app",
            "Quit the desktop app cleanly (so the next start does not offer crash recovery). `force: true` quits even with unsaved designs; \
             otherwise a design with unsaved changes is refused and named. Programmatic calls never open a \"save changes?\" dialog. Needs the \
             desktop app: headless returns an error. External MCP clients only; not available in the in-app Assistant.",
            object(json!({"force": {"type": "boolean", "description": "Quit even with unsaved designs (refused otherwise, naming them)"}}), &[]),
            Effect::Replaces,
        ),
        tool(
            "preferences",
            "Read or set preferences",
            "The desktop app's display and unit preferences: default_units, theme, language, up_axis, ui_scale, zoom_to_cursor, \
             smooth_wheel_zoom and show_frame_rate. With no arguments, reads them back. With arguments, sets the named ones and returns \
             them. Kept between runs. Any other key is refused, so this tool cannot change plugin access, graphics, file limits, signing or \
             file paths, open dialogs or change the current design. Needs the desktop app: headless returns an error. External MCP clients \
             only; not available in the in-app Assistant.",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": true,
            }),
            Effect::Edits,
        ),
        tool(
            "agent_cursor",
            "Show the agent's cursor",
            "The desktop app's agent cursor, where commands the agent runs visibly glide and land. `show` turns it on or off; `speed` is a \
             multiplier from 1 to 5 (5 is fastest) or \"instant\" (no animation: each command runs at once and the pointer jumps to where it \
             acted); `follow_camera` keeps the cursor with the camera as it moves. All are optional; with none, reads the current settings. \
             External MCP clients only; not available in the in-app Assistant. Needs the desktop app: headless returns an error.",
            object(
                json!({
                    "show": {"type": "boolean", "description": "Show (true) or hide (false) the cursor"},
                    "speed": {"anyOf": [{"type": "number"}, {"type": "string"}], "description": "1-5 (times the normal speed) or \"instant\" (no animation)"},
                    "follow_camera": {"type": "boolean", "description": "Keep the cursor with the camera as it moves"},
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "assistant_list",
            "List the Assistant tabs",
            "The desktop app's design tabs this client may use, each with the state of its built-in Assistant (a per-tab AI chat that does \
             small local CAD work in that design): `document` (id), `tab_id`, `title`, `path`, `active`, `connected`, `running` (a turn is in \
             progress), `queued` (messages waiting), `waiting_approvals_count` (questions waiting for the person), `revision` and \
             `shared_session`. Tabs whose design lies outside this server's folders are not listed. Use it to pick the `document` for \
             `assistant_read`, `assistant_wait`, `assistant_send`, `assistant_stop` and `assistant_reset`. External MCP clients only; not \
             available in the in-app Assistant. Needs the desktop app: headless returns an error.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "assistant_read",
            "Read an Assistant's conversation",
            "What the built-in Assistant of a design tab said and did: the tab's state (as `assistant_list`), a page of its transcript \
             (`items`, each with its `index`; `next` is the `since` of the following page; `truncated` is true when items ahead of `since` \
             were evicted from the transcript ring buffer), `changes` (a summary of the changes each turn made: `summary` lines, `steps`, \
             `features`, `undone`), `waiting_approvals` (questions the person still has to answer in the window; this client cannot answer \
             them), `failures` (failed tool calls and error notices, each with `command`, `params`, `error`, `document_id` and the design's \
             `revision` now) and `feature_errors` (the features of the design that fail to build now, with their `error`). Set \
             `summary_only: true` to keep only the latest assistant reply, error notices and pending approvals in `items` (skipping \
             intermediate tool-call noise). Set `include_model_summary: true` to include a compact `model` snapshot (`document_revision`, \
             `bodies_count`, `features_count`, `failed_features`). Without `since` it returns the newest `limit` items. Read it after \
             `assistant_send` (or use `assistant_wait` to block until done) to see what the Assistant did and whether the design builds. \
             External MCP clients only; not available in the in-app Assistant. Needs the desktop app: headless returns an error.",
            object(
                json!({
                    "document": {"anyOf": [{"type": "string"}, {"type": "integer"}], "description": "The tab: its `document` id, `tab_id`, path or title from `assistant_list` (default: the active tab)"},
                    "since": {"type": "integer", "minimum": 0, "description": "The first transcript item to return, by `index` (default: the newest `limit` items); also limits `changes` and `failures` to the newer ones"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 500, "description": "Most items to return (default 100)"},
                    "summary_only": {"type": "boolean", "description": "true: keep only the latest assistant reply, error notices and pending approvals in `items`, skipping intermediate tool calls and thoughts (default false)"},
                    "include_model_summary": {"type": "boolean", "description": "true: include compact `model` summary ({document_revision, bodies_count, features_count, failed_features}) (default false)"},
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "assistant_send",
            "Send a prompt to an Assistant",
            "Give a small local CAD task to the built-in Assistant of a design tab, as if the person had typed it there: its turn starts \
             now when it is ready, the prompt queues behind a turn that is running, and an Assistant that is not running is started \
             first. Returns at once with `status` (`started`, `queued`, `waiting_for_agent` or `connecting`); wait for the outcome with \
             `assistant_wait` or read it with `assistant_read`. The person's approvals stay in force: what the Assistant's permission mode \
             asks about waits for them in the window, and this client cannot answer. The person's message box and attachments are left \
             alone. Refused for a tab that is not the active one when Preferences > Keep one chat across design tabs is on, while the \
             person has messages waiting in that Assistant, and while it needs a sign-in. A lost reply is never sent again by this server: \
             read the conversation before sending twice. External MCP clients only; not available in the in-app Assistant. Needs the desktop \
             app: headless returns an error.",
            object(
                json!({
                    "prompt": {"type": "string", "minLength": 1, "description": "The task, in plain words"},
                    "document": {"anyOf": [{"type": "string"}, {"type": "integer"}], "description": "The tab: its `document` id, `tab_id`, path or title from `assistant_list` (default: the active tab)"},
                }),
                &["prompt"],
            ),
            Effect::Edits,
        ),
        tool(
            "assistant_stop",
            "Stop an Assistant's turn",
            "Stop the turn the built-in Assistant of a design tab is working on, as its Stop button does: questions waiting for the \
             person are declined, and messages queued meanwhile stay queued. A prompt still waiting for the agent to start is taken \
             back. Nothing happens when it is idle. A lost reply is never sent again by this server so a stale stop cannot cancel a later \
             turn. External MCP clients only; not available in the in-app Assistant. Needs the desktop app: headless returns an error.",
            object(
                json!({
                    "document": {"anyOf": [{"type": "string"}, {"type": "integer"}], "description": "The tab: its `document` id, `tab_id`, path or title from `assistant_list` (default: the active tab)"},
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "assistant_reset",
            "Reset an Assistant conversation",
            "Reset the built-in Assistant of a design tab to a fresh zero-context conversation: stops any running turn, declines pending \
             approvals and clears the conversation history, evicted cursor and queued prompts, while leaving the person's unsent composer \
             draft and the design's geometry and undo history untouched, except that a script or batch it stops halfway is undone, or \
             keeps its steps when the design was changed in the meantime; the new conversation says which. When `agent` is given (an \
             agent id or display name from the configured agents), switches that tab's selected agent profile to it (refusing unknown \
             names with the available list). Returns `{document, reset: true, agent, ...}`. A lost reply is never sent again by this server. External MCP clients only; \
             not available in the in-app Assistant. Needs the desktop app: headless returns an error.",
            object(
                json!({
                    "document": {"anyOf": [{"type": "string"}, {"type": "integer"}], "description": "The tab: its `document` id, `tab_id`, path or title from `assistant_list` (default: the active tab)"},
                    "agent": {"type": "string", "minLength": 1, "description": "Optional agent id or display name to switch this tab to"},
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "assistant_wait",
            "Wait for an Assistant",
            "Wait without polling until one or more design tabs' built-in Assistants settle (idle, failed, exited, sign-in required, or \
             paused awaiting the person's approval), close, emit transcript items past `since`, or `timeout_ms` elapses (default 30000, \
             at most 120000 ms). Single-tab (`document`, or the active tab when neither `document` nor `documents` is given) returns the \
             same snapshot as `assistant_read` plus `timed_out`, `closed`, `awaiting_approval`, and a compact `model` summary when the \
             turn settles (or whenever `include_model_summary: true`); `summary_only: true` trims intermediate tool-call noise from \
             `items`. Multi-tab (`documents`, 1 to 64 tabs, mutually exclusive with `document` and `since`) returns `{timed_out, \
             shared_session, tabs}` as soon as any watched tab settles, asks for approval or closes. External MCP clients only; not \
             available in the in-app Assistant. Needs the desktop app: headless returns an error.",
            object(
                json!({
                    "document": {"anyOf": [{"type": "string"}, {"type": "integer"}], "description": "Single tab to watch: its `document` id, `tab_id`, path or title from `assistant_list` (default: the active tab; mutually exclusive with `documents`)"},
                    "documents": {
                        "type": "array",
                        "items": {"anyOf": [{"type": "string"}, {"type": "integer"}]},
                        "minItems": 1,
                        "maxItems": 64,
                        "description": "Tabs to watch at once (1 to 64; mutually exclusive with `document` and `since`): wakes as soon as any tab settles, asks for approval or closes",
                    },
                    "since": {"type": "integer", "minimum": 0, "description": "Single-tab only: wake early if transcript items past this index exist or arrive while the turn is running (mutually exclusive with `documents`)"},
                    "timeout_ms": {"type": "integer", "minimum": 0, "maximum": 120000, "description": "Maximum wait time in milliseconds (0 to 120000; default 30000)"},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 500, "description": "Single-tab only: most transcript items to return (default 100)"},
                    "summary_only": {"type": "boolean", "description": "Single-tab only: keep only the latest assistant reply, error notices and pending approvals in `items` (default false)"},
                    "include_model_summary": {"type": "boolean", "description": "true: include compact `model` summary ({document_revision, bodies_count, features_count, failed_features}) on single-tab and multi-tab rows (automatically included on settled single-tab waits)"},
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "running",
            "What the app is running",
            "What the app is running or has queued right now, for every client: each request's connection and id, method, \
             command id (a batch's step count), seconds since it arrived (running_s) and whether it still waits its turn \
             (queued); `self` marks a request sent on the connection that asks. Headless: this client's own requests, \
             each with its id, method (and tool for a tools/call). Answers at once, even while the app is busy, \
             and never shows parameters. Ask it when a call timed out or the app seems slow, before sending a change again.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "pending",
            "Result of a running request",
            "Bridged to the app: the result of a request that was still running when its tool call returned (an error \
             starting \"still running:\"). Waits for it up to 60 s: then its own result (or error), or done: false while \
             it still runs (call again). pending: null when nothing is running. A request still running was not \
             cancelled (`cancel` cancels it): don't send it again; other calls wait for it before they are sent.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "cancel",
            "Cancel",
            "Bridged: cancel the request that was still running in the app when its call returned (an error starting \
             \"still running:\"), without waiting for it. One still waiting its turn will not run; a design change or \
             export computing off the app's window thread is stopped (Preferences > AI): the design stays as it was, \
             though a stopped export may still write its file. One already applying on the window thread can't be \
             cancelled: the error says so, and it will still finish. With `connection` (and `id`) from `running`, \
             cancels that request of another client of the same app instead (one a lost session left running). \
             Headless calls always run to their end, so there is nothing to cancel.",
            object(
                json!({
                    "connection": {"type": "integer", "description": "Another client's connection, from `running`"},
                    "id": {"type": "integer", "description": "That connection's request id, from `running`"}
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "undo",
            "Undo",
            "Undo the last change to the design.",
            object(
                json!({
                    "screenshot": {"type": "boolean", "description": "Attach an isometric model screenshot after undoing (default true in Conjure mode unless --conjure-text-only, false otherwise)"},
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "redo",
            "Redo",
            "Redo the last undone change.",
            object(
                json!({
                    "screenshot": {"type": "boolean", "description": "Attach an isometric model screenshot after redoing (default true in Conjure mode unless --conjure-text-only, false otherwise)"},
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "checkpoint",
            "Save a named checkpoint",
            "Save a named milestone checkpoint of the current design, undo history and section state (backed by SolidCraft's engine \
             checkpoint stack). Bookmark known-good states such as \"base_solid\" or \"pre_fillets\" before risky operations, then \
             jump back instantly with `restore_checkpoint`.",
            object(
                json!({
                    "name": string("Optional milestone label, e.g. \"base_solid\" or \"pre_fillets\" (defaults to \"cp-<id>\")"),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "restore_checkpoint",
            "Restore a checkpoint",
            "Restore the design to a previously saved checkpoint by `name` or numeric `checkpoint` id. Defaults to `keep: true` so \
             the milestone remains reusable for repeated experiments. In Conjure mode returns a `delta` and isometric screenshot.",
            object(
                json!({
                    "name": string("Named checkpoint label saved by `checkpoint`"),
                    "checkpoint": {"type": "integer", "minimum": 0, "description": "Numeric checkpoint id (instead of `name`)"},
                    "keep": {"type": "boolean", "description": "Keep this checkpoint (and later ones) reusable after restoring (default true)"},
                    "screenshot": {"type": "boolean", "description": "Attach an isometric model screenshot after restoring (default true in Conjure mode unless --conjure-text-only, false otherwise)"},
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "new_design",
            "New design",
            "Start a new, empty design. In the desktop app a current design with unsaved changes stays open: the new one opens beside it in \
             a tab of its own, and `kept_open` in the reply names the one left open. Without the app there is one design, and its unsaved \
             changes are discarded. With `new_tab: true` in the desktop app it opens in a \
             tab of its own and the current design stays open; this client's later calls that name no `document` act on the new design, \
             even when another client or the person shows another tab, until this client turns to another tab, and `document_id` in the reply \
             names it (`document.list` and `document.activate` list and switch between the open designs, through `execute`).",
            object(
                json!({
                    "name": string("Design name (default Untitled)"),
                    "new_tab": {"type": "boolean", "description": "Open the new design in a tab of its own, after the active one, and show it, instead of replacing the active design. Desktop app only. Default: false"},
                }),
                &[],
            ),
            Effect::Replaces,
        ),
        tool(
            "open",
            "Open a design",
            "Open a .sc design file (or a .solidcraft one from an earlier release), a STEP file (.step/.stp, packed as .stpZ or .step.gz, or a STEP XML assembly .stpx with its part files in its folder: a new design whose bodies come from the file, as an \
             Import base feature in a component named after the file; an assembly's parts become nested components) or a \
             mesh (.3mf/.stl/.obj/.glb/.gltf: mesh bodies in such a component; a glTF file's nodes become nested components and its \
             materials appearances) or a KiCad board (.kicad_pcb, or the project's .kicad_pro: a new design with the board as a solid, its copper, \
             silkscreen and component models in a component named after it); the result reports the component (id, component_name). Replaces the current design; insert into it \
             instead with the file.insert_step (STEP) or file.insert_mesh (mesh) commands. A STEP file from a system \
             that has Y up opens lying on its back: `up: \"y\"` turns its component a quarter turn about X (Y becomes Z). glTF is Y up, \
             so it is turned by default (`up: \"z\"` keeps its axes). `names` picks what the bodies are named after when the solids' own names say nothing useful. \
             An OpenUSD file (.usd/.usda/.usdc/.usdz) opens as meshes, turned to Z up when the stage says Y is up; `geometry: \"exact\"` brings its exact B-rep \
             where it has one (as SolidCraft's own OpenUSD exports carry) as B-rep bodies of an Import feature instead. \
             When the desktop app reuses an open tab, the reply includes `already_open: true`, `reloaded: false` and `dirty` (unsaved changes). \
             The counts describe the tab, which can differ from the file on disk even when clean. \
             A file of another kind opens with an installed importer plugin that claims its extension (the `<plugin>.<entry>` tools \
             titled \"Open .ext files with …\" list them). \
             A KiCad board takes the options `thickness`, `components`, `copper`, `solder_mask`, `silkscreen`, `holes`, `color`, `representation` and `component_bodies`, the same as \
             `execute` with `doc.open` takes; a component model that could not be read is named in the reply's warnings, with why. A model is \
             read from the board's folder or from KiCad's own 3D model library on this machine; an agent limited to some folders \
             is refused a model outside them, with the folder and how the user allows it named.",
            object(
                open_properties(json!({
                    "path": string("Path to a .sc (or .solidcraft), .step/.stp (or packed: .stpZ, .step.gz), .stpx, .3mf, .stl, .obj, .glb, .gltf, OpenUSD (.usd, .usda, .usdc, .usdz) or KiCad board (.kicad_pcb, or the project's .kicad_pro) file"),
                    "up": {"type": "string", "enum": ["z", "y"], "description": "STEP, glTF and OpenUSD only. z keeps the file's axes; y: the file has Y up, so its bodies are turned to stand Z up. Default: z for STEP, y for glTF, the stage's own up axis for OpenUSD"},
                    "geometry": {"type": "string", "enum": ["meshes", "exact"], "description": "OpenUSD only. meshes (default): its meshes as mesh bodies; exact: its exact B-rep where it has one as B-rep bodies of an Import feature, and only its meshes with no B-rep as mesh bodies"},
                    "new_tab": {"type": "boolean", "description": "Open the file in a tab of its own, after the active one, and show it, even when the active design is empty, so the design that was open stays open. Desktop app only. Default: false: a design that is not empty is kept in its tab and the file gets one, an empty one is replaced"},
                    "names": {"type": "string", "enum": ["auto", "solid", "product", "instance"], "description": "STEP, IGES, FreeCAD and Rhino. auto (default): keep meaningful solid names, replace placeholders with the nearest named product, else instance; solid: the solid's own name; product: the part's name; instance: the occurrence's name, else the product's"},
                    "screenshot": {"type": "boolean", "description": "Attach an isometric model screenshot after opening (default true in Conjure mode unless --conjure-text-only, false otherwise)"},
                })),
                &["path"],
            ),
            Effect::Files,
        ),
        tool(
            "save",
            "Save the design",
            "Save the design to `path` or its current file (a design opened as .solidcraft keeps that name). New designs are .sc files. The default is a design container; a .json path selects plain JSON. Set format to container or json to override the path. \
             For `cache_level`, `compression`, `linked_bodies` and `preview`, call `execute` with `file.save`. \
             The path can be in any folder the user can write to, unless the user limited the agent to some folders: \
             a path outside them is refused, and the refusal says how the user allows it.",
            object(
                json!({
                    "path": string("Path to save to, e.g. part.sc (default: the current file)"),
                    "format": {"type": "string", "enum": ["container", "json"], "description": "Design encoding (default: JSON for .json, container otherwise)"},
                    "cache": {"type": "boolean", "description": "Keep the evaluated model in the file, so the design opens without rebuilding (default true; plain json has no room for it)"},
                    "overwrite": {"type": "boolean", "description": "Replace the design's file even though another program or computer changed it since it was opened or saved; without it that save is refused (default false)"},
                    "also_export": {"type": "array", "items": {"type": "string", "enum": ["stl", "3mf", "step"]}, "description": "Once the design is written, also export it beside the design file with the same base name (part.sc: part.stl, part.3mf, part.step), as File > Export writes the whole design; files already there are replaced. A failed export is listed in also_exported and does not fail the save. Left out, the save follows the design's own choice (its also_export property, set in Design Properties or with document.metadata.set); [] writes none"}
                }),
                &[],
            ),
            Effect::Files,
        ),
        tool(
            "skill_reference",
            "Skill reference",
            "Read a document of SolidCraft's bundled agent skills (solidcraft-conjure, solidcraft-modeling, solidcraft-mechanisms, \
             solidcraft-editing, solidcraft-checking, solidcraft-reporting, solidcraft-sheetmetal) from the copy built into SolidCraft. \
             `file` defaults to reference.md, or SKILL.md for skills without reference.md; each skill also has SKILL.md. \
             Unknown skills or files are refused with the available ones.",
            object(
                json!({
                    "skill": string("Skill name, such as solidcraft-modeling or solidcraft-conjure"),
                    "file": {"type": "string", "description": "Document of that skill (defaults to reference.md, or SKILL.md when the skill has none)"},
                }),
                &["skill"],
            ),
            Effect::ReadOnly,
        ),
    ];
    for def in &mut defs {
        let arg = def["name"].as_str().filter(|name| is_document_targeted_tool(name)).map(document_arg);
        if let Some(arg) = arg
            && let Some(props) = def.pointer_mut("/inputSchema/properties").and_then(Value::as_object_mut)
        {
            props.entry("document").or_insert(arg);
        }
    }
    defs
}

pub(crate) fn is_document_targeted_tool(name: &str) -> bool {
    matches!(
        name,
        "call_command"
            | "execute"
            | "batch"
            | "run_script"
            | "inspect_design"
            | "measure"
            | "body_topology"
            | "set_parameter"
            | "check_parameters"
            | "screenshot"
            | "capture_views"
            | "cross_section"
            | "compare_picture"
            | "export"
            | "finalize_part"
            | "undo"
            | "redo"
            | "checkpoint"
            | "restore_checkpoint"
            | "save"
            | "new_design"
    )
}

/// The `document` argument of `tool`. Its default follows the server: pictures show the window,
/// and clients sharing one HTTP server have no tab of their own (#27584).
fn document_arg(tool: &str) -> Value {
    let default = if matches!(tool, "screenshot" | "capture_views" | "cross_section" | "compare_picture") {
        "the active tab"
    } else {
        "the active tab; bridged to the app over stdio, the tab this client last made with `new_design` `new_tab: true` or showed with \
         `document.activate` (refused once that tab is closed)"
    };
    json!({
        "anyOf": [{"type": "string"}, {"type": "integer"}],
        "description": format!("Target open tab by `document_id`, `tab_id`, file path, or title (default: {default})")
    })
}

/// `inspect_design`'s definition: as it always was, or with compact output its sketch summaries,
/// `sketches` by name and the `bodies` filter.
fn inspect_design_tool(opts: Options) -> Value {
    if !opts.compact {
        return tool(
            "inspect_design",
            "Inspect the design",
            "The whole design: user parameters (expression, value, errors), the timeline (features with type, suppressed, \
         rolled back, error, warning, timing), bodies (volume, area, centre of mass, bounding box, face/edge/vertex \
         counts, and `visible`: false for a body hidden itself, by a placement above it, by its folder or by an Isolate), \
         sketches (curves with ids and coordinates, points, constraints, profiles, degrees of freedom, solve \
         status), assembly joints (what each origin is attached to: occurrence, the feature, face, edge or sketch \
         curve its face names refer to, whether it resolves and why not; `execute` `joint.inspect {joint}` gives one; with \
         `joints: \"summary\"` the rigid joints holding an imported assembly's contents are only counted, per component, in \
         `joint_summary`), \
         the active sketch, selection and undo depth. On a large design keep the reply small with `timeline: \"summary\"` \
         (each feature as id, name, type, and error or warning only when it has one) or false, `bodies: \"names\"` or false, \
         and `limit`/`offset`.",
            object(
                json!({
                    "measure": {"type": "boolean", "description": "Measure bodies (default true)"},
                    "sketches": {"type": "boolean", "description": "Full sketch contents (default true; false = summary only)"},
                    "joints": {"anyOf": [{"type": "boolean"}, {"type": "string"}], "description": JOINTS_ARG},
                    "timeline": timeline_arg(),
                    "bodies": {"anyOf": [{"type": "boolean"}, {"type": "string"}], "description": BODIES_ARG},
                    "limit": {"type": "integer"},
                    "offset": {"type": "integer"},
                }),
                &[],
            ),
            Effect::ReadOnly,
        );
    }
    tool(
        "inspect_design",
        "Inspect the design",
        "The whole design: user parameters (expression, value, errors), the timeline (features with type, suppressed, \
         rolled back, error, warning, timing), bodies (volume, area, centre of mass, bounding box, face/edge/vertex \
         counts, and `visible`: false for a body hidden itself, by a placement above it, by its folder or by an Isolate), \
         sketches, the active sketch, selection and undo depth. Sketches are summarised by default (id, name, \
         plane, counts of points, curves, constraints and profiles, degrees of freedom, solve status); their full contents \
         (curves with ids and coordinates, points, constraints, profiles) only for the sketches named in `sketches`, or \
         all with `sketches: true` (large: a 720-point sketch is some 200 KB). Assembly joints: what each origin is \
         attached to (`execute` `joint.inspect {joint}` gives one; the rigid joints holding an imported assembly's \
         contents are only counted, per component, in `joint_summary`). On a large design keep the reply small with \
         `timeline: \"summary\"` (each feature as id, name, type, and error or warning only when it has one) or false, \
         `bodies: \"names\"` or false, and `limit`/`offset`. Arguments: measure, sketches, bodies, timeline, joints, limit, offset.",
        object(
            json!({
                "measure": {"type": "boolean", "description": "Measure bodies (default true)"},
                "sketches": {
                    "anyOf": [
                        {"type": "boolean"},
                        {"type": "string"},
                        {"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "integer"}]}},
                    ],
                    "description": "Which sketches in full: a list of sketch names or ids, true (all of them), or false / \"summary\" (none: summaries only, the default)",
                },
                "bodies": {
                    "anyOf": [{"type": "array", "items": {"type": "string"}}, {"type": "boolean"}, {"type": "string"}],
                    "description": "Only these bodies, by name (default: all); or \"names\" (only the body names, nothing measured) or false (no bodies)",
                },
                "joints": {"anyOf": [{"type": "boolean"}, {"type": "string"}], "description": JOINTS_ARG},
                "timeline": timeline_arg(),
                "limit": {"type": "integer"},
                "offset": {"type": "integer"},
            }),
            &[],
        ),
        Effect::ReadOnly,
    )
}

/// `inspect_design`'s `timeline` argument, as `document.inspect` takes it. No `enum`: Moonshot
/// refuses every tool when an argument of two types has one (#15306), so [`inspect_words`] checks
/// the word. The two types are an `anyOf`, not a list of types, which Gemini refuses (#16257).
fn timeline_arg() -> Value {
    json!({
        "anyOf": [{"type": "boolean"}, {"type": "string"}],
        "description": "true (default): every feature with its state and timing; \"summary\": each feature as id, name and type, with error, warning, suppressed and rolled_back only when set; false: no timeline",
    })
}

/// Check the words left after [`inspect_params`] converts quoted booleans. The tool schemas
/// list no values (see [`timeline_arg`]).
fn inspect_words(params: &Value, compact: bool) -> Result<(), String> {
    if params.get("timeline").and_then(Value::as_str).is_some_and(|w| w != "summary") {
        return Err("inspect_design: `timeline` must be true, false or \"summary\"".into());
    }
    if params.get("bodies").and_then(Value::as_str).is_some_and(|w| w != "names") {
        if compact {
            return Err("inspect_design: `bodies` must be a list of body names, true, false or \"names\"".into());
        }
        return Err("inspect_design: `bodies` must be true, false or \"names\"".into());
    }
    Ok(())
}

/// `joints` takes one word. Any other was read as the default and listed every joint, so a
/// caller that wrote "none" or "yes" got an answer to a question it had not asked (#32363).
fn joints_word(a: &Map<String, Value>) -> Result<(), String> {
    if a.get("joints").and_then(Value::as_str).is_some_and(|w| !w.trim().eq_ignore_ascii_case("summary")) {
        return Err("inspect_design: `joints` must be true, false or \"summary\"".into());
    }
    Ok(())
}

/// `inspect_design`'s `bodies` argument without compact output.
const BODIES_ARG: &str = "true (default): every body as `measure` says; \"names\": only the body names, nothing measured; false: no bodies";

/// A tool result: content blocks plus the error flag. JSON is pretty-printed, or compact with
/// compact output.
pub(crate) fn text_result(v: &Value, is_error: bool, opts: Options) -> Value {
    let text = match v {
        Value::String(s) => s.clone(),
        v => opts.json_text(v),
    };
    let mut r = solidcraft_mcp_server::text_result(text, is_error);
    if is_error
        && let Some(reason) = v
            .as_str()
            .and_then(solidcraft_engine::panels::commands::structured_error)
            .or_else(|| v.get("failed").and_then(|failed| failed.get("panel_error")).cloned())
    {
        r["structuredContent"] = json!({"panel_error":reason});
    } else if is_error && let Some(refusal) = v.as_str().and_then(crate::plugin_tools::structured_error) {
        // A plugin tool's missing grant or a read entry's refusal, as data.
        r["structuredContent"] = json!({"plugin_error": refusal});
    }
    r
}

/// Run a tool, as the server does by default. Failures are tool results with `isError: true`
/// (the model sees the message); nothing here panics on hostile arguments.
/// The preferences an external AI client may read and set through the `preferences` tool (#3704): display and unit
/// settings only. Everything else `ui.prefs` knows (plugin grants, graphics, file limits, the signing key, file paths)
/// stays with the person.
const AGENT_PREFERENCES: &[&str] =
    &["default_units", "theme", "language", "up_axis", "ui_scale", "zoom_to_cursor", "smooth_wheel_zoom", "show_frame_rate"];

/// Per-call MCP execution context: an optional progress reporter (`_meta.progressToken`), an
/// out-of-band cancellation flag (`notifications/cancelled`), the step log (`--step-log`), and
/// per-session named checkpoints (`checkpoint` / `restore_checkpoint`).
#[derive(Clone, Default)]
pub struct CallContext {
    pub progress: Option<solidcraft_mcp_server::ProgressReporter>,
    pub cancel: Option<Arc<AtomicBool>>,
    /// Where each step that gets a `delta` is logged (`--step-log`).
    pub step_log: Option<crate::StepLog>,
    /// Named milestone bookmarks (`name -> engine checkpoint id`).
    pub checkpoints: crate::conjure::CheckpointStore,
    /// Pending warning set when a rollback / dry-run restore fails and must be surfaced on the next call.
    pub unrestored_dry_run: Arc<std::sync::Mutex<Option<String>>>,
}

impl CallContext {
    pub fn is_cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    pub(crate) fn record_unrestored_dry_run(&self, message: String) {
        if let Ok(mut slot) = self.unrestored_dry_run.lock() {
            *slot = Some(message);
        }
    }

    pub(crate) fn take_unrestored_dry_run(&self) -> Option<String> {
        self.unrestored_dry_run.lock().ok().and_then(|mut slot| slot.take())
    }

    pub fn report_progress(&self, progress: f64, total: Option<f64>, message: Option<&str>) {
        if let Some(reporter) = &self.progress {
            reporter.report(progress, total, message);
        }
    }

    /// With `--step-log`, one row for a step that got a delta or was refused.
    fn log_step(&self, row: crate::step_log::Row) {
        if let Some(log) = &self.step_log {
            log.write(&row.json());
        }
    }
}

/// Engine/control commands that only read design or document state (never mutate the design,
/// undo history, or files). Used by `server::side_call` so concurrent read-only inspections never
/// stall behind an in-flight call on the primary connection, and by `server` to skip redundant
/// post-call `document.revision` polling.
const READ_ONLY_COMMANDS: &[&str] = &[
    "document.list",
    "document.revision",
    "document.selection",
    "document.inspect",
    "doc.info",
    "engine.commands",
    "engine.describe",
    "body.list",
    "body.topology",
    "component.list",
    "component.links",
    "feature.list",
    "timeline.list",
    "parameter.list",
    "material.list",
    "joint.list",
    "joint.inspect",
    "configuration.list",
    "view.list",
    "inspect.measure",
    "model.edges",
    "model.faces",
    "model.select",
    "sketch.inspect",
];

/// Whether `command` (resolved case-insensitively and trimmed as the engine does, or matched
/// directly for control-only command names) is a pure read-only command.
pub(crate) fn is_read_only_command(command: &str) -> bool {
    let Some(trimmed) = solidcraft_engine::normalize_command_id(command) else {
        return false;
    };
    if let Some(spec) = solidcraft_engine::find_command(trimmed) {
        return READ_ONLY_COMMANDS.contains(&spec.id);
    }
    READ_ONLY_COMMANDS.iter().any(|candidate| candidate.eq_ignore_ascii_case(trimmed))
}

pub fn call_tool(b: &mut dyn Backend, name: &str, args: &Value) -> Value {
    call_tool_with(b, name, args, Options::default())
}

/// [`call_tool`] with these [`Options`].
pub fn call_tool_with(b: &mut dyn Backend, name: &str, args: &Value, opts: Options) -> Value {
    call_tool_with_context(b, name, args, opts, &CallContext::default())
}

/// [`Backend`] wrapper injecting a `document` tab selector into design/view control requests.
struct DocumentScopedBackend<'a> {
    inner: &'a mut dyn Backend,
    /// The design each request names: the one the call named, or the id it got since. None while
    /// it is null: the requests act on the design shown.
    document: Value,
    /// What the call named.
    named: Value,
    /// Whether `named` is the design's id, looked up here. A caller may have named the design by its
    /// title or path, which another name given to it meanwhile takes away.
    by_id: bool,
    /// Whether a reply gave the design another id during the call.
    moved: bool,
    /// What the app says of the first design it left open with its unsaved changes to start another
    /// one beside it (`kept_open`).
    beside: Option<Value>,
    /// Whether this server takes the steps back itself. That can't close a design the app opened, so
    /// a step that would open one beside unsaved work is not run.
    takes_back: bool,
}

/// Whether command `id` with `params` puts another design in the place of the one it runs on, in the
/// same tab. The design there then has another id, which the reply names (`document_id`).
pub(crate) fn rereads_design(id: &str, params: Option<&Value>) -> bool {
    solidcraft_engine::find_command(id).is_some_and(|spec| match spec.id {
        "file.revert_saved" | "doc.recover" => true,
        "file.new" => !command_turns_tab(spec.id, params),
        _ => false,
    })
}

/// Why `step` (`{command, params}`) is not run where this server would have to take it back itself:
/// the app would open its new design beside the one it runs on (`document`, or the one in front),
/// which has unsaved changes.
fn opens_beside(b: &mut dyn Backend, step: &Value, document: &Value) -> Option<String> {
    if !b.has_ui() {
        return None;
    }
    let id = solidcraft_engine::find_command(step.get("command").or_else(|| step.get("id"))?.as_str()?)?.id;
    if !matches!(id, "file.new" | "doc.recover") || step["params"]["new_tab"] == true {
        return None;
    }
    let mut info = json!({"command": "doc.info", "params": {}});
    if !document.is_null() {
        info["document"] = document.clone();
    }
    let unsaved = b.call("engine.execute", info).is_ok_and(|info| info["unsaved"] == true);
    unsaved.then(|| {
        format!(
            "not run: `{id}` would open a design beside the one with unsaved changes, and this call could not close it again when it is \
             taken back; send `{id}` on its own first, then the other steps"
        )
    })
}

impl DocumentScopedBackend<'_> {
    /// From here on every request names the design with this id.
    fn pin(&mut self, design: Value) {
        self.by_id = design.is_string();
        self.document = design.clone();
        self.named = design;
    }

    /// When `reply` says that the app started a design beside one with unsaved changes: what
    /// follows names the new design, which the person may turn away from.
    fn follow_beside(&mut self, reply: &Value) {
        let (Some(kept), Some(id)) = (reply.get("kept_open").filter(|kept| kept.is_object()), reply.get("document_id").filter(|id| id.is_string()))
        else {
            return;
        };
        self.beside.get_or_insert_with(|| kept.clone());
        self.document = id.clone();
        self.moved = true;
    }

    /// After command `id` was answered with `reply`: what follows names the design by the id it has
    /// now. Going back to a checkpoint made before a revert gives the design its old id again.
    fn follow(&mut self, id: &str, params: Option<&Value>, reply: &Value) {
        let restores = solidcraft_engine::find_command(id).is_some_and(|spec| spec.id == "edit.restore_checkpoint");
        if !restores && !rereads_design(id, params) {
            return;
        }
        if let Some(design) = reply.get("document_id").and_then(Value::as_str) {
            self.moved |= !restores || self.document != *design;
            self.document = json!(design);
        } else if restores
            && self.document != self.named
            // An app that doesn't name the design it went back to.
            && self.inner.call("document.revision", json!({"document": self.document})).is_err()
        {
            self.document = self.named.clone();
        }
    }

    /// Name in the reply `o` the design as it is now, and the one left open beside it.
    fn name_design(&self, o: &mut Map<String, Value>) {
        o.entry("document_id").or_insert_with(|| self.document.clone());
        if let Some(kept) = &self.beside {
            o.entry("kept_open").or_insert_with(|| kept.clone());
        }
    }

    /// Say in `result` which id the design has now, when a reply gave it one during the call, and which
    /// design was left open beside it.
    fn say_design(&self, result: &mut Value, opts: Options) {
        if !self.moved {
            return;
        }
        // A note (an `expect` that did not match) can stand before the reply.
        let texts = result.get_mut("content").and_then(Value::as_array_mut).into_iter().flatten().filter_map(|c| c.get_mut("text"));
        for text in texts {
            let Some(mut reply) = text.as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()) else { continue };
            let Some(o) = reply.as_object_mut() else { continue };
            let names_it = o.contains_key("document_id");
            self.name_design(o);
            if !names_it {
                *text = json!(opts.json_text(&reply));
            }
            return;
        }
    }
}

impl Backend for DocumentScopedBackend<'_> {
    fn call(&mut self, method: &str, mut params: Value) -> Result<Value, String> {
        if self.takes_back
            && method == "engine.execute"
            && let Some(why) = opens_beside(self.inner, &params, &self.document)
        {
            return Err(why);
        }
        if self.document.is_null() {
            let reply = self.inner.call(method, params)?;
            self.follow_beside(&reply);
            return Ok(reply);
        }
        if matches!(
            method,
            "engine.execute"
                | "command"
                | "engine.batch"
                | "engine.script"
                | "engine.commands"
                | "document.inspect"
                | "document.revision"
                | "document.selection"
                | "ui.render"
                | "ui.view"
                | "ui.help"
                | "mcp.options"
        ) && let Some(o) = params.as_object_mut()
        {
            o.entry("document").or_insert_with(|| self.document.clone());
        }
        let command = params.get("command").and_then(Value::as_str).map(|id| (id.to_owned(), params.get("params").cloned()));
        let reply = self.inner.call(method, params)?;
        self.follow_beside(&reply);
        if let Some((id, params)) = command {
            self.follow(&id, params.as_ref(), &reply);
        }
        Ok(reply)
    }

    fn call_batch(&mut self, mut params: Value) -> Result<Value, crate::backend::BatchCallError> {
        if let Some(o) = params.as_object_mut().filter(|_| !self.document.is_null()) {
            o.entry("document").or_insert_with(|| self.document.clone());
        }
        let steps = params["commands"].as_array().cloned().unwrap_or_default();
        let reply = self.inner.call_batch(params)?;
        // Taken back, or run on a copy: the design is the one it was.
        if reply["rolled_back"] != true && reply["discarded"] != true {
            let named = !self.document.is_null();
            for (step, result) in steps.iter().zip(reply["results"].as_array().into_iter().flatten()).filter(|_| named) {
                let params = step.get("params");
                if let Some(id) = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str) {
                    self.follow(id, params, result);
                }
            }
            // The app ran the whole batch in the new design.
            self.follow_beside(&reply);
        }
        Ok(reply)
    }

    fn supports_plugin_tools(&mut self) -> bool {
        self.inner.supports_plugin_tools()
    }

    fn supports_body_labels(&mut self) -> Result<bool, String> {
        self.inner.supports_body_labels()
    }

    fn has_ui(&self) -> bool {
        self.inner.has_ui()
    }

    fn describe(&self) -> String {
        self.inner.describe()
    }

    fn design_path(&self) -> Option<String> {
        self.inner.design_path()
    }

    fn in_process(&self) -> bool {
        self.inner.in_process()
    }

    fn set_defer_edit_refreshes(&mut self, on: bool) -> bool {
        self.inner.set_defer_edit_refreshes(on)
    }

    fn step_state(&mut self) -> Option<std::sync::Arc<solidcraft_engine::step_delta::StepState>> {
        self.inner.step_state()
    }

    fn notice(&self) -> Option<String> {
        self.inner.notice()
    }

    fn param_check(&self) -> solidcraft_engine::schema::ParamCheck {
        self.inner.param_check()
    }

    fn last_revisions(&self) -> crate::backend::Revisions {
        self.inner.last_revisions()
    }

    fn app_options(&mut self) -> Result<Option<Value>, String> {
        self.inner.app_options()
    }

    fn document(&self) -> Option<Value> {
        Some(self.document.clone())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn side_channel(&self) -> Option<crate::backend::Remote> {
        self.inner.side_channel()
    }

    fn set_progress(&mut self, progress: Option<solidcraft_mcp_server::ProgressReporter>) {
        self.inner.set_progress(progress);
    }

    fn set_cancel_flag(&mut self, cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>) {
        self.inner.set_cancel_flag(cancel);
    }

    /// The design this call names, not the one the app shows: a checkpoint's bookmark, a rollback
    /// and a picture's restore go by its id and revision.
    fn design_state(&mut self) -> Option<crate::backend::DesignState> {
        self.inner.design_state_of(&self.document)
    }

    fn design_state_of(&mut self, document: &Value) -> Option<crate::backend::DesignState> {
        self.inner.design_state_of(if self.document.is_null() { document } else { &self.document })
    }

    fn names_design_by_id(&self) -> bool {
        if self.document.is_null() { self.inner.names_design_by_id() } else { self.by_id || self.document != self.named }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn subscribe_changes(&mut self, on_event: Box<dyn FnMut(crate::backend::ChangeEvent) + Send>) -> crate::backend::SubscribeOutcome {
        self.inner.subscribe_changes(on_event)
    }

    fn disconnect(&mut self) {
        self.inner.disconnect();
    }

    /// In the design this call names, whose checkpoint ids and revision the restore goes by.
    fn take_internal_checkpoint(&mut self) -> Option<u64> {
        if self.inner.in_process() {
            return self.inner.take_internal_checkpoint();
        }
        crate::backend::held_checkpoint_by(|request| self.call("engine.execute", request))
    }

    fn save_camera(&mut self) -> Option<Value> {
        self.inner.save_camera()
    }

    fn restore_camera(&mut self, saved: Option<Value>) {
        self.inner.restore_camera(saved);
    }
}

/// The design in front, to pin a call to that sends several requests and named no `document`.
/// `None` leaves the call as it is: there is no window, which means one design, or two tabs hold
/// copies of one file, whose common id would name the first of them.
fn design_shown(b: &mut dyn Backend) -> Option<String> {
    fn shown(b: &mut dyn Backend) -> Option<String> {
        if !b.has_ui() {
            return None;
        }
        if let Ok(list) = exec(b, "document.list", json!({}))
            && let (Some(front), Some(tabs)) = (list["active_document_id"].as_str(), list["documents"].as_array())
        {
            return (tabs.iter().filter(|tab| tab["document_id"] == front).count() == 1).then(|| front.to_owned());
        }
        b.design_state().map(|state| state.document_id)
    }
    if let Some(active) = b.batch_backend() {
        return shown(active);
    }
    shown(b)
}

/// [`call_tool_with`] carrying an MCP [`CallContext`] (progress reporting and out-of-band
/// cancellation).
pub fn call_tool_with_context(b: &mut dyn Backend, name: &str, args: &Value, opts: Options, ctx: &CallContext) -> Value {
    if ctx.is_cancelled() {
        return text_result(&Value::String(format!("cancelled: `{name}` was cancelled by client")), true, opts);
    }
    // A caller that did not come through the server's own check (the in-app assistant, a test)
    // gets its quoted booleans read here.
    let read = solidcraft_mcp_server::has_quoted_boolean(args).then(|| {
        let mut args = args.clone();
        // A plugin's tool is not among the built-in ones: its own entry says which are flags.
        let definitions = if crate::plugin_tools::is_plugin_tool(name) {
            crate::plugin_tools::definition_for(b, name).into_iter().collect()
        } else {
            tool_definitions_with(opts)
        };
        solidcraft_mcp_server::read_quoted_booleans(&definitions, name, &mut args);
        args
    });
    let args = read.as_ref().unwrap_or(args);
    crate::let_go_if_named(args);
    let empty = Map::new();
    let a = args.as_object().unwrap_or(&empty);
    // A script's steps come one by one, and what they did is taken back from here.
    let takes_back = name == "run_script" && (a.get("rollback") != Some(&json!(false)) || a.get("dry_run") == Some(&json!(true)));
    if let Some(doc) = a.get("document").filter(|v| !v.is_null())
        && !matches!(name, "assistant_read" | "assistant_wait" | "assistant_send" | "assistant_stop" | "assistant_reset")
    {
        if !is_document_targeted_tool(name) {
            return text_result(&Value::String(format!("`{name}` does not support `document`")), true, opts);
        }
        let valid = match doc {
            Value::String(s) => !s.trim().is_empty(),
            Value::Number(n) => n.as_u64().is_some_and(|n| n > 0),
            _ => false,
        };
        if !valid {
            return text_result(
                &Value::String("`document` must be a non-empty string (document_id, path, or title) or positive tab id".into()),
                true,
                opts,
            );
        }
        let target = if matches!(name, "batch" | "run_script") { if let Some(active) = b.batch_backend() { active } else { b } } else { b };
        let mut scoped =
            DocumentScopedBackend { inner: target, document: doc.clone(), named: doc.clone(), by_id: false, moved: false, beside: None, takes_back };
        let mut result = call_tool_inner(&mut scoped, name, args, a, opts, ctx);
        scoped.say_design(&mut result, opts);
        return with_lost_projection_hint(result);
    }
    // These send several requests, and most put the design back at their end. The app runs a request
    // that names no tab on the one then in front: another tab brought forward meanwhile would get
    // the later steps, and would be restored in its place (#42039). So the call is pinned to the
    // design it started on. `batch` pins one that goes step by step itself, and a dry run that
    // starts or opens another design is not pinned: its later steps and the way back must follow
    // it there.
    let pins = match name {
        "run_script" | "check_parameters" | "cross_section" | "finalize_part" => true,
        "batch" => {
            a.get("dry_run").and_then(Value::as_bool) == Some(true)
                && !a.get("commands").and_then(Value::as_array).is_some_and(|steps| steps.iter().any(changes_design))
        }
        _ => false,
    };
    if pins && let Some(design) = design_shown(b) {
        let target = if matches!(name, "batch" | "run_script") { if let Some(active) = b.batch_backend() { active } else { b } } else { b };
        let document = json!(design);
        let mut scoped =
            DocumentScopedBackend { inner: target, document: document.clone(), named: document, by_id: true, moved: false, beside: None, takes_back };
        let mut result = call_tool_inner(&mut scoped, name, args, a, opts, ctx);
        scoped.say_design(&mut result, opts);
        return with_lost_projection_hint(result);
    }
    // Steps after a new design are for that one, also where the call names none.
    if matches!(name, "batch" | "run_script") {
        let target = if let Some(active) = b.batch_backend() { active } else { b };
        let mut scoped =
            DocumentScopedBackend { inner: target, document: Value::Null, named: Value::Null, by_id: false, moved: false, beside: None, takes_back };
        let mut result = call_tool_inner(&mut scoped, name, args, a, opts, ctx);
        scoped.say_design(&mut result, opts);
        return with_lost_projection_hint(result);
    }
    with_lost_projection_hint(call_tool_inner(b, name, args, a, opts, ctx))
}

/// What a reply that shows a sketch's lost projection gets as one more text block. The message
/// itself ("… is lost; delete the projection or project it again") is the app's, for a person at
/// the sketch; an agent reaches the same fixes through commands it would otherwise not know of.
const LOST_PROJECTION_HINT: &str = "A sketch lost a projection: the face, edge or point it was projected from is gone or was \
     rebuilt. To mend it without redrawing: `sketch.references {sketch}` lists the sketch's links with their ids and \
     says which are lost and why; with the sketch open (`sketch.edit {sketch}`), `sketch.repair_link {link, ref}` points a \
     link at a new source (`ref` as `sketch.project` takes it), keeping its curve and point ids and the constraints on \
     them, then `sketch.finish`; `sketch.remove_link {link}` removes it; `sketch.update_references {sketch, reproject: \
     true}` reads every link again where its source is now.";

/// A tool reply with [`LOST_PROJECTION_HINT`] after it when any of its text shows a lost projection
/// ([`solidcraft_engine::doc::mentions_lost_projection`]); any other reply as it is.
fn with_lost_projection_hint(mut reply: Value) -> Value {
    let Some(content) = reply.get_mut("content").and_then(Value::as_array_mut) else { return reply };
    if content.iter().any(|c| c.get("text").and_then(Value::as_str).is_some_and(solidcraft_engine::doc::mentions_lost_projection)) {
        content.push(json!({"type": "text", "text": LOST_PROJECTION_HINT}));
    }
    reply
}

fn call_tool_inner(b: &mut dyn Backend, name: &str, args: &Value, a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let r = match name {
        _ if crate::plugin_tools::is_plugin_tool(name) => match args.as_object() {
            Some(args) => crate::plugin_tools::call(b, name, args),
            None => Err(format!("`{name}`: arguments must be an object")),
        },
        "screenshot" => return screenshot(b, a),
        "capture_views" => return crate::conjure::capture_views(b, a, opts),
        "cross_section" => return crate::conjure::cross_section(b, a, opts),
        "compare_picture" => return compare_picture(b, a, opts),
        "checkpoint" => return crate::conjure::checkpoint_tool(b, a, &ctx.checkpoints, opts),
        "restore_checkpoint" => return crate::conjure::restore_checkpoint_tool(b, a, &ctx.checkpoints, opts),
        "finalize_part" => return crate::conjure::finalize_part(b, a, opts),
        "conjure_mode" => {
            let enable = a.get("enable").and_then(Value::as_bool).unwrap_or(true);
            let mut next = opts;
            next.conjure = enable;
            return crate::conjure::conjure_mode_tool(b, a, opts, crate::server::instructions_for(next));
        }
        "batch" => return batch(b, a, opts, ctx),
        "run_script" => return crate::code_mode::run_script(b, a, opts, ctx),
        "check_parameters" => return check_parameters(b, a, opts),
        "execute" => return execute(b, a, opts, ctx),
        "find_commands" => crate::find::find_commands(&solidcraft_engine::command_specs(), a),
        "call_command" => return call_command(b, a, opts, ctx),
        "undo" => return simple_mutation(b, "undo", "edit.undo", a, opts),
        "redo" => return simple_mutation(b, "redo", "edit.redo", a, opts),
        "open" => return open_file(b, a, opts),
        "set_parameter" => return set_parameter(b, a, opts),
        "inspect_design" if opts.compact => inspect_design_compact(b, a),
        _ => dispatch(b, name, a),
    };
    match r {
        Ok(v) => text_result(&v, false, opts),
        Err(e) => text_result(&Value::String(e), true, opts),
    }
}

/// `undo` and `redo`, with an isometric screenshot when it is wanted; in Conjure mode with a `delta`.
fn simple_mutation(b: &mut dyn Backend, tool_name: &str, command: &str, a: &Map<String, Value>, opts: Options) -> Value {
    let want_shot = match crate::conjure::auto_screenshot_wanted(a, opts) {
        Ok(w) => w,
        Err(e) => return text_result(&Value::String(format!("{tool_name}: {e}")), true, opts),
    };
    let before = opts.conjure.then(|| crate::step_delta::Snapshot::take(b));
    match dispatch(b, tool_name, a) {
        Ok(mut v) => {
            if let Some(before) = &before {
                if !v.is_object() {
                    v = json!({"result": v});
                }
                v["delta"] = crate::step_delta::delta(b, command, before, &v);
            }
            let mut out = text_result(&v, false, opts);
            crate::conjure::attach_auto_screenshot(b, &mut out, want_shot);
            out
        }
        Err(e) => text_result(&Value::String(e), true, opts),
    }
}

/// `open`, with an isometric screenshot of the opened file when it is wanted; in Conjure mode with
/// compact model measurements.
fn open_file(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options) -> Value {
    let want_shot = match crate::conjure::auto_screenshot_wanted(a, opts) {
        Ok(w) => w,
        Err(e) => return text_result(&Value::String(format!("open: {e}")), true, opts),
    };
    match dispatch(b, "open", a) {
        Ok(mut v) => {
            if opts.conjure {
                if !v.is_object() {
                    v = json!({"result": v});
                }
                if let Ok(m) = exec(b, "inspect.measure", json!({})) {
                    v["measurements"] = measure_summary(m);
                }
            }
            let mut out = text_result(&v, false, opts);
            crate::conjure::attach_auto_screenshot(b, &mut out, want_shot);
            out
        }
        Err(e) => text_result(&Value::String(e), true, opts),
    }
}

/// `set_parameter`: when wanted, rolled back if the change breaks a feature, and with an isometric
/// screenshot (#45283). Both are on in Conjure mode, which also adds a `delta`.
fn set_parameter(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options) -> Value {
    let want_shot = match crate::conjure::auto_screenshot_wanted(a, opts) {
        Ok(w) => w,
        Err(e) => return text_result(&Value::String(format!("set_parameter: {e}")), true, opts),
    };
    let want_rollback = match crate::conjure::auto_rollback_wanted(a, opts) {
        Ok(w) => w,
        Err(e) => return text_result(&Value::String(format!("set_parameter: {e}")), true, opts),
    };
    let before = (opts.conjure || want_rollback).then(|| crate::step_delta::Snapshot::take(b));
    let mut cp = want_rollback.then(|| crate::conjure::take_rollback_point(b)).flatten();
    match dispatch(b, "set_parameter", a) {
        Ok(mut v) => {
            if let Some(ref mut rp) = cp {
                rp.mark_after_command(b);
            }
            if let Some(before) = &before {
                let d = crate::step_delta::delta(b, "parameters.change", before, &v);
                if want_rollback && let Some(mut rolled) = crate::conjure::validate_or_rollback(b, "parameters.change", cp.take(), &d, opts) {
                    crate::conjure::attach_auto_screenshot(b, &mut rolled, want_shot);
                    return rolled;
                }
                if opts.conjure {
                    if !v.is_object() {
                        v = json!({"result": v});
                    }
                    v["delta"] = d;
                }
            }
            let mut out = text_result(&v, false, opts);
            crate::conjure::attach_auto_screenshot(b, &mut out, want_shot);
            out
        }
        Err(e) => {
            if let Some(rp) = cp {
                crate::conjure::forget_internal_checkpoint(b, rp.checkpoint);
            }
            if !opts.conjure {
                return text_result(&Value::String(e), true, opts);
            }
            let mut out = crate::conjure::error_with_suggestion(b, "parameters.change", &e, opts);
            crate::conjure::attach_auto_screenshot(b, &mut out, want_shot);
            out
        }
    }
}

/// `execute`: one command, then its `expect` checked against the design.
fn execute(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let expect = match Expect::parse(a) {
        Ok(e) => e,
        Err(e) => return text_result(&Value::String(e), true, opts),
    };
    let delta = match crate::step_delta::wanted(a, opts.effective_step_mode()) {
        Ok(on) => on && str_arg(a, "command").is_some_and(crate::step_delta::applies_to),
        Err(e) => return text_result(&Value::String(e), true, opts),
    };
    let want_shot = match crate::conjure::auto_screenshot_wanted(a, opts) {
        Ok(on) => on,
        Err(e) => return text_result(&Value::String(e), true, opts),
    };
    let want_rollback = match crate::conjure::auto_rollback_wanted(a, opts) {
        Ok(on) => on,
        Err(e) => return text_result(&Value::String(e), true, opts),
    };
    let command = str_arg(a, "command").unwrap_or_default();
    let params = a.get("params").cloned().unwrap_or(Value::Null);
    let shot_eligible = want_shot && crate::conjure::should_auto_screenshot_command(command);
    let need_rollback = want_rollback && crate::conjure::should_auto_rollback(command) && crate::step_delta::applies_to(command);
    let before = (delta || need_rollback).then(|| crate::step_delta::Snapshot::take(b));
    let mut cp = need_rollback.then(|| crate::conjure::take_rollback_point(b)).flatten();
    let row = |outcome, expectation| crate::step_log::Row {
        tool: "execute",
        index: None,
        command,
        params: &params,
        outcome,
        expect: a.get("expect"),
        expectation,
    };
    match dispatch(b, "execute", a) {
        Ok(mut v) => {
            if let Some(ref mut rp) = cp {
                rp.mark_after_command(b);
            }
            let Some(before) = &before else {
                if let Some(rp) = cp {
                    crate::conjure::forget_internal_checkpoint(b, rp.checkpoint);
                }
                let mut out = with_expectation(b, v, expect, opts);
                crate::conjure::attach_auto_screenshot(b, &mut out, shot_eligible);
                return out;
            };
            let d = crate::step_delta::delta(b, command, before, &v);
            if need_rollback && let Some(mut rolled) = crate::conjure::validate_or_rollback(b, command, cp.take(), &d, opts) {
                if delta {
                    ctx.log_step(row(Ok(&d), None));
                }
                crate::conjure::attach_auto_screenshot(b, &mut rolled, want_shot);
                return rolled;
            } else if let Some(rp) = cp.take() {
                crate::conjure::forget_internal_checkpoint(b, rp.checkpoint);
            }
            if !delta {
                let mut out = with_expectation(b, v, expect, opts);
                crate::conjure::attach_auto_screenshot(b, &mut out, shot_eligible);
                return out;
            }
            let expectation = expect.as_ref().map(|e| evaluate_expect(b, e));
            ctx.log_step(row(Ok(&d), expectation.as_ref()));
            if !v.is_object() {
                v = json!({"result": v});
            }
            if opts.conjure {
                crate::conjure::check_silent_noop(command, &params, &mut v, &d);
            }
            v["delta"] = d;
            let mut out = match expectation {
                Some(x) => attach_expectation(v, x, false, opts),
                None => text_result(&v, false, opts),
            };
            crate::conjure::attach_auto_screenshot(b, &mut out, shot_eligible);
            out
        }
        Err(e) => {
            if let Some(rp) = cp {
                crate::conjure::forget_internal_checkpoint(b, rp.checkpoint);
            }
            if delta {
                ctx.log_step(row(Err(&e), None));
            }
            if opts.conjure {
                let mut out = crate::conjure::error_with_suggestion(b, command, &e, opts);
                crate::conjure::attach_auto_screenshot(b, &mut out, want_shot);
                out
            } else {
                text_result(&Value::String(e), true, opts)
            }
        }
    }
}

/// `call_command {id, params}`: the params checked against the command's schema, then the
/// command run as `execute` runs it, with a compact reply.
fn call_command(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let Some(id) = str_arg(a, "id") else {
        return text_result(&Value::String("`id` is required: a command id from find_commands (pass `id`, not `command`)".into()), true, opts);
    };
    let params = a.get("params").cloned().filter(Value::is_object).unwrap_or(json!({}));
    if let Some(why) = crate::find::refusal(id, &params) {
        let why = enrich_command_error(id, &params, why);
        if opts.conjure {
            let want_shot = crate::conjure::auto_screenshot_wanted(a, opts).unwrap_or(false);
            let mut out = crate::conjure::error_with_suggestion(b, id, &why, opts);
            crate::conjure::attach_auto_screenshot(b, &mut out, want_shot);
            return out;
        }
        return text_result(&Value::String(why), true, opts);
    }
    match a.get("wait_s").filter(|v| !v.is_null()).map(|v| v.as_f64().filter(|w| w.is_finite() && *w >= 0.0)) {
        None => {}
        Some(Some(wait)) if id == "render.status" => {
            if wait_for_render(b, &params, wait.min(RENDER_WAIT_MAX_S), ctx) {
                return text_result(&Value::String("cancelled: `call_command` was cancelled by client".into()), true, opts);
            }
        }
        Some(Some(_)) => {
            let id: String = id.chars().take(64).collect();
            return text_result(&Value::String(format!("`wait_s` waits for a render: it goes with render.status, not {id}")), true, opts);
        }
        Some(None) => return text_result(&Value::String("`wait_s` must be a number of seconds, 0 or more".into()), true, opts),
    }
    let mut call = Map::new();
    call.insert("command".into(), json!(id));
    call.insert("params".into(), params);
    call.insert("verbose".into(), json!(false));
    for key in ["delta", "screenshot", "auto_rollback"] {
        if let Some(v) = a.get(key) {
            call.insert(key.into(), v.clone());
        }
    }
    execute(b, &call, opts, ctx)
}

/// The longest `call_command {id: "render.status", wait_s}` waits, in seconds: well inside an MCP
/// client's own time limit for a call.
const RENDER_WAIT_MAX_S: f64 = 300.0;

/// How often a waiting `render.status` asks again.
const RENDER_WAIT_POLL: std::time::Duration = if cfg!(test) { std::time::Duration::from_millis(1) } else { std::time::Duration::from_millis(500) };

/// A `render.status` reply shows nothing left to wait for: the job it names has ended (completed,
/// cancelled or failed), or, asked with no job, the queue has nothing running or waiting and no
/// shot being prepared (`preparing`, present only while true: the claimed shot is in neither count).
fn render_settled(status: &Value) -> bool {
    match status.pointer("/progress/phase").and_then(Value::as_str) {
        Some(phase) => matches!(phase, "completed" | "cancelled" | "failed"),
        None => {
            ["/queue/running", "/queue/waiting"].iter().all(|k| status.pointer(k).and_then(Value::as_u64) == Some(0))
                && status.pointer("/queue/preparing").and_then(Value::as_bool) != Some(true)
        }
    }
}

/// `call_command {id: "render.status", wait_s}`: `render.status` never waits (it runs in the app),
/// so the server asks again every [`RENDER_WAIT_POLL`] until the render has ended, `wait_s` has
/// passed, the client cancels or a status fails, reporting progress as it goes (seconds waited of
/// `wait_s`, the phase and its count as the message). The caller then sends the status once more as
/// a plain call does, so the reply, an error included, is the one `render.status` gives. `true` when
/// the client cancelled: the caller answers as every cancelled tool call is answered.
fn wait_for_render(b: &mut dyn Backend, params: &Value, wait_s: f64, ctx: &CallContext) -> bool {
    let start = std::time::Instant::now();
    let end = start + std::time::Duration::from_secs_f64(wait_s);
    while !ctx.is_cancelled() {
        let Ok(status) = exec(b, "render.status", params.clone()) else { return false };
        if render_settled(&status) {
            return false;
        }
        let now = std::time::Instant::now();
        if now >= end {
            return false;
        }
        let phase = match status.get("progress") {
            Some(p) => format!(
                "{} {}/{}",
                p.get("phase").and_then(Value::as_str).unwrap_or("running"),
                p.get("done").and_then(Value::as_u64).unwrap_or(0),
                p.get("total").and_then(Value::as_u64).unwrap_or(0)
            ),
            None => format!(
                "queue: {} running, {} waiting",
                status.pointer("/queue/running").and_then(Value::as_u64).unwrap_or(0),
                status.pointer("/queue/waiting").and_then(Value::as_u64).unwrap_or(0)
            ),
        };
        ctx.report_progress((now - start).as_secs_f64(), Some(wait_s), Some(&phase));
        std::thread::sleep(RENDER_WAIT_POLL.min(end - now));
    }
    true
}

/// What `execute` or `batch` was told the design would measure once the call went through
/// (`expect`): the numbers an agent computes before building, compared by the server instead
/// of by hand after a separate `measure` call. Volume and body count hold whatever kernel
/// builds the design.
pub(crate) struct Expect {
    volume_mm3: Option<f64>,
    tol: f64,
    bodies: Option<u64>,
    bbox: Option<([f64; 3], [f64; 3])>,
}

impl Expect {
    /// The tool's `expect` argument: `None` when it was not given. A malformed one is refused
    /// before the call runs, so a typo never builds a design that then goes unchecked.
    pub(crate) fn parse(a: &Map<String, Value>) -> Result<Option<Expect>, String> {
        let Some(v) = a.get("expect").filter(|v| !v.is_null()) else { return Ok(None) };
        let Some(o) = v.as_object() else { return Err("expect: must be an object {volume_mm3?, tol?, bodies?, bbox?}".into()) };
        if let Some(k) = o.keys().find(|k| !["volume_mm3", "tol", "bodies", "bbox"].contains(&k.as_str())) {
            let k: String = k.chars().take(64).collect();
            return Err(format!("expect: unknown key `{k}`; its keys are: volume_mm3, tol, bodies, bbox"));
        }
        let number = |k: &str| -> Result<Option<f64>, String> {
            match o.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => v.as_f64().filter(|x| x.is_finite()).map(Some).ok_or_else(|| format!("expect: `{k}` must be a number")),
            }
        };
        let volume_mm3 = number("volume_mm3")?;
        if volume_mm3.is_some_and(|v| v < 0.0) {
            return Err("expect: `volume_mm3` must not be negative".into());
        }
        let tol = number("tol")?.unwrap_or(EXPECT_VOLUME_TOL);
        if tol < 0.0 {
            return Err("expect: `tol` must not be negative".into());
        }
        let bodies = match o.get("bodies") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_u64().ok_or("expect: `bodies` must be a whole number, 0 or more")?),
        };
        let bbox = match o.get("bbox") {
            None | Some(Value::Null) => None,
            Some(v) => Some(Self::parse_bbox(v)?),
        };
        if volume_mm3.is_none() && bodies.is_none() && bbox.is_none() {
            return Err("expect: nothing to check; give volume_mm3, bodies or bbox".into());
        }
        Ok(Some(Expect { volume_mm3, tol, bodies, bbox }))
    }

    fn parse_bbox(v: &Value) -> Result<([f64; 3], [f64; 3]), String> {
        let Some(o) = v.as_object() else { return Err("expect: `bbox` must be {min: [x,y,z], max: [x,y,z]} in mm".into()) };
        if let Some(k) = o.keys().find(|k| !["min", "max"].contains(&k.as_str())) {
            let k: String = k.chars().take(64).collect();
            return Err(format!("expect: unknown key `bbox.{k}`; its keys are: min, max"));
        }
        let corner = |k: &str| -> Result<[f64; 3], String> {
            let err = || format!("expect: `bbox.{k}` must be [x, y, z] in mm");
            let xyz = o.get(k).and_then(Value::as_array).filter(|a| a.len() == 3).ok_or_else(err)?;
            let mut c = [0.0; 3];
            for (slot, x) in c.iter_mut().zip(xyz) {
                *slot = x.as_f64().filter(|x| x.is_finite()).ok_or_else(err)?;
            }
            Ok(c)
        };
        let (min, max) = (corner("min")?, corner("max")?);
        if min.iter().zip(&max).any(|(lo, hi)| lo > hi) {
            return Err("expect: `bbox.min` must not exceed `bbox.max`".into());
        }
        Ok((min, max))
    }

    /// What was expected, for the reply.
    fn expected(&self) -> Value {
        let mut e = Map::new();
        if let Some(v) = self.volume_mm3 {
            e.insert("volume_mm3".into(), json!(v));
            e.insert("tol".into(), json!(self.tol));
        }
        if let Some(n) = self.bodies {
            e.insert("bodies".into(), json!(n));
        }
        if let Some((min, max)) = self.bbox {
            e.insert("bbox".into(), json!({"min": min, "max": max}));
        }
        Value::Object(e)
    }

    /// Measure the design (as the `measure` tool does) and compare: the reply's `expectation`
    /// (`ok`, `measured`, `expected`, `mismatch`).
    fn check(&self, b: &mut dyn Backend) -> Result<Value, String> {
        let m = exec(b, "inspect.measure", json!({}))?;
        let bodies = m["body_count"].as_u64().unwrap_or(0);
        let volume = m["total"]["volume_mm3"].as_f64();
        let bbox = m["bodies"].as_array().into_iter().flatten().filter_map(|body| corners(&body["bbox"])).reduce(|(lo, hi), (min, max)| {
            ([lo[0].min(min[0]), lo[1].min(min[1]), lo[2].min(min[2])], [hi[0].max(max[0]), hi[1].max(max[1]), hi[2].max(max[2])])
        });
        let mut mismatch: Vec<String> = Vec::new();
        if let Some(e) = self.volume_mm3 {
            match volume {
                Some(v) if (v - e).abs() <= self.tol * e.abs() => {}
                Some(v) => {
                    let pct = if e != 0.0 { format!(" ({:+.2} %)", (v - e) / e * 100.0) } else { String::new() };
                    mismatch.push(format!("volume: measured {}, expected {}{pct}", num(v), num(e)));
                }
                None => mismatch.push(format!("volume: not measured (no closed body), expected {}", num(e))),
            }
        }
        if let Some(e) = self.bodies
            && bodies != e
        {
            mismatch.push(format!("bodies: measured {bodies}, expected {e}"));
        }
        if let Some((emin, emax)) = self.bbox {
            let expected = format!("min {} max {}", xyz_text(emin), xyz_text(emax));
            match bbox {
                Some((min, max)) => {
                    let off: Vec<String> = [("min", min, emin), ("max", max, emax)]
                        .into_iter()
                        .flat_map(|(side, m, e)| {
                            ["x", "y", "z"]
                                .into_iter()
                                .zip(m)
                                .zip(e)
                                .filter(|&((_, m), e)| (m - e).abs() > EXPECT_BBOX_TOL_MM)
                                .map(move |((axis, m), e)| format!("{side} {axis} off by {} mm", num(m - e)))
                        })
                        .collect();
                    if !off.is_empty() {
                        mismatch.push(format!(
                            "bbox: measured min {} max {}, expected {expected} ({})",
                            xyz_text(min),
                            xyz_text(max),
                            off.join(", ")
                        ));
                    }
                }
                None => mismatch.push(format!("bbox: no body to measure, expected {expected}")),
            }
        }
        Ok(json!({
            "ok": mismatch.is_empty(),
            "measured": {"volume_mm3": volume, "bodies": bodies, "bbox": bbox.map(|(min, max)| json!({"min": min, "max": max}))},
            "expected": self.expected(),
            "mismatch": mismatch,
        }))
    }
}

/// `{min: [x,y,z], max: [x,y,z]}` as two corners.
fn corners(v: &Value) -> Option<([f64; 3], [f64; 3])> {
    let xyz = |k: &str| -> Option<[f64; 3]> {
        let a = v.get(k)?.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    };
    Some((xyz("min")?, xyz("max")?))
}

/// A number in a mismatch message: at most four decimals, no trailing zeros.
fn num(x: f64) -> String {
    let r = (x * 1e4).round() / 1e4;
    // `-0` for a coordinate a hair under zero would read as a sign error.
    format!("{}", if r == 0.0 { 0.0 } else { r })
}

fn xyz_text(c: [f64; 3]) -> String {
    format!("[{}, {}, {}]", num(c[0]), num(c[1]), num(c[2]))
}

pub(crate) fn evaluate_expect(b: &mut dyn Backend, expect: &Expect) -> Value {
    match expect.check(b) {
        Ok(e) => e,
        Err(e) => json!({"ok": false, "expected": expect.expected(), "mismatch": [format!("the design could not be measured: {e}")]}),
    }
}

fn attach_expectation(mut reply: Value, expectation: Value, dry_run_rolled_back: bool, opts: Options) -> Value {
    let mismatch: Vec<&str> = expectation["mismatch"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let note = (expectation["ok"] != true).then(|| {
        let tail = if dry_run_rolled_back {
            "The dry run was rolled back, so the design is unchanged."
        } else {
            "The design is kept as built: inspect it, then fix it (timeline.edit, undo) or carry on."
        };
        format!("expectation not met: {}. {tail}", mismatch.join("; "))
    });
    if !reply.is_object() {
        reply = json!({"result": reply});
    }
    reply["expectation"] = expectation;
    let Some(note) = note else { return text_result(&reply, false, opts) };
    let mut r = text_result(&reply, true, opts);
    if let Some(content) = r["content"].as_array_mut() {
        content.insert(0, json!({"type": "text", "text": note}));
    }
    r
}

/// A reply that went through, with its `expectation` when `expect` was given. A mismatch is a
/// tool error that names it first; the design stays as built (the agent decides what to do).
fn with_expectation(b: &mut dyn Backend, reply: Value, expect: Option<Expect>, opts: Options) -> Value {
    let Some(expect) = expect else { return text_result(&reply, false, opts) };
    let expectation = evaluate_expect(b, &expect);
    attach_expectation(reply, expectation, false, opts)
}

/// Enrich strict command errors with canonical parameter/command suggestions (zero input fuzzing).
pub(crate) fn enrich_command_error(command: &str, params: &Value, error: String) -> String {
    let obj = params.as_object();
    match command {
        "document.activate" if error.contains("unknown key `index`") || error.contains("unknown field `index`") => {
            return format!("{error}; use `document_id` (an open design's id from `document.list`, `document.revision`, or `file.new`), not `index`");
        }
        "appearance.assign" => {
            if !error.contains("preset name string") && obj.and_then(|o| o.get("appearance")).is_some_and(|v| !v.is_null() && !v.is_string()) {
                return format!(
                    "{error}; `appearance` must be a preset name string, not an object — pass `color`, `opacity`, and `pbr` ({{\"metallic\": ..., \"roughness\": ..., \"dielectric_ior\": 1.5}}) as top-level keys"
                );
            }
            if error.contains("give `bodies`, `faces` or `components`") && obj.is_some_and(|o| o.contains_key("body")) {
                return format!("{error} (use `bodies: [\"<name>\"]` to target a whole body; `body` only disambiguates `faces`)");
            }
            if error.contains("requires exactly metallic, roughness and dielectric_ior") {
                return format!(
                    "{error} (pass all three keys inside `pbr`, e.g. {{\"metallic\": 0.8, \"roughness\": 0.35, \"dielectric_ior\": 1.5}})"
                );
            }
        }
        "timeline.edit" if error.contains("`set` must be an object") || error.contains("unknown key") || error.contains("unknown field") => {
            return format!(
                "{error}; canonical shape is {{\"feature\": <id or name>, \"set\": {{<stored fields from timeline.inspect>}}}} (Cylinder uses `radius`, Extrude uses `extent: {{\"distance\": ...}}`, Box uses `corner`/`centred`)"
            );
        }
        "sketch.line" if error.contains("`points`") || error.contains("unknown key") => {
            return format!("{error}; pass `points: [[x0, y0], [x1, y1], ...]` (with optional `closed: true`), not `p0`/`p1` or `start`/`end`");
        }
        "sketch.constraint.fix" if error.contains("`entity`") || error.contains("unknown key `point`") => {
            return format!("{error}; pass `entity: \"<id>\"` or `entities: [\"<id>\", ...]`, not `point`");
        }
        "solid.cylinder"
            if error.contains("unknown key `center`") || error.contains("unknown key `position`") || error.contains("unknown key `origin`") =>
        {
            return format!("{error}; use `base: [x, y, z]` for the cylinder's bottom center in mm (and `operation: \"join\"|\"new\"|\"cut\"`)");
        }
        "solid.box" if error.contains("unknown key `size`") || (error.contains("`length`") && obj.is_some_and(|o| o.contains_key("size"))) => {
            return format!(
                "{error}; use `length`, `width`, `height` (not `size`), placed by `corner: [x, y, z]` (minimum corner, default origin) or `center: [x, y, z]` (centroid)"
            );
        }
        "solid.box" if error.contains("`center` must be a point") => {
            return format!("{error} (3D centroid in mm, e.g. `center: [0, 0, 5]`, not booleans)");
        }
        "sketch.constraint.horizontal" | "sketch.constraint.vertical" | "sketch.constraint.horizontal_vertical"
            if error.contains("unknown key `entity`")
                || error.contains("unknown key `entities`")
                || (error.contains("`line`") && obj.is_some_and(|o| o.contains_key("entity") || o.contains_key("entities"))) =>
        {
            return format!("{error}; pass `line: \"<curve_id>\"` or `points: [\"p1\", \"p2\"]`, not `entity`");
        }
        "solid.extrude" if error.contains("unknown operation `edit`") || error.contains("unknown operation `modify`") => {
            return format!(
                "{error}; to edit an existing feature in place, use `timeline.edit` with {{\"feature\": <id or name>, \"set\": {{\"extent\": {{\"distance\": <new>}}}}}}"
            );
        }
        "parameters.change"
            if error.contains("parameter namespace")
                || error.contains("parameter path")
                || error.contains("no parameter")
                || error.contains("not a valid parameter name") =>
        {
            if let Some((feature, field)) = obj
                .and_then(|o| o.get("name"))
                .and_then(Value::as_str)
                .and_then(|n| n.split_once('.'))
                .filter(|(feature, field)| !feature.is_empty() && !field.is_empty())
            {
                return format!(
                    "{error}; a feature's field (`{field}` on `{feature}`) is not a user parameter — run `timeline.inspect` {{\"feature\": \"{feature}\"}} to see its stored field names and update it with `timeline.edit` {{\"feature\": \"{feature}\", \"set\": {{...}}}} (e.g. Cylinder stores `radius`, Extrude stores `extent: {{\"distance\": ...}}`)"
                );
            }
        }
        _ => {}
    }
    if error.contains("unknown key ")
        && !error.contains("has an unknown key ")
        && !error.contains("valid keys:")
        && let Some(contract) = solidcraft_engine::find_command(command).and_then(|spec| spec.contract)
    {
        let keys = solidcraft_engine::schema::schema_keys(&contract.input_schema().to_value());
        if !keys.is_empty() {
            let shown: Vec<&str> = keys.iter().take(20).map(String::as_str).collect();
            let extra = keys.len().saturating_sub(shown.len());
            return if extra > 0 {
                format!("{error}; valid keys: {}, ... (+{extra} more)", shown.join(", "))
            } else {
                format!("{error}; valid keys: {}", shown.join(", "))
            };
        }
    }
    error
}

/// When `body_topology` fails with `no body \`...\``, list existing bodies so callers immediately
/// see the canonical body name (or know the design currently has no bodies).
fn enrich_missing_body_error(b: &mut dyn Backend, error: String) -> String {
    if !error.contains("no body `") {
        return error;
    }
    let Ok(m) = b.call("engine.execute", json!({"command": "inspect.measure", "params": {"names_only": true}})) else {
        return error;
    };
    let names: Vec<&str> = m["bodies"].as_array().into_iter().flatten().filter_map(|row| row["name"].as_str()).collect();
    if names.is_empty() {
        format!("{error} (the design currently has no bodies)")
    } else {
        let shown: Vec<String> = names.iter().take(10).map(|n| format!("`{n}`")).collect();
        let more = names.len().saturating_sub(10);
        if more > 0 {
            format!("{error} (existing bodies: {}, +{more} more)", shown.join(", "))
        } else {
            format!("{error} (existing bodies: {})", shown.join(", "))
        }
    }
}

pub(crate) fn exec(b: &mut dyn Backend, command: &str, params: Value) -> Result<Value, String> {
    b.call("engine.execute", json!({"command": command, "params": params}))
        .map_err(|error| enrich_command_error(command, &params, command_error(command, error)))
}

/// [`exec`], for a step the caller takes back when it is a `dry_run`: the app then leaves alone what
/// going back to a checkpoint does not cover, the user's recent library entries. An app that does
/// not know the field runs the step as before.
pub(crate) fn exec_step(b: &mut dyn Backend, command: &str, params: Value, dry_run: bool) -> Result<Value, String> {
    if !dry_run || b.in_process() {
        return exec(b, command, params);
    }
    b.call("engine.execute", json!({"command": command, "params": params, "dry_run": true}))
        .map_err(|error| enrich_command_error(command, &params, command_error(command, error)))
}

/// Enrich an unknown-id error without retrying or changing the command that was requested.
fn command_error(command: &str, error: String) -> String {
    if !error.starts_with(&format!("unknown command `{command}`")) {
        return error;
    }
    // Bound the quadratic comparison work, including for direct callers without a line cap.
    if command.len() > 128 {
        return error;
    }
    let raw_id = command.split(['{', '(']).next().unwrap_or(command).trim();
    let id = raw_id.strip_prefix("solidcraft.").or_else(|| raw_id.strip_prefix("SolidCraft.")).unwrap_or(raw_id);
    // An id that is exactly a registered tool name confuses the two namespaces: name the
    // distinction and its recovery instead of offering unrelated closest-command suggestions.
    if raw_id == command.trim() && is_tool_name(id) {
        return tool_name_error(raw_id, id);
    }
    let packed = raw_id != command.trim();
    let normalize = |s: &str| s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect::<String>();
    let normalized = normalize(id);
    if normalized.is_empty() {
        return error;
    }
    let near = (normalized.len() / 4).max(2);
    let verb = id.rsplit(['.', ' ', '-']).find(|s| !s.is_empty());
    let words: Vec<_> = id.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect();
    let primary_verbs = ["assign", "set", "create", "add", "edit", "apply", "new"];
    let mut closest: Vec<_> = solidcraft_engine::command_specs()
        .into_iter()
        .filter_map(|spec| {
            let candidate = normalize(spec.id);
            let distance = command_distance(&normalized, &candidate);
            let cand_words: Vec<&str> = spec.id.split(['.', '_']).filter(|w| !w.is_empty()).collect();
            let shared = cand_words.iter().filter(|word| words.iter().any(|w| w.eq_ignore_ascii_case(word))).count();
            let last_seg = spec.id.rsplit('.').next();
            let first_seg = spec.id.split('.').next();
            let exact_verb = verb.is_some_and(|v| last_seg.is_some_and(|cand_verb| cand_verb.eq_ignore_ascii_case(v)));
            let subword_verb = verb.is_some_and(|v| last_seg.is_some_and(|cand_verb| cand_verb.split('_').any(|part| part.eq_ignore_ascii_case(v))));
            let dot_prefix =
                id.len() > spec.id.len() && id.as_bytes().get(spec.id.len()) == Some(&b'.') && id[..spec.id.len()].eq_ignore_ascii_case(spec.id);
            let ns_primary = verb.is_some_and(|v| {
                first_seg.is_some_and(|ns| ns.eq_ignore_ascii_case(v) || v.split('_').any(|part| ns.eq_ignore_ascii_case(part)))
                    && last_seg.is_some_and(|cv| primary_verbs.iter().any(|pv| cv.eq_ignore_ascii_case(pv)))
            });
            let cad_synonym = (spec.id == "timeline.edit"
                && words.iter().any(|w| w.eq_ignore_ascii_case("feature") || w.eq_ignore_ascii_case("timeline"))
                && words.iter().any(|w| w.eq_ignore_ascii_case("update") || w.eq_ignore_ascii_case("edit") || w.eq_ignore_ascii_case("modify")))
                || (spec.id == "appearance.assign"
                    && (words.iter().any(|w| w.eq_ignore_ascii_case("appearance"))
                        || (words.iter().any(|w| w.eq_ignore_ascii_case("color"))
                            && !words.iter().any(|w| w.eq_ignore_ascii_case("sketch") || w.eq_ignore_ascii_case("component"))))
                    && words.iter().any(|w| w.eq_ignore_ascii_case("set") || w.eq_ignore_ascii_case("assign") || w.eq_ignore_ascii_case("apply")))
                || (spec.id == "material.assign"
                    && words.iter().any(|w| w.eq_ignore_ascii_case("material"))
                    && words.iter().any(|w| w.eq_ignore_ascii_case("set") || w.eq_ignore_ascii_case("assign") || w.eq_ignore_ascii_case("apply")))
                || (spec.id == "solid.combine"
                    && !words
                        .iter()
                        .any(|w| w.eq_ignore_ascii_case("sketch") || w.eq_ignore_ascii_case("surface") || w.eq_ignore_ascii_case("curve"))
                    && words.iter().any(|w| {
                        w.eq_ignore_ascii_case("fuse")
                            || w.eq_ignore_ascii_case("union")
                            || w.eq_ignore_ascii_case("boolean")
                            || w.eq_ignore_ascii_case("subtract")
                            || w.eq_ignore_ascii_case("intersect")
                    }))
                || (spec.id == "solid.move"
                    && words.iter().any(|w| w.eq_ignore_ascii_case("translate") || w.eq_ignore_ascii_case("move"))
                    && words.iter().any(|w| w.eq_ignore_ascii_case("solid") || w.eq_ignore_ascii_case("body")));
            let alternative = solidcraft_engine::cmd::command_verb_alternative(id, spec.id) || cad_synonym;
            (alternative || dot_prefix || ns_primary || distance <= near || exact_verb || subword_verb || shared > 0).then_some((
                normalized != candidate,
                !alternative,
                !dot_prefix,
                !ns_primary,
                distance > near,
                !exact_verb,
                !subword_verb,
                distance,
                std::cmp::Reverse(shared),
                spec.id,
            ))
        })
        .collect();
    closest.sort_unstable();
    let hints: Vec<_> = closest.iter().take(3).map(|t| format!("`{}`", t.9)).collect();
    let mut message = format!("unknown command `{command}`");
    if !hints.is_empty() {
        message.push_str(&format!("; closest: {}", hints.join(", ")));
    }
    if packed {
        message.push_str("; command ids have no parameters; pass them in `params`");
    }
    message
}

/// Whether `name` is exactly a registered MCP tool name, read from the tool definitions
/// themselves so the two namespaces can never drift apart.
fn is_tool_name(name: &str) -> bool {
    tool_definitions().iter().any(|t| t["name"].as_str() == Some(name))
}

/// The reply when a rejected command id is exactly a tool name: the recovery belongs to the
/// tool namespace, not to a typo's closest-command suggestions. A tool that stands for one
/// engine command (`undo` is `edit.undo`) names that command id.
fn tool_name_error(requested: &str, tool: &str) -> String {
    match solidcraft_engine::agent_tools::tool_command(tool) {
        Some(command) => format!(
            "unknown command `{requested}`: `{tool}` is an MCP tool, not an engine command id. Its engine command id is `{command}` (describe_command {{\"id\": \"{command}\"}} gives its parameters), or call the `{tool}` tool itself."
        ),
        None => format!(
            "unknown command `{requested}`: `{tool}` is an MCP tool, not an engine command id. Use MCP tools/list for its tool schema, or list_commands for engine command ids."
        ),
    }
}

/// A `describe_command` rejection of an unknown id gets the same namespace hint or closest-command
/// suggestions as `execute` (`command_error`), formatted with `did you mean`.
fn describe_error(id: &str, error: String) -> String {
    let prefix = format!("unknown command `{id}`");
    if error.starts_with(&prefix) {
        let enriched = command_error(id, error);
        if let Some(after) = enriched.strip_prefix(&prefix)
            && let Some(rest) = after.strip_prefix("; closest: ")
        {
            return match rest.split_once("; ") {
                Some((hints, tail)) => {
                    let tail = if tail.starts_with("command ids have no parameters") { "pass only the command id in `id`" } else { tail };
                    format!("{prefix} (did you mean {hints}?); {tail}")
                }
                None => format!("{prefix} (did you mean {rest}?)"),
            };
        }
        return enriched;
    }
    error
}

fn command_distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (1..=b.len()).collect();
    for (i, ca) in a.bytes().enumerate() {
        let mut diagonal = i;
        let mut left = i + 1;
        for (cell, cb) in row.iter_mut().zip(b.bytes()) {
            let next = (diagonal + usize::from(ca != cb)).min(*cell + 1).min(left + 1);
            diagonal = *cell;
            *cell = next;
            left = next;
        }
    }
    row.last().copied().unwrap_or(a.len())
}

/// The `camera` of `screenshot`: the keys of `view.apply`'s camera (the engine's
/// `apply_camera_schema`, which `find_commands` gives in full), described in one sentence, as
/// the tool listing has room for. `view.apply` checks the camera.
fn screenshot_camera_schema() -> Value {
    let point = json!({"type": "array", "items": {"type": "number"}});
    let number = json!({"type": "number"});
    json!({
        "type": "object",
        "description": "Look from this camera instead of `view`: {eye, target, up?} in world mm, \
            or {target, yaw, pitch, distance} in radians, not degrees (yaw 0 looks along +Y, π/2 along +X; pitch π/2 is Top); \
            fov? radians, 0 orthographic",
        "properties": {"eye": {"description": "The point the camera looks from in world mm."}, "target": point, "up": point,
            "yaw": number, "pitch": number, "distance": number, "fov": number, "roll": number},
        "if": {"required": ["target", "yaw", "pitch", "distance"]},
        "else": {"properties": {"eye": point}},
    })
}

/// The properties of the `open` tool: `own`, and the KiCad board options, which are `doc.open`'s
/// own (the engine's `kicad_open_properties`, not a copy).
fn open_properties(mut own: Value) -> Value {
    if let Some(map) = own.as_object_mut() {
        map.extend(solidcraft_engine::schema::file::kicad_open_properties());
    }
    own
}

/// The arguments of `open` that `doc.open` takes.
fn open_params(a: &Map<String, Value>) -> Value {
    let keys: Vec<&str> = ["path", "new_tab", "up", "names", "geometry"]
        .into_iter()
        .chain(solidcraft_engine::schema::file::KICAD_OPEN_OPTIONS.iter().copied())
        .collect();
    pick(a, &keys)
}

fn pick(a: &Map<String, Value>, keys: &[&str]) -> Value {
    Value::Object(keys.iter().filter_map(|k| a.get(*k).filter(|v| !v.is_null()).map(|v| (k.to_string(), v.clone()))).collect())
}

fn str_arg<'a>(a: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str)
}

/// Preserve present region keys, even null, for validation by the engine.
fn measure_region_params(a: &Map<String, Value>) -> Value {
    Value::Object(["within", "mode"].iter().filter_map(|k| a.get(*k).map(|v| (k.to_string(), v.clone()))).collect())
}

/// `measure`'s arguments with `items`; counting and paging go along for the engine to refuse.
fn measure_items_params(a: &Map<String, Value>, items: &Value) -> Value {
    let mut p = measure_region_params(a);
    for key in ["count_only", "limit", "offset"] {
        if let Some(v) = a.get(key).filter(|v| !v.is_null()) {
            p[key] = v.clone();
        }
    }
    p["items"] = items.clone();
    p
}

/// `measure`'s arguments (without `items`) as `inspect.measure` takes them.
fn measure_params(a: &Map<String, Value>) -> Value {
    let mut p = measure_region_params(a);
    for key in ["names_only", "count_only", "limit", "offset"] {
        if let Some(v) = a.get(key).filter(|v| !v.is_null()) {
            p[key] = v.clone();
        }
    }
    if let Some(body) = str_arg(a, "body") {
        p["bodies"] = json!([body]);
    }
    p
}

/// `inspect_design`'s arguments as `document.inspect` takes them: `measure`, and `keys` only when
/// given, so an app from before them is asked as it always was.
fn inspect_params(a: &Map<String, Value>, measure: bool, keys: &[&str]) -> Value {
    let mut p = pick(a, keys);
    p["measure"] = json!(measure);
    p
}

/// `summary` narrows measured bodies; a `names_only` or `count_only` reply has nothing to narrow.
fn measure_summary_wanted(a: &Map<String, Value>) -> bool {
    let flag = |k: &str| a.get(k).and_then(Value::as_bool).unwrap_or(false);
    flag("summary") && !flag("names_only") && !flag("count_only")
}

fn dispatch(b: &mut dyn Backend, name: &str, a: &Map<String, Value>) -> Result<Value, String> {
    match name {
        "version" => {
            let info = b.call("ui.help", json!({}))?;
            let version = info.get("version").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or("SolidCraft did not report a version")?;
            let commit = match info.get("commit") {
                None | Some(Value::Null) => "unknown",
                Some(Value::String(s)) if !s.is_empty() => s,
                _ => return Err("SolidCraft reported an invalid source commit".into()),
            };
            // Auto may have discovered the app while making this call.
            Ok(json!({"version": version, "commit": commit, "mode": if b.has_ui() { "app" } else { "headless" }}))
        }
        "list_commands" => {
            let query = CommandQuery::parse(a)?;
            let all = b.call("engine.commands", json!({}))?;
            let narrowed = query.apply(all);
            if query.fields.as_deref() == Some(&["id".to_string()])
                && let Ok(compact_json) = serde_json::to_string(&narrowed)
            {
                return Ok(Value::String(compact_json));
            }
            Ok(narrowed)
        }
        "describe_command" => {
            let id = str_arg(a, "id").ok_or("`id` is required (pass `id`, not `command`)")?;
            let full_schemas = a.get("schemas").and_then(Value::as_bool).unwrap_or(false);
            // The engine rejects the requested id inside its own error, so the tool-name
            // hint must inspect the `id`, not the outer `engine.describe` command `exec` sees.
            let reply = exec(b, "engine.describe", json!({"command": id})).map_err(|e| describe_error(id, e))?;
            Ok(if full_schemas { reply } else { compact_describe(id, reply) })
        }
        "execute" => {
            let id = str_arg(a, "command").ok_or("`command` is required")?;
            let v = exec(b, id, a.get("params").cloned().filter(Value::is_object).unwrap_or(json!({})))?;
            Ok(if a.get("verbose").and_then(Value::as_bool).unwrap_or(true) { v } else { compact(v) })
        }
        "inspect_design" => {
            let measure = a.get("measure").and_then(Value::as_bool).unwrap_or(true);
            let params = inspect_params(a, measure, &["timeline", "bodies", "limit", "offset"]);
            inspect_words(&params, false)?;
            joints_word(a)?;
            let mut d = b.call("document.inspect", params)?;
            if a.get("sketches").and_then(Value::as_bool).unwrap_or(true) {
                let ids: Vec<Value> = d["sketches"].as_array().map(|v| v.iter().map(|s| s["id"].clone()).collect()).unwrap_or_default();
                let full: Vec<Value> = ids
                    .into_iter()
                    .map(|id| exec(b, "sketch.inspect", json!({"sketch": id.clone()})).unwrap_or_else(|e| json!({"id": id, "error": e})))
                    .collect();
                d["sketches"] = Value::Array(full);
            }
            design_joints(b, a, &mut d);
            Ok(d)
        }
        "pending" => pending(b),
        "measure" => {
            if let Some(items) = a.get("items") {
                return exec(b, "inspect.measure", measure_items_params(a, items));
            }
            let want_summary = measure_summary_wanted(a);
            let mut params = measure_params(a);
            let target = if let Some(active) = b.batch_backend() { active } else { b };
            if want_summary && target.in_process() {
                params["summary"] = json!(true);
                return exec(target, "inspect.measure", params);
            }
            let m = exec(target, "inspect.measure", params)?;
            Ok(if want_summary { measure_summary(m) } else { m })
        }
        "body_topology" => {
            let p = pick(a, &["body"]);
            let normal_filter = a.get("face_normal").filter(|v| !v.is_null());
            let length_filter = a.get("edges").filter(|v| !v.is_null());
            if normal_filter.is_some() && a.get("faces").is_some_and(|v| !v.is_null()) {
                return Err("face_normal cannot be combined with faces".into());
            }
            if normal_filter.is_none() && length_filter.is_none() {
                let edges = exec(b, "model.edges", p.clone()).map_err(|e| enrich_missing_body_error(b, e))?;
                let faces = exec(b, "model.faces", p).map_err(|e| enrich_missing_body_error(b, e))?;
                return Ok(match str_arg(a, "faces") {
                    Some("cylinders") => json!({"body": a.get("body"), "cylinders": topology_cylinders(&faces["faces"], &edges["edges"])}),
                    _ => json!({"body": a.get("body"), "edges": edges["edges"], "faces": faces["faces"]}),
                });
            }
            if str_arg(a, "faces") == Some("cylinders") {
                return Err("cylinders cannot be combined with an edge length filter".into());
            }
            let mut result = json!({"body": a.get("body")});
            if let Some(filter) = normal_filter {
                let normal = xyz(filter).ok_or("face_normal must have three finite coordinates")?;
                let cosine = solidcraft_engine::kernel::direction_cosine;
                if cosine(normal, normal).is_none() {
                    return Err("normal must be a nonzero vector".into());
                }
                let faces = exec(b, "model.faces", p.clone()).map_err(|e| enrich_missing_body_error(b, e))?;
                result["faces"] = faces["faces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|f| xyz(&f["plane_normal"]).and_then(|v| cosine(v, normal)).is_some_and(|d| d >= 1.0 - 1e-6))
                    .cloned()
                    .collect::<Vec<Value>>()
                    .into();
            } else if str_arg(a, "faces") == Some("all") {
                let faces = exec(b, "model.faces", p.clone()).map_err(|e| enrich_missing_body_error(b, e))?;
                result["faces"] = faces["faces"].clone();
            }
            if let Some(filter) = length_filter {
                let fields = filter.as_object().ok_or("edges must be a length range")?;
                if fields.is_empty() || fields.keys().any(|k| k != "min_length" && k != "max_length") {
                    return Err("edges needs min_length, max_length, or both".into());
                }
                let bound = |key: &str, default: f64| -> Result<f64, String> {
                    fields.get(key).map_or(Ok(default), |value| {
                        value.as_f64().filter(|n| n.is_finite() && *n >= 0.0).ok_or_else(|| format!("{key} must be a finite nonnegative length"))
                    })
                };
                let min = bound("min_length", 0.0)?;
                let max = bound("max_length", f64::INFINITY)?;
                if min > max {
                    return Err("min_length must not exceed max_length".into());
                }
                let edges = exec(b, "model.edges", p).map_err(|e| enrich_missing_body_error(b, e))?;
                result["edges"] = edges["edges"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| e["length"].as_f64().is_some_and(|length| length >= min && length <= max))
                    .cloned()
                    .collect::<Vec<Value>>()
                    .into();
            }
            Ok(result)
        }
        "set_parameter" => {
            let mut p = pick(a, &["name", "unit", "comment"]);
            p["expression"] = parameter_value(a)?;
            exec(b, "parameters.change", p)
        }
        "export" => exec(
            b,
            "file.export",
            pick(
                a,
                &[
                    "path",
                    "format",
                    "bodies",
                    "writer",
                    "quality",
                    "chord",
                    "lay_on_print_faces",
                    "side_by_side",
                    "mesh_prefix",
                    "place_meshes",
                    "effort",
                    "velocity",
                    "face_ids",
                    "hierarchy",
                    "instance_suffix",
                    "sketch_curves",
                    "sketch_curves_only",
                    "mimic",
                    "images",
                    "physics",
                    "render_setup",
                    "purpose",
                    "exact_brep",
                    "name",
                    "static",
                    "gravity",
                    "mesh_uris",
                    "model_uris",
                    "simple_collisions",
                    "expand_linked",
                    "pose",
                    "kinematics",
                    "floating_base",
                    "physics_scene",
                    "couplings",
                    "follower_margin",
                    "link_names",
                    "self_collision",
                    "read_back",
                    "base_frame",
                    "tendons",
                ],
            ),
        ),
        "crash_reports" => match a.get("id") {
            Some(_) => exec(b, "diagnostics.crash_report", pick(a, &["id"])),
            None => exec(b, "diagnostics.crash_reports", pick(a, &["limit"])),
        },
        "skill_reference" => crate::skill_reference::read(a),
        "running" => b.call("control.running", json!({})),
        "cancel" => b.call("control.cancel", pick(a, &["connection", "id"])),
        "documents" => {
            if !b.has_ui() {
                return Err("documents: needs the desktop app (headless has no design tabs)".into());
            }
            let mut params = json!({});
            if let Some(action) = str_arg(a, "action") {
                params["action"] = json!(action);
            }
            if let Some(index) = a.get("index") {
                params["index"] = index.clone();
            }
            if let Some(force) = a.get("force") {
                params["force"] = force.clone();
            }
            if str_arg(a, "action") == Some("close") {
                params["ask"] = json!(false);
            }
            b.call("ui.documents", params)
        }
        "quit_app" => {
            if !b.has_ui() {
                return Err("quit_app: needs the desktop app (headless has no app window to quit)".into());
            }
            let mut params = json!({});
            if let Some(force) = a.get("force") {
                params["force"] = force.clone();
            }
            params["ask"] = json!(false);
            b.call("app.quit", params)
        }
        "preferences" => {
            if !b.has_ui() {
                return Err("preferences: needs the desktop app (headless has no preferences window)".into());
            }
            if let Some(key) = a.keys().find(|key| !AGENT_PREFERENCES.contains(&key.as_str())) {
                return Err(format!(
                    "preferences: `{key}` cannot be read or set from an AI client; the preferences this tool can set are {}",
                    AGENT_PREFERENCES.join(", ")
                ));
            }
            let mut reply = b.call("ui.prefs", Value::Object(a.clone()))?;
            // Read back only the same settings: the full reply also names plugin grants, file paths and the signing key.
            if let Some(all) = reply.as_object_mut() {
                all.retain(|key, _| AGENT_PREFERENCES.contains(&key.as_str()));
            }
            Ok(reply)
        }
        "agent_cursor" => {
            if !b.has_ui() {
                return Err("agent_cursor: needs the desktop app (headless has no window to show a cursor in)".into());
            }
            let mut params = json!({});
            for key in ["show", "speed", "follow_camera"] {
                if let Some(value) = a.get(key) {
                    params[key] = value.clone();
                }
            }
            b.call("ui.agent_cursor", params)
        }
        "assistant_list" | "assistant_read" | "assistant_send" | "assistant_stop" | "assistant_reset" | "assistant_wait" => assistant(b, name, a),
        "undo" => exec(b, "edit.undo", json!({})),
        "redo" => exec(b, "edit.redo", json!({})),
        "new_design" => exec(b, "file.new", pick(a, &["name", "new_tab"])),
        "open" => exec(b, "doc.open", open_params(a)),
        "save" => exec(b, "file.save", pick(a, &["path", "format", "cache", "overwrite", "also_export"])),
        other => Err(format!("unknown tool `{other}`")),
    }
}

/// `assistant_list`, `assistant_read`, `assistant_send`, `assistant_stop`, `assistant_reset` and
/// `assistant_wait` (#23624, #24085): the desktop app's per-tab Assistant, over the `assistant.*`
/// control methods. They are the app's own, so a headless session says so at once;
/// `assistant_send`, `assistant_stop` and `assistant_reset` are never sent twice (see `Remote`).
fn assistant(b: &mut dyn Backend, tool: &str, a: &Map<String, Value>) -> Result<Value, String> {
    if !b.has_ui() {
        return Err(format!("{tool}: needs the desktop app (headless has no design tabs, so no per-tab Assistant)"));
    }
    let (method, keys): (&str, &[&str]) = match tool {
        "assistant_list" => ("assistant.list", &[]),
        "assistant_read" => ("assistant.read", &["document", "since", "limit", "summary_only", "include_model_summary"]),
        "assistant_send" => ("assistant.send", &["prompt", "document"]),
        "assistant_reset" => ("assistant.reset", &["document", "agent"]),
        "assistant_wait" => ("assistant.wait", &["document", "documents", "since", "timeout_ms", "limit", "summary_only", "include_model_summary"]),
        _ => ("assistant.stop", &["document"]),
    };
    if tool == "assistant_send" && str_arg(a, "prompt").is_none_or(|p| p.trim().is_empty()) {
        return Err("assistant_send: `prompt` must be a non-empty string".into());
    }
    if tool == "assistant_reset" && a.get("agent").is_some_and(|v| !v.is_null()) && str_arg(a, "agent").is_none_or(|s| s.trim().is_empty()) {
        return Err("assistant_reset: `agent` must be a non-empty string".into());
    }
    if tool == "assistant_wait" {
        let has = |k: &str| a.get(k).is_some_and(|v| !v.is_null());
        if has("document") && has("documents") {
            return Err("assistant_wait: give either `document` or `documents`, not both".into());
        }
        if has("documents") && has("since") {
            return Err("assistant_wait: `since` cannot be combined with `documents`".into());
        }
        if a.get("timeout_ms").and_then(Value::as_u64).is_some_and(|ms| ms > 120_000) {
            return Err("assistant_wait: `timeout_ms` must be at most 120000".into());
        }
    }
    b.call(method, pick(a, keys))
}

/// The command catalog filtered by a case-insensitive substring of id, label, panel or tab
/// (`list_commands`; not the parameter docs, which name other commands, #269).
/// The keys of a `list_commands` entry, which `fields` may keep.
const COMMAND_FIELDS: &[&str] = &["id", "label", "tab", "panel", "ribbon", "icon", "shortcut", "params", "enabled", "disabled_reason", "planned"];

/// How `list_commands` narrows the catalog (#11726): which commands, which keys of each, and
/// which page. An unfiltered call with neither `compact` nor `fields` defaults to id-only entries;
/// pass `compact: false` (or a filter/prefix/panel/page) for full catalog entries.
#[derive(Clone, Debug, Default, PartialEq)]
struct CommandQuery {
    filter: Option<String>,
    prefix: Option<String>,
    panel: Option<String>,
    fields: Option<Vec<String>>,
    limit: Option<usize>,
    offset: Option<usize>,
}

impl CommandQuery {
    fn parse(a: &Map<String, Value>) -> Result<Self, String> {
        let text = |k: &str| -> Result<Option<String>, String> {
            match a.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.to_lowercase()).filter(|s| !s.is_empty())),
                Some(_) => Err(format!("`{k}` must be a string")),
            }
        };
        let count = |k: &str, least: u64| -> Result<Option<usize>, String> {
            match a.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => v
                    .as_u64()
                    .filter(|n| *n >= least)
                    .map(|n| Some(usize::try_from(n).unwrap_or(usize::MAX)))
                    .ok_or_else(|| format!("`{k}` must be a whole number of at least {least}")),
            }
        };
        let filter = text("filter")?;
        let prefix = text("prefix")?;
        let panel = text("panel")?;
        let limit = count("limit", 1)?;
        let offset = count("offset", 0)?;
        let explicit_compact = match a.get("compact") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_bool().ok_or("`compact` must be true or false")?),
        };
        let unfiltered = filter.is_none() && prefix.is_none() && panel.is_none() && limit.is_none() && offset.is_none();
        let fields = match a.get("fields") {
            None | Some(Value::Null) => match explicit_compact {
                Some(true) => Some(vec!["id".to_string(), "label".to_string()]),
                Some(false) => None,
                // Unfiltered catalog defaults to compact `{id}` list (~37 KB instead of ~800 KB);
                // pass `compact: false` or `filter`/`prefix`/`panel`/`limit` for full entries.
                None if unfiltered => Some(vec!["id".to_string()]),
                None => None,
            },
            Some(Value::Array(v)) => {
                let mut keep = Vec::new();
                for f in v {
                    let name = f.as_str().filter(|n| COMMAND_FIELDS.contains(n)).ok_or_else(|| {
                        let shown: String = f.to_string().chars().take(64).collect();
                        format!("`fields` takes the entry keys {}; not {shown}", COMMAND_FIELDS.join(", "))
                    })?;
                    if !keep.iter().any(|k| k == name) {
                        keep.push(name.to_string());
                    }
                }
                Some(keep)
            }
            Some(_) => return Err("`fields` must be a list of entry keys".into()),
        };
        Ok(Self { filter, prefix, panel, fields, limit, offset })
    }

    fn matches(&self, c: &Value) -> bool {
        let field = |k: &str| c.get(k).and_then(Value::as_str).map(str::to_lowercase).unwrap_or_default();
        self.filter.as_ref().is_none_or(|f| ["id", "label", "panel", "tab"].iter().any(|k| field(k).contains(f.as_str())))
            && self.prefix.as_ref().is_none_or(|p| field("id").starts_with(p.as_str()))
            && self.panel.as_ref().is_none_or(|p| field("panel") == *p || field("tab") == *p)
    }

    /// The catalog narrowed: a list, or `{commands, total, offset, next_offset}` when paged.
    fn apply(&self, all: Value) -> Value {
        let Value::Array(all) = all else { return all };
        let hits: Vec<Value> = all.into_iter().filter(|c| self.matches(c)).collect();
        let total = hits.len();
        let offset = self.offset.unwrap_or(0).min(total);
        let take = self.limit.unwrap_or(usize::MAX);
        let page: Vec<Value> = hits
            .into_iter()
            .skip(offset)
            .take(take)
            .map(|c| match (&self.fields, c) {
                (Some(keep), Value::Object(m)) => Value::Object(m.into_iter().filter(|(k, _)| keep.contains(k)).collect()),
                (_, c) => c,
            })
            .collect();
        if self.limit.is_none() && self.offset.is_none() {
            return Value::Array(page);
        }
        let end = offset + page.len();
        json!({"commands": page, "total": total, "offset": offset, "next_offset": (end < total).then_some(end)})
    }
}

/// `pending`: the end of a request still running when its call returned (bridged only; a
/// headless session runs every request to its end).
fn pending(b: &mut dyn Backend) -> Result<Value, String> {
    let p = b.call("control.pending", json!({}))?;
    let what = p.get("pending").cloned().unwrap_or(Value::Null);
    if what.is_null() {
        return Ok(json!({"pending": null, "note": "nothing is running"}));
    }
    let name = what.as_str().unwrap_or("the request").to_string();
    if p.get("cancelled").and_then(Value::as_bool) == Some(true) {
        return Err(format!("cancelled: {name} was cancelled by client"));
    }
    if p.get("lost").and_then(Value::as_bool) == Some(true) {
        return Err(format!(
            "the connection to the app was lost while {name} was running, and its result with it: inspect the design (inspect_design) \
             to see whether it applied before sending it again"
        ));
    }
    if p.get("done").and_then(Value::as_bool) == Some(true) {
        let reply = p.get("reply").cloned().unwrap_or(Value::Null);
        return match reply.get("ok").and_then(Value::as_bool) {
            Some(true) => Ok(json!({"pending": what, "done": true, "result": reply.get("result").cloned().unwrap_or(Value::Null)})),
            _ => Err(format!("{name} failed: {}", reply.get("error").and_then(Value::as_str).unwrap_or("no reply"))),
        };
    }
    Ok(json!({"pending": what, "done": false, "running_s": p.get("running_s"), "note": "still running: call pending again to keep waiting"}))
}

/// Replace raw JSON Schemas in an `engine.describe` reply with a compact typed signature unless
/// the caller opted into `schemas: true`.
fn compact_describe(id: &str, mut reply: Value) -> Value {
    if let Some(spec) = solidcraft_engine::find_command(id)
        && let Some(obj) = reply.as_object_mut()
    {
        let sig_entry = crate::find::entry(spec, false);
        if let Some(sig_in) = sig_entry.get("input") {
            obj.insert("input".into(), sig_in.clone());
        }
        if let Some(sig_types) = sig_entry.get("types") {
            obj.insert("types".into(), sig_types.clone());
        }
        obj.remove("output");
    }
    reply
}

/// How a tool step's result is cut down to what the tool itself would reply.
enum Narrow {
    /// A `list_commands` step's catalog, narrowed as the tool narrows it.
    Commands(CommandQuery),
    /// A `describe_command` step's reply, compacted unless `schemas: true`.
    Describe(String),
    /// A `measure {summary: true}` step's reply, as `measure_summary` shapes it.
    MeasureSummary,
}

impl Narrow {
    fn apply(&self, v: Value) -> Value {
        match self {
            Narrow::Commands(q) => q.apply(v),
            Narrow::Describe(id) => compact_describe(id, v),
            Narrow::MeasureSummary => measure_summary(v),
        }
    }
}

/// Whether engine command `c` (its canonical id) with `params` can change the app's active design
/// tab: a tab switch, an opened or imported file, a closed tab or a new design in a tab of its own.
pub(crate) fn command_turns_tab(c: &str, params: Option<&Value>) -> bool {
    matches!(c, "view.next_tab" | "view.previous_tab" | "document.activate" | "document.close" | "doc.open" | "file.import")
        || (c == "file.new" && params.and_then(|p| p.get("new_tab")).and_then(Value::as_bool) == Some(true))
}

/// The engine command batch `step` runs (a command, or a tool or `execute` standing for one), as
/// its canonical id, with its params; `None` for a step that is no command.
pub(crate) fn batch_step_command(step: &Value) -> Option<(&'static str, Value)> {
    let (command, params, _) = batch_step(step).ok()?;
    let (id, params) = if command.is_empty() {
        (step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).unwrap_or(""), step.get("params").cloned().unwrap_or(Value::Null))
    } else {
        (command.as_str(), params)
    };
    solidcraft_engine::find_command(id).map(|spec| (spec.id, params))
}

/// A `batch` step as the engine command it runs: an engine command as it is, or one of these
/// tools' names (an agent writes the tool it knows) with that tool's arguments as its params.
/// `Ok((command, params, narrow))`: `narrow` cuts the step's result down as the tool would; an empty
/// `command` means the step is an engine command already.
fn batch_step(step: &Value) -> Result<(String, Value, Option<Narrow>), String> {
    let command = match step.get("command").or_else(|| step.get("id")).and_then(Value::as_str) {
        Some(c) if !c.trim().is_empty() => c,
        _ => {
            if let Some(other) = ["cmd", "tool", "name"].into_iter().find(|k| step.get(k).is_some()) {
                return Err(format!("missing `command` (found `{other}`): a step is {{command, params}}"));
            }
            return Err("missing `command`".into());
        }
    };
    // Any other key would be dropped and the command run without its parameters, failing (if at
    // all) with an error about a parameter that seems to be there: `args` for `params`.
    if let Some(k) = step.as_object().into_iter().flat_map(Map::keys).find(|k| !matches!(k.as_str(), "command" | "id" | "params")) {
        if k == "expect" {
            return Err("unknown key `expect` in a step: `expect` is the batch's argument, checked after the last step".into());
        }
        if k == "args" {
            return Err("unknown key `args` in a step: pass command parameters under `params`, not `args`".into());
        }
        if matches!(k.as_str(), "feature" | "feature_id") {
            return Err(format!(
                "unknown key `{k}` in a step: a step is {{command, params}}, its parameters go in `params` (e.g. {{\"command\": \"timeline.edit\", \"params\": {{\"feature\": <id or name>, \"set\": {{...}}}}}} or {{\"command\": \"timeline.inspect\", \"params\": {{\"feature\": <id or name>}}}})"
            ));
        }
        let k: String = k.chars().take(64).collect();
        return Err(format!("unknown key `{k}` in a step: a step is {{command, params}}, its parameters go in `params`"));
    }
    let empty = Map::new();
    let params = step.get("params").cloned().filter(|p| !p.is_null()).unwrap_or(json!({}));
    let a = params.as_object().unwrap_or(&empty);
    let mapped = |c: &str, p: Value| Ok((c.to_string(), p, None));
    match command {
        "list_commands" => {
            let query = CommandQuery::parse(a)?;
            Ok(("engine.commands".into(), json!({}), (query != CommandQuery::default()).then_some(Narrow::Commands(query))))
        }
        "set_parameter" => {
            let mut p = pick(a, &["name", "unit", "comment"]);
            p["expression"] = parameter_value(a)?;
            mapped("parameters.change", p)
        }
        "describe_command" => {
            let id = str_arg(a, "id").ok_or("a `describe_command` step needs params {id}")?;
            let full_schemas = a.get("schemas").and_then(Value::as_bool).unwrap_or(false);
            Ok(("engine.describe".into(), json!({"command": id}), (!full_schemas).then(|| Narrow::Describe(id.to_string()))))
        }
        "execute" => {
            let inner = str_arg(a, "command").ok_or("an `execute` step needs params {command, params}")?;
            if !inner.contains('.') && TOOL_STEPS.contains(&inner) {
                return Err(format!("an `execute` step runs an engine command, not the `{inner}` tool"));
            }
            mapped(inner, a.get("params").cloned().filter(Value::is_object).unwrap_or(json!({})))
        }
        "call_command" => {
            let inner = str_arg(a, "id").ok_or("a `call_command` step needs params {id, params}")?;
            if !inner.contains('.') && TOOL_STEPS.contains(&inner) {
                return Err(format!("a `call_command` step runs an engine command, not the `{inner}` tool"));
            }
            // A batch runs its steps back to back with the design held; a wait there would hold
            // every later step, so `wait_s` is refused rather than dropped.
            if a.get("wait_s").is_some_and(|v| !v.is_null()) {
                return Err("`wait_s` is not read in a batch step: send `call_command {id: \"render.status\", wait_s}` on its own".into());
            }
            mapped(inner, a.get("params").cloned().filter(Value::is_object).unwrap_or(json!({})))
        }
        "find_commands" => Err("`find_commands` is a tool, not a command: call it on its own".into()),
        "measure" => match a.get("items") {
            Some(items) => mapped("inspect.measure", measure_items_params(a, items)),
            None => Ok(("inspect.measure".into(), measure_params(a), measure_summary_wanted(a).then_some(Narrow::MeasureSummary))),
        },
        // A batch step gets the numbers; the overlay picture is the `compare_picture` tool's.
        "compare_picture" => mapped(
            "inspect.compare_picture",
            pick(a, &["reference", "view", "camera", "bodies", "crop_px", "crop_fraction", "part_fills_crop", "fit", "rows"]),
        ),
        "inspect_design" => {
            // A step leaves a `bodies` list out, and with it the paging inside that list.
            let keys: &[&str] = if a.get("bodies").is_some_and(Value::is_array) { &["timeline"] } else { &["timeline", "bodies", "limit", "offset"] };
            mapped("document.inspect", inspect_params(a, a.get("measure").and_then(Value::as_bool).unwrap_or(true), keys))
        }
        "undo" => mapped("edit.undo", json!({})),
        "redo" => mapped("edit.redo", json!({})),
        "export" => mapped(
            "file.export",
            pick(
                a,
                &[
                    "path",
                    "format",
                    "bodies",
                    "writer",
                    "quality",
                    "chord",
                    "lay_on_print_faces",
                    "side_by_side",
                    "mesh_prefix",
                    "place_meshes",
                    "effort",
                    "velocity",
                    "face_ids",
                    "hierarchy",
                    "instance_suffix",
                    "sketch_curves",
                    "sketch_curves_only",
                    "mimic",
                    "images",
                    "physics",
                    "render_setup",
                    "purpose",
                    "exact_brep",
                    "name",
                    "static",
                    "gravity",
                    "mesh_uris",
                    "model_uris",
                    "simple_collisions",
                    "expand_linked",
                    "pose",
                    "kinematics",
                    "floating_base",
                    "physics_scene",
                    "couplings",
                    "follower_margin",
                    "link_names",
                    "self_collision",
                    "read_back",
                    "base_frame",
                    "tendons",
                ],
            ),
        ),
        "save" => mapped("file.save", pick(a, &["path", "format", "cache", "overwrite", "also_export"])),
        "open" => mapped("doc.open", open_params(a)),
        "new_design" => mapped("file.new", pick(a, &["name", "new_tab"])),
        "crash_reports" => match a.get("id") {
            Some(_) => mapped("diagnostics.crash_report", pick(a, &["id"])),
            None => mapped("diagnostics.crash_reports", pick(a, &["limit"])),
        },
        "body_topology" => Err("`body_topology` is a tool, not a command: in a batch use model.edges {body} and model.faces {body}".into()),
        "screenshot" => Err("`screenshot` is a tool, not a command: call it after the batch".into()),
        "batch" => Err("batches don't nest: put the steps in this batch".into()),
        "run_script" => Err("`run_script` is a tool, not a command: call it on its own".into()),
        "check_parameters" => Err("`check_parameters` is a tool, not a command: call it on its own (it puts the design back itself)".into()),
        "pending" => Err("`pending` is a tool, not a command: call it on its own".into()),
        "running" => Err("`running` is a tool, not a command: call it on its own".into()),
        "skill_reference" => Err("`skill_reference` is a tool, not a command: call it on its own".into()),
        "cancel" => Err("`cancel` is a tool, not a command: call it on its own".into()),
        "documents" => Err("`documents` is a tool, not a command: call it on its own".into()),
        "quit_app" => Err("`quit_app` is a tool, not a command: call it on its own".into()),
        "preferences" => Err("`preferences` is a tool, not a command: call it on its own".into()),
        "agent_cursor" => Err("`agent_cursor` is a tool, not a command: call it on its own".into()),
        "assistant_list" | "assistant_read" | "assistant_send" | "assistant_stop" | "assistant_reset" | "assistant_wait" => {
            Err(format!("`{command}` is a tool, not a command: call it on its own"))
        }
        "version" => Err("`version` is a tool, not a command: call it on its own".into()),
        // An engine command: the step goes as it is.
        _ => Ok((String::new(), Value::Null, None)),
    }
}

/// `args` as tool `name` takes them, a quoted boolean read as the boolean
/// ([`solidcraft_mcp_server::read_quoted_booleans`]), when its schema accepts them.
pub(crate) fn checked_arguments(opts: Options, name: &str, mut args: Value) -> Option<Value> {
    let defs = tool_definitions_with(opts);
    solidcraft_mcp_server::read_quoted_booleans(&defs, name, &mut args);
    solidcraft_mcp_server::check_arguments(&defs, name, &args).ok().map(|()| args)
}

/// A step that names a tool, with the quoted booleans in its `params` read as that tool's own
/// call reads them. `None`: the step has none, or names no tool, and goes as it is.
fn step_with_booleans(step: &Value, opts: Options, defs: &mut Option<Vec<Value>>) -> Option<Value> {
    let tool = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str)?;
    let params = step.get("params").filter(|p| solidcraft_mcp_server::has_quoted_boolean(p))?;
    if tool.contains('.') || !TOOL_STEPS.contains(&tool) {
        return None;
    }
    let mut params = params.clone();
    solidcraft_mcp_server::read_quoted_booleans(defs.get_or_insert_with(|| tool_definitions_with(opts)), tool, &mut params);
    let mut step = step.clone();
    step.as_object_mut()?.insert("params".into(), params);
    Some(step)
}

/// A step that names a tool takes that tool's arguments as its `params`, so they are checked
/// against the tool's schema (`defs`) as the tool's own call checks them. Unchecked, the mapping
/// in [`batch_step`] dropped what it did not know and the step ran without it: a `call_command`
/// step whose `params` came as text ran its command with none.
fn tool_step_arguments(step: &Value, defs: &[Value]) -> Result<(), String> {
    let tool = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).unwrap_or_default();
    let arguments = step.get("params").filter(|p| !p.is_null()).cloned().unwrap_or(json!({}));
    solidcraft_mcp_server::check_arguments(defs, tool, &arguments)
}

/// The tool names a `batch` step may not be (or is mapped from): `execute` must not wrap them.
const TOOL_STEPS: &[&str] = &[
    "agent_cursor",
    "assistant_list",
    "assistant_read",
    "assistant_reset",
    "assistant_send",
    "assistant_stop",
    "assistant_wait",
    "batch",
    "body_topology",
    "call_command",
    "cancel",
    "check_parameters",
    "compare_picture",
    "crash_reports",
    "describe_command",
    "documents",
    "execute",
    "export",
    "find_commands",
    "inspect_design",
    "list_commands",
    "measure",
    "new_design",
    "open",
    "pending",
    "preferences",
    "quit_app",
    "redo",
    "run_script",
    "running",
    "save",
    "screenshot",
    "set_parameter",
    "skill_reference",
    "undo",
    "version",
];

/// Names for an error message: at most 40 of them.
fn name_list(names: &[String]) -> String {
    let mut out = names.iter().take(40).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > 40 {
        out.push_str(&format!(", … ({} in all)", names.len()));
    }
    if out.is_empty() { "none".into() } else { out }
}

/// `inspect_design` with compact output: `document.inspect`, with sketch summaries unless
/// sketches are asked for in full (by name or id, or all), and only the bodies asked for.
fn inspect_design_compact(b: &mut dyn Backend, a: &Map<String, Value>) -> Result<Value, String> {
    let measure = a.get("measure").and_then(Value::as_bool).unwrap_or(true);
    // `bodies` as a list keeps only those bodies; true, false or "names" go to document.inspect.
    let bodies: Option<Vec<String>> = match a.get("bodies").filter(|v| v.is_array()) {
        None => None,
        Some(v) => Some(
            v.as_array()
                .and_then(|l| l.iter().map(|n| n.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
                .ok_or("inspect_design: `bodies` must be a list of body names")?,
        ),
    };
    // With `bodies` as an explicit name list, validate every name before paging and measuring.
    let keys: &[&str] = if bodies.is_some() { &["timeline"] } else { &["timeline", "bodies", "limit", "offset"] };
    let mut p = inspect_params(a, measure && bodies.is_none(), keys);
    inspect_words(&p, true)?;
    joints_word(a)?;
    p["sketch_counts"] = json!(true);
    let mut d = b.call("document.inspect", p)?;
    if let Some(want) = bodies {
        let page_limit = match a.get("limit") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_u64()
                    .filter(|&n| n >= 1)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| "inspect_design: `limit` must be a whole number of at least 1".to_string())?,
            ),
        };
        let page_offset = match a.get("offset") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| "inspect_design: `offset` must be a whole number of at least 0".to_string())?,
            ),
        };
        let all: Vec<Value> = d["bodies"].as_array().cloned().unwrap_or_default();
        let names: Vec<String> = all.iter().filter_map(|x| x["name"].as_str().map(str::to_string)).collect();
        if let Some(missing) = want.iter().find(|n| !names.contains(n)) {
            return Err(format!("inspect_design: no body `{missing}` (bodies: {})", name_list(&names)));
        }
        let mut kept: Vec<Value> = all.into_iter().filter(|x| x["name"].as_str().is_some_and(|n| want.iter().any(|w| w == n))).collect();
        let paged = page_limit.is_some() || page_offset.is_some();
        let req_offset = page_offset.unwrap_or(0);
        let bodies_total = kept.len();
        let bodies_truncated = if paged {
            let start = req_offset.min(bodies_total);
            let end = page_limit.map_or(bodies_total, |n| start.saturating_add(n).min(bodies_total));
            kept = kept.into_iter().skip(start).take(end - start).collect();
            end < bodies_total
        } else {
            false
        };
        let measure_names: Vec<String> = kept.iter().filter_map(|x| x["name"].as_str().map(str::to_string)).collect();
        if measure && !measure_names.is_empty() {
            let m = exec(b, "inspect.measure", json!({"bodies": measure_names}))?;
            for body in &mut kept {
                let measured = m["bodies"].as_array().and_then(|l| l.iter().find(|x| x["name"] == body["name"])).cloned();
                if let (Some(Value::Object(fields)), Some(o)) = (measured, body.as_object_mut()) {
                    for (k, v) in fields {
                        o.entry(k).or_insert(v);
                    }
                }
            }
        }
        d["bodies"] = Value::Array(kept);
        if paged {
            d["bodies_total"] = json!(bodies_total);
            d["bodies_truncated"] = json!(bodies_truncated);
            let mut timeline_truncated = false;
            if let Some(tl) = d.get("timeline").and_then(Value::as_array).cloned() {
                let tl_total = tl.len();
                let start = req_offset.min(tl_total);
                let end = page_limit.map_or(tl_total, |n| start.saturating_add(n).min(tl_total));
                d["timeline"] = Value::Array(tl.into_iter().skip(start).take(end - start).collect());
                d["timeline_total"] = json!(tl_total);
                timeline_truncated = end < tl_total;
                d["timeline_truncated"] = json!(timeline_truncated);
            }
            d["offset"] = json!(req_offset);
            d["truncated"] = json!(bodies_truncated || timeline_truncated);
        }
    }
    let mut sketches: Vec<Value> = d["sketches"].as_array().cloned().unwrap_or_default();
    // An app from before `sketch_counts` leaves out the counts: take them from each sketch.
    for x in sketches.iter_mut().filter(|x| x.get("points").is_none()) {
        if let Ok(full) = exec(b, "sketch.inspect", json!({"sketch": x["id"].clone()}))
            && let Some(o) = x.as_object_mut()
        {
            for key in ["points", "constraints"] {
                if let Some(n) = full[key].as_array().map(Vec::len) {
                    o.insert(key.into(), json!(n));
                }
            }
            if let Some(plane) = full.get("plane").or_else(|| full["sketch"].get("plane")) {
                o.insert("plane".into(), plane.clone());
            }
        }
    }
    d["sketches"] = Value::Array(sketches.clone());
    let full: Vec<Value> = match a.get("sketches") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Vec::new(),
        Some(Value::String(t)) if t == "summary" => Vec::new(),
        Some(Value::Bool(true)) => sketches.iter().map(|x| x["id"].clone()).collect(),
        Some(Value::String(t)) if t == "full" || t == "all" => sketches.iter().map(|x| x["id"].clone()).collect(),
        Some(Value::Array(list)) => {
            let mut ids = Vec::new();
            for want in list {
                let found = sketches.iter().find(|x| match want {
                    Value::String(n) => x["name"].as_str() == Some(n.as_str()) || x["id"].as_u64().is_some_and(|id| n.parse::<u64>() == Ok(id)),
                    Value::Number(_) => x["id"] == *want,
                    _ => false,
                });
                match found {
                    Some(x) => ids.push(x["id"].clone()),
                    None => {
                        let names: Vec<String> = sketches.iter().filter_map(|x| x["name"].as_str().map(str::to_string)).collect();
                        return Err(format!("inspect_design: no sketch {want} (sketches: {})", name_list(&names)));
                    }
                }
            }
            ids
        }
        Some(other) => {
            return Err(format!("inspect_design: `sketches` must be true, false, \"summary\" or a list of sketch names (got {other})"));
        }
    };
    if !full.is_empty() {
        let out: Vec<Value> = sketches
            .into_iter()
            .map(|x| {
                if full.contains(&x["id"]) {
                    exec(b, "sketch.inspect", json!({"sketch": x["id"].clone()})).unwrap_or_else(|e| json!({"id": x["id"], "error": e}))
                } else {
                    x
                }
            })
            .collect();
        d["sketches"] = Value::Array(out);
    }
    design_joints(b, a, &mut d);
    Ok(d)
}

/// `inspect_design`'s `joints` argument.
const JOINTS_ARG: &str = "Joint definitions as joint.inspect gives them, when the design has joints: true (every joint, the default), \
     \"summary\" (every joint but the rigid joints holding an imported assembly's contents, which `joint_summary` counts per \
     component) or false (none)";

/// `inspect_design`'s joints: what each is attached to. With `joints: "summary"`, not the rigid
/// joints holding a component's contents together (an imported assembly has one per placement,
/// hundreds of them), which `joint_summary` counts per component instead, with every joint by
/// type; an app from before the filters gives every joint. Left out when there are none or
/// `joints: false`.
fn design_joints(b: &mut dyn Backend, a: &Map<String, Value>, d: &mut Value) {
    let summary = match a.get("joints") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(false)) => return,
        Some(Value::Bool(true)) => false,
        Some(Value::String(v)) if v.trim().eq_ignore_ascii_case("summary") => true,
        // A word other than "summary" was refused by `joints_word`; a number or a list is
        // refused by the argument check.
        Some(_) => false,
    };
    let filtered = if summary { exec(b, "joint.inspect", json!({"exclude_rigid_groups": true})).ok() } else { None };
    let j = match filtered.map_or_else(|| exec(b, "joint.inspect", json!({})), Ok) {
        Ok(j) => j,
        Err(_) => return,
    };
    if j["joints"].as_array().is_some_and(|v| !v.is_empty()) {
        d["joints"] = j["joints"].clone();
    }
    // Something left out: the summary says what and where. `kinds: []` keeps no rows. Without
    // one, what was left out and why there is no summary, so the reply never hides joints.
    if let Some(omitted) = j.get("omitted") {
        d["joint_summary"] = match exec(b, "joint.list", json!({"summary": true, "quiet": true, "kinds": []})) {
            Ok(list) => match list.get("summary") {
                Some(summary) => summary.clone(),
                None => json!({"omitted": omitted, "error": "joint.list gave no summary"}),
            },
            Err(e) => json!({"omitted": omitted, "error": e}),
        };
    }
}

/// The steps of the script file a `batch` call names as `path`, read as the batch reads them;
/// `None` when it names none or the file can't be read (the batch then fails unsent).
pub(crate) fn batch_file_steps(args: &Value) -> Option<Vec<Value>> {
    script_file(args.as_object()?).ok().flatten()
}

/// The steps of the script file `batch` was given as `path` (`None`: it was given `commands`).
/// A file it can't read, or whose steps aren't a list, fails the batch before anything is sent.
fn script_file(a: &Map<String, Value>) -> Result<Option<Vec<Value>>, String> {
    let Some(path) = a.get("path") else { return Ok(None) };
    let Some(path) = path.as_str().map(str::trim).filter(|p| !p.is_empty()) else {
        return Err("`path` must name a script file".into());
    };
    if a.contains_key("commands") {
        return Err("give `commands` or `path`, not both".into());
    }
    let text = vfs::read_to_string(path, MAX_SCRIPT_BYTES).map_err(|e| format!("script file `{path}`: {}", vfs::reason(path, &e)))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let script: Value = serde_json::from_str(text).map_err(|e| format!("script file `{path}` is not JSON: {e}"))?;
    let steps = match script {
        Value::Array(steps) => steps,
        Value::Object(mut o) => match o.remove("commands") {
            Some(Value::Array(steps)) => as_the_script_runs(&o, steps),
            _ => return Err(format!("script file `{path}`: no `commands` array")),
        },
        _ => return Err(format!("script file `{path}`: steps must be an array or {{\"commands\": [...]}}")),
    };
    if steps.is_empty() {
        return Err(format!("script file `{path}` has no steps"));
    }
    steps.iter().for_each(crate::let_go_if_named);
    Ok(Some(steps))
}

/// A script file's steps as the script runs them: a `timeline.add` step gets the design format the
/// script's `about` names (`solidcraft_engine::script_step_params`, #34235), as it does when
/// `solidcraft-cli run` or `engine.script` replays the file. Every other step is left as written.
fn as_the_script_runs(script: &Map<String, Value>, steps: Vec<Value>) -> Vec<Value> {
    let Some(about) = script.get("about") else { return steps };
    let script = json!({"about": about});
    steps
        .into_iter()
        .map(|mut step| {
            if let Ok(params) = solidcraft_engine::script_step_params(&script, &step)
                && !params.is_null()
                && step.get("params") != Some(&params)
                && let Some(o) = step.as_object_mut()
            {
                o.insert("params".into(), params);
            }
            step
        })
        .collect()
}

/// `set_parameter`'s new value: `value` or `expression` (the parameters.change name), one of
/// them, or both when they agree (`50` and `"50"` do).
fn parameter_value(a: &Map<String, Value>) -> Result<Value, String> {
    let text = |v: &Value| match v {
        Value::String(s) => s.trim().to_string(),
        v => v.to_string(),
    };
    match (a.get("value").filter(|v| !v.is_null()), a.get("expression").filter(|v| !v.is_null())) {
        (Some(v), None) | (None, Some(v)) => Ok(v.clone()),
        (Some(v), Some(e)) if text(v) == text(e) => Ok(v.clone()),
        (Some(_), Some(_)) => Err("set_parameter: `value` and `expression` disagree; give one of them".into()),
        (None, None) => Err("set_parameter: give the new value as `value` (or `expression`): a number (mm) or an expression".into()),
    }
}

fn undo_depth(b: &mut dyn Backend) -> Option<u64> {
    b.call("document.inspect", json!({})).ok().and_then(|d| d["undo"].as_u64())
}

/// Go back to checkpoint `id`, also when the client's cancel is what ends the call (#39579). The
/// app is told to cancel whatever this client has running, on a connection of its own: coming
/// late, that takes the way back itself, which then changed nothing. One cancel is sent, so it is
/// asked once more; and waiting for it no longer looks at the call's cancel flag.
///
/// When the app does not answer on this connection, or a step sent there is still running, the way
/// back is asked on a fresh one (#41005). The app runs it after that step: `SolveApp::drain_control`
/// holds design-changing `engine.execute` requests while `control_waits()` sees a job at work, also
/// one computed again for a design that changed. A refusal by the app is its answer. The fresh
/// connection names the same `document`: checkpoints are numbered per design, so without it the
/// design in front could go back instead.
///
/// With `expected`, only while the design is still at that revision ([`OwnSteps`]).
pub(crate) fn restore(b: &mut dyn Backend, id: u64, expected: Option<u64>) -> Result<Value, String> {
    b.set_cancel_flag(None);
    let mut params = json!({"checkpoint": id});
    if let Some(revision) = expected {
        params["expected_revision"] = json!(revision);
    }
    let back = match exec(b, "edit.restore_checkpoint", params.clone()) {
        Err(e) if e.contains("(control.cancel)") => exec(b, "edit.restore_checkpoint", params.clone()),
        back => back,
    };
    #[cfg(not(target_arch = "wasm32"))]
    if back.as_ref().is_err_and(|e| unanswered(e))
        && let Some(mut side) = b.side_channel()
    {
        return match b.document() {
            Some(document) => {
                let mut scoped = DocumentScopedBackend {
                    inner: &mut side,
                    document: document.clone(),
                    named: document,
                    moved: false,
                    beside: None,
                    takes_back: false,
                };
                exec(&mut scoped, "edit.restore_checkpoint", params)
            }
            None => exec(&mut side, "edit.restore_checkpoint", params),
        };
    }
    back
}

/// Whether the error `e` of a call says that the app gave no answer to it: it went away, lost the
/// request, or still runs it or an earlier one.
#[cfg(not(target_arch = "wasm32"))]
fn unanswered(e: &str) -> bool {
    e.starts_with(STILL_RUNNING) || ["did not answer", "connection to the app was lost", "timed out in the app"].iter().any(|said| e.contains(said))
}

/// Take the checkpoint a tool itself goes back to: a held one, so it takes no place of the 16
/// checkpoints the caller can keep, pushes out none of any kind, and is pushed out by none of those
/// taken while the tool runs (#40374). `edit.checkpoint`'s reply. `steps`: those that run before it
/// goes back, where they are known.
fn own_checkpoint(b: &mut dyn Backend, steps: &[Value]) -> Result<Value, String> {
    let mut taken = exec(b, "edit.checkpoint", json!({"internal": true, "held": true}));
    // An older app that checks parameters strictly refuses a key it does not know and took none: it
    // is asked for an internal one, then for an ordinary one.
    for params in [json!({"internal": true}), json!({})] {
        if taken.as_ref().is_err_and(|e| e.contains("`held`") || e.contains("`internal`")) {
            taken = exec(b, "edit.checkpoint", params);
        }
    }
    let taken = taken?;
    // An older app keeps it among the internal ones, 16 of them: with enough steps that take one to
    // push it out, or the one Conjure took before it, an ordinary one, as such a batch always took.
    let internal = |step: &&Value| {
        let id = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).and_then(solidcraft_engine::find_command).map(|spec| spec.id);
        id == Some("edit.checkpoint") && step["params"]["internal"] == json!(true)
    };
    if taken["held"] != json!(true) && steps.iter().filter(internal).count() >= 15 {
        forget_checkpoint(b, taken["checkpoint"].as_u64());
        return exec(b, "edit.checkpoint", json!({}));
    }
    Ok(taken)
}

/// How a failed batch goes back to where it started.
pub(crate) enum Undo {
    /// An engine checkpoint: the design, active sketch and undo history exactly as they were.
    Checkpoint(u64),
    /// An app without checkpoints: undo as many steps as the batch added (wrong once the undo
    /// history is full, as its depth no longer grows).
    Depth(u64),
    None,
}

impl Undo {
    /// `steps`: those of the batch, where they are known before it runs.
    pub(crate) fn begin(b: &mut dyn Backend, steps: &[Value]) -> (Undo, OwnSteps) {
        match own_checkpoint(b, steps).ok().and_then(|v| v["checkpoint"].as_u64()) {
            Some(id) => (Undo::Checkpoint(id), OwnSteps::begin(b)),
            None => (undo_depth(b).map_or(Undo::None, Undo::Depth), OwnSteps::default()),
        }
    }

    /// Go back: whether the design really is back where the batch started, and the number of
    /// steps undone. A failed rollback says so rather than reporting the flag the caller asked
    /// for (#3242). The third part is why a rollback was refused: somebody else changed the design
    /// meanwhile ([`OwnSteps`]). Clears the out-of-band cancellation flag before restoring so
    /// cancelling a slow call does not cancel its own rollback, and retries via a side channel if
    /// the primary socket is still settling an un-cancellable step.
    pub(crate) fn rollback(self, b: &mut dyn Backend, steps: usize, own: &OwnSteps) -> (bool, u64, Option<String>) {
        b.set_cancel_flag(None);
        match self {
            Undo::Checkpoint(id) => match own.go_back(b, id) {
                Ok(()) => (true, steps as u64, None),
                Err(e) => (false, 0, own_steps::explained(&e).then_some(e)),
            },
            Undo::Depth(before) => {
                let Some(after) = undo_depth(b) else { return (false, 0, None) };
                let mut undone = 0u64;
                for _ in before..after {
                    if exec(b, "edit.undo", json!({})).is_err() {
                        break;
                    }
                    undone += 1;
                }
                (undone == after.saturating_sub(before), undone, None)
            }
            // Nothing remembered the design; only a first step that failed left nothing behind.
            Undo::None => (steps == 0, 0, None),
        }
    }

    /// The batch went through: forget the checkpoint. `reply` names the recovery copies its steps
    /// discarded that are still there.
    pub(crate) fn finish(self, b: &mut dyn Backend, reply: &mut Value) {
        b.set_cancel_flag(None);
        if let Undo::Checkpoint(id) = self
            && let Ok(forgotten) = exec(b, "edit.restore_checkpoint", json!({"checkpoint": id, "forget": true}))
            && let Some(kept) = forgotten.get("recovery_kept")
        {
            reply["recovery_kept"] = kept.clone();
        }
    }
}

struct BatchOutcome {
    reply: Value,
    is_error: bool,
    /// Present when `dry_run: true` already evaluated `expect` on the simulated design before
    /// rolling back.
    expectation: Option<Value>,
}

impl BatchOutcome {
    fn ok(reply: Value) -> Self {
        Self { reply, is_error: false, expectation: None }
    }

    fn err(reply: Value) -> Self {
        Self { reply, is_error: true, expectation: None }
    }
}

/// Commands that write to disk, trigger external actions, or mutate state outside a document
/// checkpoint, and therefore cannot run inside a `batch` with `dry_run: true`.
pub(crate) fn dry_run_refusal(id: &str, params: Option<&Value>) -> Option<String> {
    let Some(spec) = solidcraft_engine::find_command(id) else {
        if id.eq_ignore_ascii_case("view.pick") {
            return None;
        }
        return Some(format!("unknown command `{id}` cannot run in a `dry_run` batch"));
    };
    let canonical = spec.id;
    if canonical.split('.').next().is_some_and(|area| area.eq_ignore_ascii_case("panel") || area.eq_ignore_ascii_case("layout")) {
        return Some(format!("`{canonical}` changes application layout outside document checkpoints and cannot run in a `dry_run` batch"));
    }
    if canonical == "edit.restore_checkpoint" {
        return Some("`edit.restore_checkpoint` cannot run inside a `dry_run` batch".into());
    }
    let has_param = |k: &str| params.and_then(|p| p.get(k)).is_some_and(|v| !v.is_null());
    let always_side_effect = matches!(
        canonical,
        "file.save"
            | "file.save_all"
            | "file.save_as"
            | "file.save_mesh"
            | "file.stl_to_step"
            | "file.export"
            | "file.export_step"
            | "file.export_stl"
            | "file.export_3mf"
            | "file.export_parts"
            | "file.export_obj"
            | "file.export_urdf"
            | "file.export_urdf_options"
            | "file.export_sdf"
            | "file.export_mjcf"
            | "file.export_view_dxf"
            | "file.copy"
            | "file.move"
            | "file.trash"
            | "file.import_cache_clear"
            | "file.send_to_slicer"
            | "file.open_in_easyprint"
            | "component.extract"
            | "component.save_part"
            | "component.split_all"
            | "doc.recovery_discard"
            | "drawing.export"
            | "drawing.print"
            | "drawing.save_file"
            | "drawing.template.save"
            | "frame.export_cope_dxf"
            | "library.export"
            | "library.entry.favorite"
            | "library.places.add"
            | "library.places.remove"
            | "library.places.set"
            | "appearance.favorite"
            | "motion.export"
            | "motion.export_animation"
            | "render.export"
            | "render.start"
            | "render.batch"
            | "plugin.run"
            | "plugin.install"
            | "plugin.remove"
            | "plugin.revoke"
            | "view.quick_measure"
            | "settings.profile.save"
            | "settings.profile.apply"
            | "settings.profile.rename"
            | "settings.profile.delete"
            | "settings.profile.export"
            | "settings.profile.import"
            | "tab.layout.save"
            | "tab.layout.remove"
            | "tab.layout.rename"
            | "diagnostics.crash_reports.clear"
            | "diagnostics.report_issue"
            | "diagnostics.crash_test"
            | "weld.library.set"
            | "weld.library.delete"
            | "weld.library.import"
    );
    let writes_file = always_side_effect
        || solidcraft_engine::control_pending::command_effect(canonical, params.unwrap_or(&Value::Null)) == solidcraft_control::Effect::WritesFile
        || (canonical == "assembly.bom" && has_param("path"))
        || (canonical == "inspect.compare_picture" && has_param("overlay"))
        || (canonical == "doc.recover" && params.and_then(|p| p.get("discard")).and_then(Value::as_bool) == Some(true));
    if writes_file {
        return Some(format!("`{canonical}` has disk or external side effects and cannot run in a `dry_run` batch"));
    }
    None
}

pub(crate) fn forget_checkpoint(b: &mut dyn Backend, checkpoint_id: Option<u64>) {
    if let Some(id) = checkpoint_id {
        let _ = exec(b, "edit.restore_checkpoint", json!({"checkpoint": id, "forget": true}));
    }
}

/// Unconditionally restore `checkpoint_id` at the end of a `dry_run: true` batch.
/// When all steps succeeded and `expect` was given, `expect` is evaluated on the simulated
/// design before restoring the checkpoint.
fn finish_dry_run(
    b: &mut dyn Backend,
    checkpoint_id: u64,
    own: &OwnSteps,
    mut reply: Value,
    step_failed: bool,
    expect: Option<&Expect>,
    before: Option<&crate::batch_report::Snapshot>,
    failures: Option<&crate::batch_report::Failures>,
) -> BatchOutcome {
    let expectation = expect.filter(|_| !step_failed).map(|e| evaluate_expect(b, e));
    // The report and the failing features read the simulated design, so they come before the restore.
    if !step_failed {
        if let Some(failures) = failures {
            note_failing(b, failures, &mut reply);
        }
        crate::batch_report::attach(b, before, &mut reply);
    }
    // An app that ran the batch on a copy (`discarded`) left the design as it was: the checkpoint
    // is dropped, not restored, so the design is not evaluated again.
    let discarded = reply.as_object_mut().and_then(|o| o.remove("discarded")).and_then(|v| v.as_bool()) == Some(true);
    let back = if discarded {
        b.set_cancel_flag(None);
        forget_checkpoint(b, Some(checkpoint_id));
        Ok(())
    } else {
        own.go_back(b, checkpoint_id)
    };
    match back {
        Ok(()) => {
            if let Some(o) = reply.as_object_mut() {
                o.insert("dry_run".into(), json!(true));
                o.insert("rolled_back".into(), json!(true));
                if step_failed {
                    o.insert("applied".into(), json!([]));
                    if let Some(failed) = o.get_mut("failed").and_then(Value::as_object_mut) {
                        failed.remove("still_running");
                    }
                    if o.get("undone").and_then(Value::as_u64).unwrap_or(0) == 0
                        && let Some(completed) = o.get("completed").and_then(Value::as_u64)
                    {
                        o.insert("undone".into(), json!(completed));
                    }
                }
            }
            BatchOutcome { reply, is_error: step_failed, expectation }
        }
        Err(restore_error) => {
            if !reply.is_object() {
                reply = json!({"result": reply});
            }
            if let Some(exp) = expectation {
                reply["expectation"] = exp;
            }
            // The steps are still in the design: not what a dry run was asked to do.
            reply["ok"] = json!(false);
            reply["dry_run"] = json!(true);
            reply["rolled_back"] = json!(false);
            reply["restore_error"] = json!(restore_error);
            if restore_error != own_steps::CLOSED {
                reply["note"] = json!(
                    "THE DESIGN MAY STILL HOLD THE SIMULATED CHANGES: the dry-run checkpoint could not be restored. Inspect the design and undo before saving."
                );
            }
            BatchOutcome { reply, is_error: true, expectation: None }
        }
    }
}

/// `batch`: run steps in order, stop at the first failure and (by default) go back to the
/// design as it was before the batch. With `dry_run: true`, all steps run and then the design
/// and undo/redo history are unconditionally rolled back. A batch that went through is checked
/// against its `expect` (before rollback in `dry_run: true` mode).
fn batch(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options, ctx: &CallContext) -> Value {
    let expect = match Expect::parse(a) {
        Ok(e) => e,
        Err(e) => return text_result(&Value::String(e), true, opts),
    };
    let dry_run = match a.get("dry_run").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => match v.as_bool() {
            Some(flag) => flag,
            None => return text_result(&Value::String("batch: `dry_run` must be true or false".into()), true, opts),
        },
    };
    let report = match a.get("report").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => match v.as_bool() {
            Some(flag) => flag,
            None => return text_result(&Value::String("batch: `report` must be true or false".into()), true, opts),
        },
    };
    let delta = match crate::step_delta::wanted(a, opts.effective_step_mode()) {
        Ok(on) => on,
        Err(e) => return text_result(&Value::String(format!("batch: {e}")), true, opts),
    };
    let want_shot = match crate::conjure::auto_screenshot_wanted(a, opts) {
        Ok(on) => on,
        Err(e) => return text_result(&Value::String(format!("batch: {e}")), true, opts),
    };
    let want_rollback = match crate::conjure::auto_rollback_wanted(a, opts) {
        Ok(on) => on,
        Err(e) => return text_result(&Value::String(format!("batch: {e}")), true, opts),
    };
    // Discovery can change the backend while the headless session is still empty. Use one
    // session for preflight, every step, and the final expectation or checkpoint restore.
    let b = if let Some(active) = b.batch_backend() { active } else { b };
    // What comes after the steps (the expectation, the checkpoint round them) is for the design they
    // ran in, also when someone turns to another tab before it is done: `batch_run` leaves that design
    // pinned here. Where a request comes before or after the steps, it is pinned before the first.
    let b = &mut DocumentScopedBackend {
        inner: b,
        document: Value::Null,
        named: Value::Null,
        by_id: false,
        moved: false,
        beside: None,
        takes_back: false,
    };
    let need_batch_rollback = opts.conjure && !dry_run && want_rollback;
    if !dry_run
        && (expect.is_some() || need_batch_rollback)
        && a.get("document").is_none_or(Value::is_null)
        && batch_steps_safe_for_outer_checkpoint(a)
        && let Some(design) = design_shown(b)
    {
        b.pin(json!(design));
    }
    let batch_before = need_batch_rollback.then(|| crate::step_delta::Snapshot::take(b));
    let safe_for_outer_cp = need_batch_rollback && batch_steps_safe_for_outer_checkpoint(a);
    let mut outer_cp = safe_for_outer_cp.then(|| crate::conjure::take_rollback_point(b)).flatten();
    let outcome = batch_run(b, a, dry_run, report, delta, expect.as_ref(), opts, ctx);
    if outcome.is_error {
        if let Some(rp) = outer_cp {
            crate::conjure::forget_internal_checkpoint(b, rp.checkpoint);
        }
        let mut out = text_result(&outcome.reply, true, opts);
        if opts.conjure && !dry_run {
            crate::conjure::attach_auto_screenshot(b, &mut out, want_shot);
        }
        return out;
    }
    if let Some(ref mut rp) = outer_cp {
        rp.mark_after_command(b);
    }
    let failing = outcome.reply.get("failing").cloned();
    if let Some(before) = &batch_before {
        let mut batch_delta = crate::step_delta::delta(b, "batch", before, &outcome.reply);
        if let Some(list) = failing.as_ref().and_then(Value::as_array).filter(|list| !list.is_empty()) {
            if let Some(problems) = batch_delta.as_object_mut().and_then(|o| o.entry("problems").or_insert_with(|| json!([])).as_array_mut()) {
                for f in list {
                    let name = f["name"].as_str().unwrap_or("feature");
                    let err = f["error"].as_str().unwrap_or("failed");
                    let entry = format!("{name}: {err}");
                    let prefix = format!("{name} fails:");
                    let already = problems.iter().any(|p| p.as_str().is_some_and(|s| s == entry || s.starts_with(&prefix)));
                    if !already {
                        problems.push(json!(entry));
                    }
                }
            }
            batch_delta["valid"] = json!(false);
        }
        if let Some(mut rolled) = crate::conjure::validate_or_rollback(b, "batch", outer_cp.take(), &batch_delta, opts) {
            crate::conjure::attach_auto_screenshot(b, &mut rolled, want_shot);
            return rolled;
        }
    } else if let Some(rp) = outer_cp.take() {
        crate::conjure::forget_internal_checkpoint(b, rp.checkpoint);
    }
    let result = if dry_run {
        match outcome.expectation {
            Some(expectation) => attach_expectation(outcome.reply, expectation, true, opts),
            None => text_result(&outcome.reply, false, opts),
        }
    } else {
        with_expectation(b, outcome.reply, expect, opts)
    };
    let mut result = flag_failing(result, failing.as_ref(), dry_run);
    if !dry_run {
        crate::conjure::attach_auto_screenshot(b, &mut result, want_shot);
    }
    result
}

/// Whether the loaded, normalized batch steps can safely be wrapped in an outer checkpoint
/// (none of them switches, opens, or closes a document/tab).
fn batch_steps_safe_for_outer_checkpoint(a: &Map<String, Value>) -> bool {
    let from_file = match script_file(a) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let Some(steps) = from_file.as_ref().map_or_else(|| a.get("commands").and_then(Value::as_array), Some) else {
        return false;
    };
    if steps.len() > MAX_BATCH {
        return false;
    }
    !steps.iter().any(|step| match batch_step(step) {
        Ok((cmd, params, _)) if !cmd.is_empty() => changes_design(&json!({"command": cmd, "params": params})),
        Ok(_) => changes_design(step),
        Err(_) => true,
    })
}

/// Whether `step` opens, starts or switches to another design, so the design after the batch may
/// not be the one it started on. A command this server does not know may do so in a newer app.
fn changes_design(step: &Value) -> bool {
    let id = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).unwrap_or_default();
    solidcraft_engine::find_command(id).is_none_or(|spec| {
        matches!(
            spec.id,
            "doc.open"
                | "doc.recover"
                | "file.import"
                | "file.new"
                | "document.activate"
                | "document.close"
                | "view.next_tab"
                | "view.previous_tab"
                | "component.edit_in_place"
                | "component.finish_edit"
        )
    })
}

/// Add `failing` to the reply of a batch whose steps all went through: the features that fail now
/// and did not fail before the batch (`before`), when there are any (#24349).
fn note_failing(b: &mut dyn Backend, before: &crate::batch_report::Failures, reply: &mut Value) {
    let failing = before.newly_failing(&crate::batch_report::Failures::read(b));
    if failing.is_empty() {
        return;
    }
    if !reply.is_object() {
        *reply = json!({"result": reply.take()});
    }
    if let Some(o) = reply.as_object_mut() {
        o.insert("failing".into(), Value::Array(failing));
    }
}

/// A batch that left features failing (`failing`) is a tool error whose first block names them, as
/// an unmet `expect` is (#24349): a step such as `parameters.change` goes through when it makes an
/// earlier feature fail. The design stays as built, as it does for `expect`.
fn flag_failing(mut result: Value, failing: Option<&Value>, dry_run: bool) -> Value {
    let Some(list) = failing.and_then(Value::as_array).filter(|list| !list.is_empty()) else { return result };
    let named: Vec<String> = list
        .iter()
        .map(|f| {
            let name = f["name"].as_str().filter(|n| !n.is_empty()).map_or_else(|| format!("feature {}", f["id"]), str::to_string);
            format!("{name} ({})", f["error"].as_str().unwrap_or_default())
        })
        .collect();
    let tail = if dry_run {
        "The dry run was rolled back, so the design is unchanged."
    } else {
        "The design is kept as built: inspect it, then fix it (timeline.edit, undo) or carry on."
    };
    let note = format!("features fail after this batch that did not fail before it: {}. {tail}", named.join("; "));
    if let Some(o) = result.as_object_mut() {
        o.insert("isError".into(), Value::Bool(true));
        if let Some(content) = o.get_mut("content").and_then(Value::as_array_mut) {
            content.insert(0, json!({"type": "text", "text": note}));
        }
    }
    result
}

fn layout_step(step: &Value) -> bool {
    let command = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).unwrap_or_default();
    let command = if command == "execute" {
        step.get("params").and_then(|params| params.get("command")).and_then(Value::as_str).unwrap_or_default()
    } else {
        command
    };
    command.split('.').next().is_some_and(|area| area.eq_ignore_ascii_case("panel") || area.eq_ignore_ascii_case("layout"))
}

fn atomic_layout_refusal(count: usize, rule: solidcraft_engine::panels::Rule, detail: &str) -> BatchOutcome {
    use solidcraft_engine::panels::{commands, error};
    let mut reply = commands::sequential_failure(0, None, commands::error_text(error(rule, detail)), Vec::new());
    reply["ok"] = json!(false);
    reply["applied"] = json!([]);
    // Only an atomic batch (a rollback asked for) is refused here, and nothing ran: the design is
    // where the batch started, as a rollback leaves it (#10749).
    reply["rolled_back"] = json!(true);
    reply["not_run"] = if count <= MAX_BATCH { json!((0..count).collect::<Vec<_>>()) } else { json!([]) };
    reply["not_run_count"] = json!(count);
    reply["note"] = json!("nothing was run: atomic application layout requires the authoritative backend transaction");
    BatchOutcome::err(reply)
}

fn preflight_refusal(refusal: solidcraft_engine::batch_preflight::Refusal, steps: &[Value], rollback: bool, dry_run: bool) -> BatchOutcome {
    let mut reply = refusal.reply(steps.len(), rollback);
    reply["ok"] = json!(false);
    reply["applied"] = json!([]);
    if dry_run {
        reply["dry_run"] = json!(true);
    }
    if let Some(command) = refusal.command.as_deref() {
        let params = steps.get(refusal.index).and_then(|s| s.get("params")).unwrap_or(&Value::Null);
        reply["failed"]["error"] = Value::String(enrich_command_error(command, params, command_error(command, refusal.error)));
    }
    BatchOutcome::err(reply)
}

/// The batch itself: its reply and whether it failed.
#[allow(clippy::too_many_arguments)]
fn batch_run(
    b: &mut DocumentScopedBackend<'_>,
    a: &Map<String, Value>,
    dry_run: bool,
    report: bool,
    delta: bool,
    expect: Option<&Expect>,
    opts: Options,
    ctx: &CallContext,
) -> BatchOutcome {
    let from_file = match script_file(a) {
        Ok(f) => f,
        Err(e) => return BatchOutcome::err(json!(e)),
    };
    let Some(steps) = from_file.as_ref().map_or_else(|| a.get("commands").and_then(Value::as_array), Some) else {
        return BatchOutcome::err(json!("`commands` must be an array of {command, params}"));
    };
    if dry_run && a.get("rollback").and_then(Value::as_bool) == Some(false) {
        return BatchOutcome::err(json!("batch: `dry_run: true` always rolls back the design and cannot be combined with `rollback: false`"));
    }
    let rollback = dry_run || a.get("rollback").and_then(Value::as_bool).unwrap_or(true);
    if steps.len() > MAX_BATCH {
        if rollback && steps.iter().any(layout_step) {
            return atomic_layout_refusal(steps.len(), solidcraft_engine::panels::Rule::CollectionLimit, "atomic layout batch step count cap");
        }
        return BatchOutcome::err(json!(format!("batch too long ({} steps, at most {MAX_BATCH})", steps.len())));
    }
    let verbose = a.get("verbose").and_then(Value::as_bool).unwrap_or(true);
    let profile = a.get("profile").and_then(Value::as_bool).unwrap_or(false);
    let timed = profile || a.get("timings").and_then(Value::as_bool).unwrap_or(false);
    // Steps that name a tool run the engine command it stands for. One that can't be a step
    // fails the batch before anything is sent.
    let mut mapped: Vec<Value> = Vec::with_capacity(steps.len());
    let mut narrows: Vec<(usize, Narrow)> = Vec::new();
    // The tools' schemas, built when the first step names a tool.
    let mut tool_defs: Option<Vec<Value>> = None;
    for (i, step) in steps.iter().enumerate() {
        let read = step_with_booleans(step, opts, &mut tool_defs);
        let step = read.as_ref().unwrap_or(step);
        // Inspect the canonical command after mapping tool names and execute wrappers. A
        // desktop checkpoint is local to its tab, so it cannot roll back across a tab change.
        let step_result = batch_step(step).and_then(|(command, params, narrow)| {
            if !command.is_empty() {
                tool_step_arguments(step, tool_defs.get_or_insert_with(|| tool_definitions_with(opts)))?;
            }
            let (id, command_params) = if command.is_empty() {
                (step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).unwrap_or(""), step.get("params"))
            } else {
                (command.as_str(), Some(&params))
            };
            if dry_run && let Some(reason) = dry_run_refusal(id, command_params) {
                return Err(reason);
            }
            match solidcraft_engine::find_command(id).map(|spec| spec.id) {
                Some(c @ ("component.edit_in_place" | "component.finish_edit")) => {
                    Err(format!("`{c}` goes to another design's tab: send it on its own, not in a batch"))
                }
                Some(c) if rollback && b.has_ui() && command_turns_tab(c, command_params) => {
                    Err(format!("`{c}` can change the active design tab: run it separately or use `rollback: false`"))
                }
                _ => Ok((command, params, narrow)),
            }
        });
        match step_result {
            Ok((command, _, _)) if command.is_empty() => mapped.push(step.clone()),
            Ok((command, params, narrow)) => {
                if let Some(n) = narrow {
                    narrows.push((i, n));
                }
                mapped.push(json!({"command": command, "params": params}));
            }
            Err(e) => {
                let command = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str);
                // Nothing ran: the design is where the batch started, as a rollback leaves it (#10749).
                let mut reply = json!({
                    "ok": false,
                    "completed": 0,
                    "failed": {"index": i, "command": command, "error": e},
                    "rolled_back": rollback,
                    "undone": 0,
                    "applied": [],
                    "not_run": (0..steps.len()).collect::<Vec<_>>(),
                    "results": [],
                    "note": "nothing was run",
                });
                if dry_run {
                    reply["dry_run"] = json!(true);
                }
                return BatchOutcome::err(reply);
            }
        }
    }
    let steps = &mapped;
    let atomic_layout = rollback && steps.iter().any(layout_step);
    // A delta per step needs the design read between steps, so the steps go one by one. Layout
    // steps with a rollback must run as one request in the app, so they get no per-step delta.
    let step_deltas = delta && !atomic_layout;
    // A step the batch would refuse at its turn refuses it now, before anything runs (#5853).
    // Unknown command ids only where the commands run in this process: a running app may be
    // another version, with commands this one lacks, and checks the batch against its own
    // registry when it gets it.
    // At the default level, `off`, every step's parameters are also checked against its
    // command's contract, as `call_command` checks a call: otherwise a key the command doesn't
    // take is dropped and the step builds something else (`solid.box` with `centred`, the key a
    // stored box has, placed the box by its corner). `warn` runs such a step and reports it,
    // and `strict` refuses it here or in the app, as before.
    let level = b.param_check();
    let refusal = match (b.in_process(), level) {
        (true, ParamCheck::Off) => solidcraft_engine::batch_preflight::check(steps, ParamCheck::Strict, &[]),
        (true, level) => solidcraft_engine::batch_preflight::check(steps, level, &[]),
        (false, ParamCheck::Off) => solidcraft_engine::batch_preflight::contracts(steps),
        (false, _) => None,
    };
    if let Some(refusal) = refusal {
        return preflight_refusal(refusal, steps, rollback, dry_run);
    }
    // A tool step's result as the tool would reply it: a `list_commands` step's catalog filtered,
    // a `measure {summary: true}` step's reply summarised.
    let narrow = |i: usize, v: Value| match narrows.iter().find(|(j, _)| *j == i) {
        Some((_, n)) => n.apply(v),
        None => v,
    };
    // An app that runs batches itself answers the whole batch in one request, so one frame
    // (#743). One too long for a control line goes step by step: the app would refuse it unrun.
    // The margin covers the envelope and the `allow_paths` the backend adds.
    let coalesce = a.get("coalesce_parameters").and_then(Value::as_bool).unwrap_or(false);
    let coalesce_edits = !step_deltas && a.get("coalesce_edits").and_then(Value::as_bool).unwrap_or(false);
    let mut params = json!({"commands": steps, "rollback": rollback});
    if coalesce && let Some(o) = params.as_object_mut() {
        o.insert("coalesce_parameters".into(), Value::Bool(true));
    }
    if coalesce_edits && let Some(o) = params.as_object_mut() {
        o.insert("coalesce_edits".into(), Value::Bool(true));
    }
    if timed && let Some(o) = params.as_object_mut() {
        o.insert("timings".into(), Value::Bool(true));
        o.insert("profile".into(), Value::Bool(profile));
    }
    // A dry run that reads nothing of the simulated design afterwards (no `expect`, no `report`):
    // an app that can runs it whole on a copy of the design and says so (`discarded`), leaving
    // the design as it was. One that does read it says only that it is a dry run, so the app keeps
    // none of its library picks. An app that does not know the field runs it as before.
    if dry_run && let Some(o) = params.as_object_mut() {
        let field = if expect.is_none() && !report { "discard" } else { "dry_run" };
        o.insert(field.into(), Value::Bool(true));
    }
    let fits_transport = params.to_string().len().saturating_add(64 * 1024) <= solidcraft_engine::MAX_LINE;
    let one_request = fits_transport && !step_deltas;
    // Oversized bridged dry runs go step by step: refuse unrecognized commands before taking a checkpoint.
    if dry_run
        && !one_request
        && b.has_ui()
        && let Some(mut refusal) = solidcraft_engine::batch_preflight::check(steps, solidcraft_engine::schema::ParamCheck::Off, &[])
    {
        if let Some(command) = &refusal.command {
            refusal.error = format!("this MCP server does not recognize `{command}`. Run it separately or use `rollback: false`");
        }
        return preflight_refusal(refusal, steps, rollback, dry_run);
    }
    // Taken back from here, not by the app.
    if (dry_run && (expect.is_some() || report) || (dry_run || rollback) && !one_request)
        && let Some(why) = steps.first().and_then(|step| opens_beside(b, step, a.get("document").unwrap_or(&Value::Null)))
    {
        return BatchOutcome::err(Value::String(format!("batch: {why}")));
    }
    // What the steps leave, for a rollback that takes back no one else's change.
    let mut own = OwnSteps::default();
    let dry_checkpoint = if dry_run {
        match own_checkpoint(b, steps) {
            Ok(v) => match v["checkpoint"].as_u64() {
                Some(id) => {
                    own = OwnSteps::begin(b);
                    Some(id)
                }
                None => {
                    return BatchOutcome::err(json!(
                        "batch: `dry_run: true` requires edit.checkpoint to roll back the design, but the backend returned no checkpoint id"
                    ));
                }
            },
            Err(e)
                if e.starts_with(crate::backend::NOT_RUNNING)
                    || e.starts_with(STILL_RUNNING)
                    || e.contains(crate::backend::REFUSED_UNRUN)
                    || e.starts_with(solidcraft_control::NOT_RUN) =>
            {
                return BatchOutcome::err(Value::String(e));
            }
            Err(e) => return BatchOutcome::err(json!(format!("batch: `dry_run: true` requires edit.checkpoint to roll back the design ({e})"))),
        }
    } else {
        None
    };
    // `report: true`: the design as it is before the first step, to set against what the batch
    // leaves (taken after the checkpoint, so a dry run's rollback covers nothing it changed).
    let before = report.then(|| crate::batch_report::Snapshot::take(b));
    if one_request {
        match b.call_batch(params) {
            Ok(mut r) => {
                if let Some(failed) = r.get_mut("failed")
                    && let (Some(command), Some(error)) = (failed.get("command").and_then(Value::as_str), failed.get("error").and_then(Value::as_str))
                {
                    let step_params = failed
                        .get("index")
                        .and_then(Value::as_u64)
                        .and_then(|i| usize::try_from(i).ok())
                        .and_then(|i| steps.get(i))
                        .and_then(|s| s.get("params"))
                        .unwrap_or(&Value::Null);
                    let error = enrich_command_error(command, step_params, command_error(command, error.to_string()));
                    if let Some(failed) = failed.as_object_mut() {
                        failed.insert("error".into(), Value::String(error));
                    }
                }
                let (mut reply, is_err) = batch_reply(&r, steps.len(), rollback, verbose, &narrow);
                // Ran on a copy: the design never changed, so the dry run's checkpoint is only dropped.
                if r.get("discarded").and_then(Value::as_bool) == Some(true)
                    && let Some(o) = reply.as_object_mut()
                {
                    o.insert("discarded".into(), Value::Bool(true));
                }
                if let Some(reporter) = &ctx.progress
                    && reporter.count() == 0
                {
                    let done = reply["completed"].as_u64().unwrap_or(steps.len() as u64) as usize;
                    let total = steps.len();
                    let message = if is_err { format!("batch stopped at step {done}/{total}") } else { format!("completed {done}/{total} steps") };
                    reporter.report(done as f64, Some(total as f64), Some(&message));
                }
                if delta && let Some(o) = reply.as_object_mut() {
                    o.insert(
                        "delta_note".into(),
                        json!("no delta per step: a batch with application layout steps and a rollback runs as one request in the app"),
                    );
                }
                return match dry_checkpoint {
                    // The app names the features its batch left failing (`failing`) itself.
                    Some(id) => finish_dry_run(b, id, &OwnSteps::default(), reply, is_err, expect, before.as_ref(), None),
                    None => {
                        let mut reply = reply;
                        if !is_err {
                            crate::batch_report::attach(b, before.as_ref(), &mut reply);
                        }
                        BatchOutcome { reply, is_error: is_err, expectation: None }
                    }
                };
            }
            // A newer app may know about tab-switching commands this server cannot preflight.
            Err(crate::backend::BatchCallError::AppRefused(e) | crate::backend::BatchCallError::Transport(e))
                if rollback && e.starts_with("engine.batch unavailable:") && e.ends_with("switches to another design") =>
            {
                forget_checkpoint(b, dry_checkpoint);
                return BatchOutcome::err(Value::String(e));
            }
            // Older apps and the headless session, or the app wants the steps one by one.
            Err(crate::backend::BatchCallError::AppRefused(e) | crate::backend::BatchCallError::Transport(e))
                if e.starts_with("unknown method") || e.starts_with("engine.batch unavailable") => {}
            // Explicit refusal or error returned by the app (`{"ok": false, "error": ...}`):
            // the app answered and did not lose the request.
            Err(crate::backend::BatchCallError::AppRefused(e)) => {
                if !e.starts_with(crate::backend::NOT_RUNNING) && !e.starts_with(STILL_RUNNING) && !e.contains(crate::backend::REFUSED_UNRUN) {
                    forget_checkpoint(b, dry_checkpoint);
                }
                return BatchOutcome::err(Value::String(e));
            }
            // The app may have run it: sending the steps again would apply them twice.
            Err(crate::backend::BatchCallError::Transport(e)) => {
                let msg = if dry_run {
                    format!(
                        "the app did not answer engine.batch ({e}); the dry run may have run without rolling back: inspect the design before sending it again"
                    )
                } else {
                    format!("the app did not answer engine.batch ({e}); it may have run: inspect the design before sending it again")
                };
                return BatchOutcome::err(Value::String(msg));
            }
        }
    }
    // Application layout is outside document checkpoints. Neither an unavailable
    // batch endpoint nor an oversized transport request authorizes a sequential
    // emulation of an atomic layout/mixed transaction.
    if atomic_layout {
        forget_checkpoint(b, dry_checkpoint);
        return atomic_layout_refusal(
            steps.len(),
            if fits_transport { solidcraft_engine::panels::Rule::Capability } else { solidcraft_engine::panels::Rule::CollectionLimit },
            if fits_transport {
                "authoritative atomic layout batch capability is unavailable"
            } else {
                "atomic layout batch exceeds transport size cap"
            },
        );
    }
    // Without the desktop's batch preflight, an unrecognized command could switch tabs.
    // Check IDs here and leave parameter checking to the app that executes the steps.
    if rollback
        && b.has_ui()
        && let Some(mut refusal) = solidcraft_engine::batch_preflight::check(steps, solidcraft_engine::schema::ParamCheck::Off, &[])
    {
        forget_checkpoint(b, dry_checkpoint);
        if let Some(command) = &refusal.command {
            refusal.error = format!("this MCP server does not recognize `{command}`. Run it separately or use `rollback: false`");
        }
        return preflight_refusal(refusal, steps, rollback, dry_run);
    }
    // From here the steps go one by one, so someone else can change the design between them, or turn
    // to another tab: steps that don't turn to one themselves are pinned to the design in front now
    // (#42039; a dry run is already, and so is a batch with something to ask after its steps). A step
    // that turns to a design names it for the steps after it.
    let unnamed = a.get("document").is_none_or(Value::is_null);
    let stays = |step: &Value| batch_step_command(step).is_some_and(|(id, _)| !changes_design(&json!({"command": id})));
    if b.document.is_null()
        && !dry_run
        && unnamed
        && steps.iter().all(stays)
        && let Some(design) = design_shown(b)
    {
        b.pin(json!(design));
    }
    b.takes_back = rollback || dry_run;
    let start = if dry_checkpoint.is_none() && rollback {
        let (start, from) = Undo::begin(b, steps);
        own = from;
        start
    } else {
        Undo::None
    };
    // Every feature's error before the first step, to name the features the batch leaves failing.
    // (An app that runs the whole batch names them itself.) Not when a step opens, starts or
    // switches to another design: feature ids say nothing across designs.
    let failures = (!steps.iter().any(changes_design)).then(|| crate::batch_report::Failures::read(b));
    let mut results = Vec::with_capacity(steps.len());
    let mut rows = Vec::new();
    let clock = timing::Clock::start();
    // The kernel's share can only be measured where the commands run: in this process.
    let profile = profile && b.in_process();
    let total = steps.len() as f64;
    // With `delta`, the design as the last step left it: the next step's "before".
    let mut last: Option<crate::step_delta::Snapshot> = None;
    // With `coalesce_parameters`, each run of plain parameter edits as one edit (#5822); a run
    // whose combined edit is refused goes step by step. With `coalesce_edits` on an in-process
    // session, consecutive edits on the positive list defer refreshes until the end of the run
    // (or the next model-reading step), replaying step by step from a local checkpoint on error.
    #[derive(Copy, Clone)]
    struct ActiveEditRun {
        plan_idx: usize,
        checkpoint: u64,
        results_len: usize,
        rows_len: usize,
    }
    let plan = solidcraft_engine::batch_params::plan(steps, coalesce);
    let mut plan_idx = 0;
    let mut defer_edits = coalesce_edits && b.in_process();
    let mut after_deferred = false;
    let mut active_run: Option<ActiveEditRun> = None;
    while let Some(run) = plan.get(plan_idx) {
        let mut replay_run = false;
        let singles = match run {
            solidcraft_engine::batch_params::BatchRun::Step(i) => vec![*i],
            solidcraft_engine::batch_params::BatchRun::Params { steps: indices, changes } => {
                if ctx.is_cancelled() {
                    let _ = b.set_defer_edit_refreshes(false);
                    if let Some(ar) = active_run.take() {
                        let _ = exec(b, "edit.restore_checkpoint", json!({"checkpoint": ar.checkpoint, "forget": true}));
                    }
                    let at = indices.first().copied().unwrap_or(results.len());
                    return cancel_batch(b, start, &own, dry_checkpoint, rollback, timed, rows, clock.ms(), steps, results, at);
                }
                let last_i = indices.last().copied().unwrap_or(0);
                let mut deferring = defer_edits && solidcraft_engine::batch_params::defers_to_next_edit(steps, last_i, true);
                if !after_deferred && deferring {
                    if let Some(rc) = exec(b, "edit.checkpoint", json!({"internal": true})).ok().and_then(|v| v["checkpoint"].as_u64()) {
                        active_run = Some(ActiveEditRun { plan_idx, checkpoint: rc, results_len: results.len(), rows_len: rows.len() });
                    } else {
                        deferring = false;
                    }
                }
                let in_run = deferring || after_deferred;
                after_deferred = deferring;
                let watch = step_deltas.then(|| step_before(b, &mut last));
                let combined = solidcraft_engine::batch_params::combined_params(changes);
                let _ = b.set_defer_edit_refreshes(deferring);
                let (r, took) = timing::time(profile, || exec(b, "parameters.change", combined.clone()));
                let _ = b.set_defer_edit_refreshes(false);
                own.ran(b, "parameters.change", r.is_ok());
                match r {
                    Ok(v) => {
                        if timed {
                            rows.push(took.to_json(indices.first().copied().unwrap_or(0), "parameters.change"));
                        }
                        let d = watch.map(|ms| step_after(b, &mut last, "parameters.change", &v, ms));
                        let mut run_res: Vec<Value> = solidcraft_engine::batch_params::step_results(steps, indices, &v)
                            .into_iter()
                            .map(|v| if verbose { v } else { compact(v) })
                            .collect();
                        if let Some((d, ms)) = d {
                            let index = indices.last().copied();
                            ctx.log_step(batch_row(index, "parameters.change", &combined, Ok(&d)));
                            attach_delta(run_res.last_mut(), d);
                            note_delta_ms(timed, &mut rows, ms);
                        }
                        results.extend(run_res);
                        if in_run
                            && !deferring
                            && let Some(ar) = active_run.take()
                        {
                            let _ = exec(b, "edit.restore_checkpoint", json!({"checkpoint": ar.checkpoint, "forget": true}));
                        }
                        let done = results.len();
                        ctx.report_progress(done as f64, Some(total), Some(&format!("step {done}/{}: parameters.change", steps.len())));
                        plan_idx += 1;
                        continue;
                    }
                    Err(_) => {
                        if in_run
                            && let Some(ar) = active_run.take()
                            && exec(b, "edit.restore_checkpoint", json!({"checkpoint": ar.checkpoint})).is_ok()
                        {
                            results.truncate(ar.results_len);
                            rows.truncate(ar.rows_len);
                            after_deferred = false;
                            defer_edits = false;
                            plan_idx = ar.plan_idx;
                            continue;
                        }
                        after_deferred = false;
                        indices.clone()
                    }
                }
            }
        };
        for i in singles {
            if ctx.is_cancelled() {
                let _ = b.set_defer_edit_refreshes(false);
                if let Some(ar) = active_run.take() {
                    let _ = exec(b, "edit.restore_checkpoint", json!({"checkpoint": ar.checkpoint, "forget": true}));
                }
                return cancel_batch(b, start, &own, dry_checkpoint, rollback, timed, rows, clock.ms(), steps, results, i);
            }
            let Some(step) = steps.get(i) else { continue };
            let mut deferring = defer_edits && solidcraft_engine::batch_params::defers_to_next_edit(steps, i, true);
            if !after_deferred && deferring {
                if let Some(rc) = exec(b, "edit.checkpoint", json!({"internal": true})).ok().and_then(|v| v["checkpoint"].as_u64()) {
                    active_run = Some(ActiveEditRun { plan_idx, checkpoint: rc, results_len: results.len(), rows_len: rows.len() });
                } else {
                    deferring = false;
                }
            }
            let in_run = deferring || after_deferred;
            after_deferred = deferring;
            let command = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str);
            let switches = changes_design(step);
            let watch = (step_deltas && !switches && command.is_some_and(crate::step_delta::applies_to)).then(|| step_before(b, &mut last));
            let params = step.get("params").cloned().filter(|p| !p.is_null()).unwrap_or(json!({}));
            let _ = b.set_defer_edit_refreshes(deferring);
            let (r, took) = timing::time(profile, || match command {
                Some(id) => exec_step(b, id, params.clone(), dry_run),
                None => Err("missing `command`".to_string()),
            });
            let _ = b.set_defer_edit_refreshes(false);
            if let Some(id) = command {
                own.ran(b, id, r.is_ok());
            }
            if timed {
                rows.push(took.to_json(i, command.unwrap_or_default()));
            }
            match r {
                Ok(v) => {
                    if switches && unnamed && !b.in_process() && !command.is_some_and(|id| rereads_design(id, Some(&params))) {
                        // Without a name in the reply, the steps go to the design shown.
                        b.pin(v.get("document_id").filter(|id| id.is_string()).cloned().unwrap_or_default());
                    }
                    if watch.is_none() {
                        // A step with no delta may still change the design (`edit.undo` keeps no
                        // undo step), or switch to another one: the next delta reads it afresh.
                        last = None;
                    }
                    let d = watch.map(|ms| step_after(b, &mut last, command.unwrap_or_default(), &v, ms));
                    let mut v = narrow(i, v);
                    if !verbose {
                        v = compact(v);
                    }
                    if let Some((d, ms)) = d {
                        ctx.log_step(batch_row(Some(i), command.unwrap_or_default(), &params, Ok(&d)));
                        attach_delta(Some(&mut v), d);
                        note_delta_ms(timed, &mut rows, ms);
                    }
                    results.push(v);
                    if in_run
                        && !deferring
                        && let Some(ar) = active_run.take()
                    {
                        let _ = exec(b, "edit.restore_checkpoint", json!({"checkpoint": ar.checkpoint, "forget": true}));
                    }
                    let done = i + 1;
                    let label = command.unwrap_or("step");
                    ctx.report_progress(done as f64, Some(total), Some(&format!("step {done}/{}: {label}", steps.len())));
                }
                Err(e) => {
                    if in_run
                        && let Some(ar) = active_run.take()
                        && exec(b, "edit.restore_checkpoint", json!({"checkpoint": ar.checkpoint})).is_ok()
                    {
                        results.truncate(ar.results_len);
                        rows.truncate(ar.rows_len);
                        after_deferred = false;
                        defer_edits = false;
                        plan_idx = ar.plan_idx;
                        replay_run = true;
                        break;
                    }
                    if let Some(ar) = active_run.take() {
                        let _ = exec(b, "edit.restore_checkpoint", json!({"checkpoint": ar.checkpoint, "forget": true}));
                    }
                    if watch.is_some() {
                        ctx.log_step(batch_row(Some(i), command.unwrap_or_default(), &params, Err(&e)));
                    }
                    // A step still running in the app was not cancelled: the rollback first waits for
                    // it (the backend does), so a restored checkpoint takes it back too.
                    let running = e.starts_with(STILL_RUNNING);
                    if let Some(id) = dry_checkpoint {
                        let mut failed = json!({"index": i, "command": command, "error": e});
                        let mut applied: Vec<usize> = (0..i).collect();
                        if running {
                            failed["still_running"] = json!(true);
                            applied.push(i);
                        }
                        let reply = json!({
                            "ok": false,
                            "completed": i,
                            "failed": failed,
                            "rolled_back": false,
                            "undone": 0,
                            "applied": applied,
                            "not_run": (i + 1..steps.len()).collect::<Vec<_>>(),
                            "results": results,
                        });
                        return finish_dry_run(b, id, &own, with_timings(reply, timed, rows, clock.ms()), true, None, None, None);
                    }
                    let (went_back, undone, refused) = start.rollback(b, i, &own);
                    // Only a rollback asked for is reported as one.
                    let rolled_back = rollback && went_back;
                    let mut failed = json!({"index": i, "command": command, "error": e});
                    // Applied: the steps before it, unless rolled back; and the step itself while it
                    // still runs, as it will apply when it finishes.
                    let mut applied: Vec<usize> = if rolled_back { Vec::new() } else { (0..i).collect() };
                    if running && !rolled_back {
                        failed["still_running"] = json!(true);
                        applied.push(i);
                    }
                    let mut reply = json!({
                        "ok": false,
                        "completed": i,
                        "failed": failed,
                        "rolled_back": rolled_back,
                        "undone": undone,
                        "applied": applied,
                        "not_run": (i + 1..steps.len()).collect::<Vec<_>>(),
                        "results": results,
                    });
                    if let Some(why) = refused {
                        reply["rollback_refused"] = json!(why);
                    }
                    return BatchOutcome::err(with_timings(reply, timed, rows, clock.ms()));
                }
            }
        }
        if !replay_run {
            plan_idx += 1;
        }
    }
    if let Some(ar) = active_run.take() {
        let _ = exec(b, "edit.restore_checkpoint", json!({"checkpoint": ar.checkpoint, "forget": true}));
    }
    let mut reply = with_timings(json!({"ok": true, "completed": results.len(), "results": results}), timed, rows, clock.ms());
    if let Some(id) = dry_checkpoint {
        return finish_dry_run(b, id, &own, reply, false, expect, before.as_ref(), failures.as_ref());
    }
    if let Some(failures) = &failures {
        note_failing(b, failures, &mut reply);
    }
    crate::batch_report::attach(b, before.as_ref(), &mut reply);
    start.finish(b, &mut reply);
    if let Some(o) = reply.as_object_mut().filter(|_| b.beside.is_some()) {
        b.name_design(o);
    }
    BatchOutcome::ok(reply)
}

/// Before a step that gets a delta: make sure the design as it is now has been read (the step
/// before usually read it already). Returns the milliseconds that took.
pub(crate) fn step_before(b: &mut dyn Backend, last: &mut Option<crate::step_delta::Snapshot>) -> f64 {
    let clock = timing::Clock::start();
    if last.is_none() {
        *last = Some(crate::step_delta::Snapshot::take(b));
    }
    clock.ms()
}

/// After a step that went through: its delta against `last`, which becomes the design as it is
/// now; and the milliseconds the delta took, `ms_before` included.
pub(crate) fn step_after(
    b: &mut dyn Backend,
    last: &mut Option<crate::step_delta::Snapshot>,
    command: &str,
    reply: &Value,
    ms_before: f64,
) -> (Value, f64) {
    let clock = timing::Clock::start();
    let after = crate::step_delta::Snapshot::take(b);
    let d = last.as_ref().map_or(Value::Null, |before| crate::step_delta::between(command, before, &after, reply));
    *last = Some(after);
    (d, ms_before + clock.ms())
}

/// A `batch` step's row for the step log.
fn batch_row<'a>(index: Option<usize>, command: &'a str, params: &'a Value, outcome: Result<&'a Value, &'a str>) -> crate::step_log::Row<'a> {
    crate::step_log::Row { tool: "batch", index, command, params, outcome, expect: None, expectation: None }
}

/// Put `delta` on a step's result.
fn attach_delta(result: Option<&mut Value>, d: Value) {
    let Some(v) = result else { return };
    if !v.is_object() {
        *v = json!({"result": v.take()});
    }
    v["delta"] = d;
}

/// With `timings`, the delta's time on the step's row.
fn note_delta_ms(timed: bool, rows: &mut [Value], ms: f64) {
    if timed && let Some(row) = rows.last_mut().and_then(Value::as_object_mut) {
        row.insert("delta_ms".into(), json!(timing::round_ms(ms)));
    }
}

/// Abort a per-step `batch` cleanly when MCP `notifications/cancelled` arrives mid-batch,
/// rolling back completed steps when `rollback` is enabled.
#[allow(clippy::too_many_arguments)]
fn cancel_batch(
    b: &mut dyn Backend,
    start: Undo,
    own: &OwnSteps,
    dry_checkpoint: Option<u64>,
    rollback: bool,
    timed: bool,
    rows: Vec<Value>,
    total_ms: f64,
    steps: &[Value],
    results: Vec<Value>,
    at: usize,
) -> BatchOutcome {
    let completed = results.len();
    let command = steps.get(at).and_then(|s| s.get("command").or_else(|| s.get("id"))).and_then(Value::as_str);
    if let Some(id) = dry_checkpoint {
        let reply = json!({
            "ok": false,
            "cancelled": true,
            "completed": completed,
            "failed": {"index": at, "command": command, "error": "cancelled: batch was cancelled by client"},
            "rolled_back": false,
            "undone": 0,
            "applied": (0..completed).collect::<Vec<_>>(),
            "not_run": (at..steps.len()).collect::<Vec<_>>(),
            "results": results,
        });
        return finish_dry_run(b, id, own, with_timings(reply, timed, rows, total_ms), true, None, None, None);
    }
    let (went_back, undone, refused) = start.rollback(b, completed, own);
    let rolled_back = rollback && went_back;
    let applied: Vec<usize> = if rolled_back { Vec::new() } else { (0..completed).collect() };
    let mut reply = json!({
        "ok": false,
        "cancelled": true,
        "completed": completed,
        "failed": {"index": at, "command": command, "error": "cancelled: batch was cancelled by client"},
        "rolled_back": rolled_back,
        "undone": undone,
        "applied": applied,
        "not_run": (at..steps.len()).collect::<Vec<_>>(),
        "results": results,
    });
    if let Some(why) = refused {
        reply["rollback_refused"] = json!(why);
    }
    BatchOutcome::err(with_timings(reply, timed, rows, total_ms))
}

/// `reply` with `timings` and `total_ms` when they were asked for.
fn with_timings(mut reply: Value, timed: bool, rows: Vec<Value>, total_ms: f64) -> Value {
    if timed && let Some(o) = reply.as_object_mut() {
        o.insert("timings".into(), Value::Array(rows));
        o.insert("total_ms".into(), json!(timing::round_ms(total_ms)));
    }
    reply
}

/// The `batch` reply from the app's `engine.batch` answer, shaped as the per-step path shapes it.
fn batch_reply(r: &Value, len: usize, rollback: bool, verbose: bool, narrow: &dyn Fn(usize, Value) -> Value) -> (Value, bool) {
    let results: Vec<Value> = r["results"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, v)| narrow(i, v))
        .map(|v| if verbose { v } else { compact(v) })
        .collect();
    let (mut reply, error) = match r.get("failed").filter(|f| !f.is_null()) {
        None => (json!({"ok": true, "completed": results.len(), "results": results}), false),
        Some(failed) => {
            let completed = r["completed"].as_u64().map_or(results.len(), |c| c as usize).min(len);
            // `rolled_back` tells whether the design went back, not whether a rollback was asked
            // for (#3242): an app that says so is believed; an older one went back when it undid
            // every completed step (none completed: nothing to take back).
            let went_back = r.get("rolled_back").and_then(Value::as_bool).unwrap_or_else(|| r["undone"].as_u64() == Some(completed as u64));
            let rolled_back = rollback && went_back;
            let applied: Vec<usize> = if rolled_back { Vec::new() } else { (0..completed).collect() };
            (
                json!({
                    "ok": false,
                    "completed": r["completed"],
                    "failed": failed,
                    "rolled_back": rolled_back,
                    "undone": r["undone"],
                    "applied": applied,
                    // An app that refused the batch before its first step says what didn't run.
                    "not_run": r.get("not_run").filter(|v| v.is_array()).cloned().unwrap_or_else(|| json!((completed + 1..len).collect::<Vec<_>>())),
                    "results": results,
                }),
                true,
            )
        }
    };
    // The app timed the steps where they ran, and names the features its batch left failing.
    if let Some(o) = reply.as_object_mut() {
        for k in ["timings", "total_ms", "document_id", "kept_open"] {
            if let Some(v) = r.get(k).filter(|v| !v.is_null()) {
                o.insert(k.into(), v.clone());
            }
        }
        // Why the design a batch opened beside another one was not taken back.
        if o.contains_key("kept_open")
            && let Some(note) = r.get("note")
        {
            o.insert("note".into(), note.clone());
        }
        if !error && let Some(v) = r.get("failing").filter(|v| v.as_array().is_some_and(|list| !list.is_empty())) {
            o.insert("failing".into(), v.clone());
        }
    }
    (reply, error)
}

/// `measure {summary: true}`: an `inspect.measure` reply cut down to what checks a stage against
/// computed numbers: per body `name`, `volume_mm3`, `bbox`, `faces` and `closed` (a body that
/// could not be measured keeps its `error`), `body_count` and the total volume, with the reply's
/// `warnings` (bodies left out of the totals, #34440). An `items`
/// reply is small already and goes through as it is.
pub(crate) fn measure_summary(v: Value) -> Value {
    let Some(o) = v.as_object() else { return v };
    if !o.contains_key("bodies") {
        return v;
    }
    let bodies: Vec<Value> = o
        .get("bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|b| {
            let mut s = Map::new();
            let keys: &[&str] = if b.get("error").is_some() { &["name", "error"] } else { &["name", "volume_mm3", "bbox", "faces", "closed"] };
            for k in keys {
                s.insert((*k).to_string(), b.get(*k).cloned().unwrap_or(Value::Null));
            }
            Value::Object(s)
        })
        .collect();
    let mut total = Map::new();
    total.insert("volume_mm3".into(), o.get("total").and_then(|t| t.get("volume_mm3")).cloned().unwrap_or(Value::Null));
    if let Some(bbox) = o.get("total").and_then(|t| t.get("bbox")).filter(|b| !b.is_null()) {
        total.insert("bbox".into(), bbox.clone());
    }
    let mut out = json!({
        "body_count": o.get("body_count").cloned().unwrap_or_else(|| json!(bodies.len())),
        "bodies": bodies,
        "total": Value::Object(total),
    });
    for key in ["offset", "truncated", "warnings"] {
        if let Some(val) = o.get(key) {
            out[key] = val.clone();
        }
    }
    out
}

/// A `[x, y, z]` JSON array as numbers.
fn xyz(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let p = [a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?];
    p.iter().all(|c| c.is_finite()).then_some(p)
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// One cylinder as `body_topology {faces: "cylinders"}` reports it: the faces that lie on it,
/// merged by equal radius and the same axis line.
struct TopoCylinder {
    radius: f64,
    origin: [f64; 3],
    /// Unit length.
    axis: [f64; 3],
    /// Distances along `axis` from `origin` of the points found on the cylinder so far.
    extent: Option<(f64, f64)>,
    names: Vec<Value>,
}

/// How far a point lies from the cylinder's axis line, and how far along it from the origin.
fn axial(c: &TopoCylinder, p: [f64; 3]) -> (f64, f64) {
    let d = sub(p, c.origin);
    let along = dot(d, c.axis);
    let off = cross(d, c.axis);
    (dot(off, off).sqrt(), along)
}

/// Does `p` lie on the cylinder's surface, within `tol`?
fn on_cylinder(c: &TopoCylinder, p: [f64; 3], tol: f64) -> bool {
    (axial(c, p).0 - c.radius).abs() <= tol
}

fn widen(c: &mut TopoCylinder, p: [f64; 3]) {
    let t = axial(c, p).1;
    c.extent = Some(match c.extent {
        Some((lo, hi)) => (lo.min(t), hi.max(t)),
        None => (t, t),
    });
}

/// Positions and axes that agree within this are one cylinder (mm).
const CYLINDER_TOL: f64 = 1e-3;

/// `body_topology {faces: "cylinders"}`: the cylindrical faces of `model.faces`, the halves the
/// kernel splits one cylinder into merged (equal radius, the same axis line: origin on the axis,
/// direction up to sign), each with the extent along its axis that the body's own points on the
/// cylinder span (the faces' `point`s and the ends and midpoints of the edges lying on it). Built
/// from what `model.faces` and `model.edges` already reply, so it needs nothing of the kernel.
fn topology_cylinders(faces: &Value, edges: &Value) -> Value {
    let mut found: Vec<TopoCylinder> = Vec::new();
    for f in faces.as_array().into_iter().flatten() {
        let c = &f["cylinder"];
        let (Some(radius), Some(origin), Some(axis)) = (c["radius"].as_f64(), xyz(&c["origin"]), xyz(&c["axis"])) else { continue };
        let len = dot(axis, axis).sqrt();
        if !radius.is_finite() || radius <= 0.0 || !len.is_finite() || len < 1e-9 {
            continue;
        }
        let axis = [axis[0] / len, axis[1] / len, axis[2] / len];
        // The same cylinder: the same radius and axis direction (either way round), and this
        // face's origin on that axis line.
        let same = |k: &TopoCylinder| {
            let off = cross(sub(origin, k.origin), k.axis);
            (k.radius - radius).abs() <= CYLINDER_TOL && dot(k.axis, axis).abs() >= 1.0 - 1e-6 && dot(off, off).sqrt() <= CYLINDER_TOL
        };
        let name = f.get("name").cloned().unwrap_or(Value::Null);
        let at = match found.iter().position(same) {
            Some(i) => i,
            None => {
                found.push(TopoCylinder { radius, origin, axis, extent: None, names: Vec::new() });
                found.len() - 1
            }
        };
        if let Some(k) = found.get_mut(at) {
            k.names.push(name);
            if let Some(p) = xyz(&f["point"]) {
                widen(k, p);
            }
        }
    }
    // The ends of the cylinder: the vertices of the edges that lie on it (a circle's ends and
    // midpoint are on it; an edge of another face at most touches it in two points).
    for e in edges.as_array().into_iter().flatten() {
        let (Some(start), Some(mid), Some(end)) = (xyz(&e["start"]), xyz(&e["mid"]), xyz(&e["end"])) else { continue };
        for c in &mut found {
            let tol = CYLINDER_TOL.max(c.radius * 1e-4);
            if [start, mid, end].iter().all(|p| on_cylinder(c, *p, tol)) {
                widen(c, start);
                widen(c, end);
            }
        }
    }
    found
        .into_iter()
        .map(|c| {
            let mut v = json!({"radius": c.radius, "origin": c.origin, "axis": c.axis, "names": c.names});
            if let (Some((lo, hi)), Some(o)) = (c.extent, v.as_object_mut()) {
                o.insert("extent".into(), json!([lo, hi]));
            }
            v
        })
        .collect()
}

/// A `created` list longer than this (a drawing of hundreds of curves) is left out of a compact
/// reply and counted instead (`curve_count` and the like, as `point_count`): the ids are no
/// sequence an agent could derive, each kind of curve counts on its own. `sketch.inspect` has them.
const COMPACT_LIST: usize = 20;

/// A command's result without what the design already had (`execute` or `batch` with `verbose: false`): a
/// feature's full body list (its created, changed and removed bodies stay), and the sketch ids
/// a sketch command repeats outside `created`. Long `created` lists are counted instead of listed,
/// and so are an export's repeated mesh warnings; a null `warning`, a `display_value` equal to
/// `value` and a script already written to `path` are left out.
pub(crate) fn compact(mut v: Value) -> Value {
    let Some(o) = v.as_object_mut() else { return v };
    if o.contains_key("created_bodies") {
        o.remove("bodies");
    }
    if let Some(created) = o.get("created").cloned() {
        for k in ["points", "curves", "constraints", "dimensions"] {
            if o.get(k).is_some_and(|x| created.get(k) == Some(x)) {
                o.remove(k);
            }
        }
    }
    // More new points than the new curves have ends (an offset's spline poles, #9180): agents
    // refer to those curves by id, so the points only fill the context. Keep how many there were.
    if let Some(created) = o.get_mut("created").and_then(Value::as_object_mut) {
        let count = |k: &str| created.get(k).and_then(Value::as_array).map_or(0, Vec::len);
        let (points, curves) = (count("points"), count("curves"));
        if curves > 0 && points > 2 * curves {
            created.remove("points");
            created.insert("point_count".into(), json!(points));
        }
    }
    if let Some(created) = o.get_mut("created").and_then(Value::as_object_mut) {
        for (k, count) in
            [("points", "point_count"), ("curves", "curve_count"), ("constraints", "constraint_count"), ("dimensions", "dimension_count")]
        {
            let Some(n) = created.get(k).and_then(Value::as_array).map(Vec::len).filter(|n| *n > COMPACT_LIST) else { continue };
            created.remove(k);
            created.insert(count.into(), json!(n));
        }
    }
    compact_moved_points(o);
    crate::mesh_warnings::compact(o);
    // A step that built without a warning says so by leaving it out. A null `error` stays: clients
    // read `error` to tell a feature that failed from one that built.
    if o.get("warning").is_some_and(Value::is_null) {
        o.remove("warning");
    }
    // A number in its own unit that is the same as `value` (a new parameter in mm) says nothing more.
    if o.get("display_value").is_some_and(|d| d.as_f64().is_some() && o.get("value").and_then(Value::as_f64) == d.as_f64()) {
        o.remove("display_value");
    }
    // A script written to a file is in the file: the reply names the file and its size (#18831).
    // An older app gives no size; its reply keeps the script, as the agent can't tell it was written.
    if o.get("path").is_some_and(Value::is_string) && o.get("bytes").is_some_and(Value::is_u64) && o.get("script").is_some_and(Value::is_object) {
        o.remove("script");
    }
    v
}

/// `sketch.move_points` answers one `{point, to, at, reached}` row per move (#15864). A compact
/// reply counts the moves, says whether all of them reached their targets, and lists only the
/// moves that did not, under `not_reached`. Its empty `created` is left out too. A `moved` that
/// is not such a list (a count, a flag or names, as other commands answer) stays as it is.
fn compact_moved_points(o: &mut Map<String, Value>) {
    let Some(rows) = o.get("moved").and_then(Value::as_array) else { return };
    if rows.is_empty() || !rows.iter().all(|r| r.get("reached").is_some_and(Value::is_boolean) && r.get("to").is_some()) {
        return;
    }
    let count = rows.len();
    let missed: Vec<Value> = rows.iter().filter(|r| r.get("reached") != Some(&Value::Bool(true))).cloned().collect();
    o.remove("moved");
    o.insert("moved_count".into(), json!(count));
    o.insert("reached".into(), json!(missed.is_empty()));
    if !missed.is_empty() {
        let missed: Vec<Value> = missed
            .into_iter()
            .map(|mut r| {
                if let Some(m) = r.as_object_mut() {
                    m.remove("reached");
                }
                r
            })
            .collect();
        o.insert("not_reached".into(), Value::Array(missed));
    }
    let empty = |c: &Value| c.as_object().is_some_and(|m| m.values().all(|x| x.as_array().is_some_and(Vec::is_empty)));
    if o.get("created").is_some_and(empty) {
        o.remove("created");
    }
}

/// Why `check_parameters` left the design as it is. [`own_steps::REFUSED`] offers undo, which here
/// would first take back the other change.
const CHANGED_MEANWHILE: &str = "someone else changed the design while the values were tried (or the app finished rebuilding a design saved by \
     another version), and going back would have removed that change";

/// `check_parameters`: try parameter values and put the design back (#3380). The checkpoint is
/// taken before anything changes; whatever happens after it, the design is restored, and a
/// restore that fails is an error saying the values are still in. It is not restored when someone
/// else changed it meanwhile, as that would take their change back ([`OwnSteps`]). Every agent
/// session that changed a parameter to see its effect spent three to five calls on this loop, and
/// one saved the design with the test values still in it.
fn check_parameters(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options) -> Value {
    let (changes, reports, narrow) = match check_parameters_args(a) {
        Ok(x) => x,
        Err(e) => return text_result(&Value::String(e), true, opts),
    };
    // A name the design has no parameter of is refused before the checkpoint, so nothing
    // changes: `parameters.change` would make one.
    let previous = match known_parameters(b, &changes) {
        Ok(previous) => previous,
        Err(e) => return text_result(&Value::String(e), true, opts),
    };
    let Some(id) = own_checkpoint(b, &[]).ok().and_then(|v| v["checkpoint"].as_u64()) else {
        let e = "check_parameters: this app has no edit.checkpoint to put the design back with; use set_parameter and measure, and set the values back yourself";
        return text_result(&json!(e), true, opts);
    };
    let mut own = OwnSteps::begin(b);
    let outcome = try_parameters(b, &changes, &reports, &narrow, &mut own);
    match (outcome, own.go_back(b, id)) {
        (Ok(mut reply), Ok(())) => {
            reply["restored"] = json!(true);
            text_result(&reply, false, opts)
        }
        (Err(e), Ok(())) => text_result(&json!({"error": e, "restored": true, "note": "the design is back as it was"}), true, opts),
        (outcome, Err(restore_error)) => {
            let mut reply = match outcome {
                Ok(r) => r,
                Err(e) => json!({"error": e}),
            };
            reply["restored"] = json!(false);
            if restore_error == own_steps::CLOSED {
                reply["restore_error"] = json!(restore_error);
                return text_result(&reply, true, opts);
            }
            if !previous.is_empty() {
                reply["previous"] = Value::Object(previous);
            }
            // Undo would take back someone else's change first.
            reply["note"] = json!(if own_steps::explained(&restore_error) {
                "THE DESIGN MAY STILL HOLD THE TRIED VALUES: read them with parameters.list, and set them back with set_parameter, not undo, before saving"
            } else {
                "THE DESIGN STILL HOLDS THE TRIED VALUES: the checkpoint could not be restored. Set them back with set_parameter (or undo) before saving"
            });
            reply["restore_error"] = if restore_error == own_steps::REFUSED { json!(CHANGED_MEANWHILE) } else { json!(restore_error) };
            text_result(&reply, true, opts)
        }
    }
}

/// How small `check_parameters`'s reports are: only these bodies (`None`: all), and `measure`
/// summarised as the measure tool's `summary: true`.
struct ReportScope {
    bodies: Option<Vec<String>>,
    summary: bool,
}

/// `check_parameters`'s arguments, checked before anything is sent: the values to try (a
/// number or an expression each, as `set_parameter` takes its `value`), what to report and how
/// small.
fn check_parameters_args(a: &Map<String, Value>) -> Result<(Map<String, Value>, Vec<&'static str>, ReportScope), String> {
    let set = a.get("set").and_then(Value::as_object).ok_or("check_parameters: `set` must be an object of parameter name: value")?;
    if set.is_empty() {
        return Err("check_parameters: `set` is empty; give at least one parameter name: value".into());
    }
    let mut changes = Map::new();
    for (name, v) in set {
        let name = name.trim();
        if name.is_empty() {
            return Err("check_parameters: a parameter name in `set` is empty".into());
        }
        if !matches!(v, Value::Number(_) | Value::String(_)) {
            let shown: String = name.chars().take(64).collect();
            return Err(format!("check_parameters: `set.{shown}` must be a number (mm) or an expression, as set_parameter's `value`"));
        }
        changes.insert(name.to_string(), v.clone());
    }
    let reports = match a.get("report").filter(|r| !r.is_null()) {
        None => REPORTS.to_vec(),
        Some(r) => {
            let items = r.as_array().ok_or("check_parameters: `report` must be an array of measure, cylinders, errors")?;
            let mut out: Vec<&'static str> = Vec::new();
            for item in items {
                let Some(known) = item.as_str().and_then(|s| REPORTS.iter().copied().find(|r| *r == s)) else {
                    return Err(format!("check_parameters: `report` items must be one of {}", REPORTS.join(", ")));
                };
                if !out.contains(&known) {
                    out.push(known);
                }
            }
            out
        }
    };
    let bodies = match a.get("bodies").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => {
            let names = v
                .as_array()
                .and_then(|l| l.iter().map(|n| n.as_str().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string)).collect::<Option<Vec<_>>>())
                .filter(|l| !l.is_empty())
                .ok_or("check_parameters: `bodies` must be a list of body names")?;
            Some(names)
        }
    };
    let summary = match a.get("summary").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => v.as_bool().ok_or("check_parameters: `summary` must be true or false")?,
    };
    Ok((changes, reports, ReportScope { bodies, summary }))
}

/// Refuse a name the design has no parameter of, before anything changes, and give the expression
/// each named parameter has now. An app without `parameters.list` is not asked; the change itself
/// then tells.
fn known_parameters(b: &mut dyn Backend, changes: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let Ok(list) = exec(b, "parameters.list", json!({})) else { return Ok(Map::new()) };
    let Some(rows) = list["parameters"].as_array() else { return Ok(Map::new()) };
    let names: Vec<&str> = rows.iter().filter_map(|r| r["name"].as_str()).collect();
    let shown = |n: &str| format!("`{}`", n.chars().take(64).collect::<String>());
    let unknown: Vec<String> = changes.keys().filter(|n| !names.contains(&n.as_str())).map(|n| shown(n)).collect();
    if unknown.is_empty() {
        let named = rows.iter().filter_map(|r| Some((r["name"].as_str()?, r["expression"].as_str()?)));
        return Ok(named.filter(|(name, _)| changes.contains_key(*name)).map(|(name, now)| (name.to_owned(), json!(now))).collect());
    }
    let user: Vec<String> = rows.iter().filter(|r| r["source"] == "user").filter_map(|r| r["name"].as_str()).take(40).map(shown).collect();
    let have = if user.is_empty() { "no user parameters".to_string() } else { format!("user parameters {}", user.join(", ")) };
    Err(format!("check_parameters: no parameter {}; the design has {have} (parameters.list shows every parameter)", unknown.join(", ")))
}

/// Apply the values and read back what was asked for: what each parameter is now, the
/// features rebuilt, and the reports.
fn try_parameters(
    b: &mut dyn Backend,
    changes: &Map<String, Value>,
    reports: &[&str],
    scope: &ReportScope,
    own: &mut OwnSteps,
) -> Result<Value, String> {
    let (values, recomputed) = apply_parameters(b, changes, own)?;
    let mut reply = json!({"set": changes, "values": values, "recomputed": recomputed});
    // The bodies and each feature's state: one cheap read serves `errors` and `cylinders`.
    let design = if reports.iter().any(|r| *r != "measure") || scope.bodies.is_some() {
        Some(b.call("document.inspect", json!({"measure": false}))?)
    } else {
        None
    };
    // A body named in `bodies` that the design doesn't have (now) is an error that names them.
    if let (Some(want), Some(d)) = (&scope.bodies, &design) {
        let names: Vec<String> = d["bodies"].as_array().into_iter().flatten().filter_map(|body| body["name"].as_str()).map(str::to_string).collect();
        if let Some(missing) = want.iter().find(|n| !names.contains(n)) {
            return Err(format!("check_parameters: no body `{missing}` (bodies: {})", name_list(&names)));
        }
    }
    for r in reports {
        match *r {
            "measure" => {
                let p = match &scope.bodies {
                    Some(names) => json!({"bodies": names}),
                    None => json!({}),
                };
                let m = exec(b, "inspect.measure", p)?;
                reply["measure"] = if scope.summary { measure_summary(m) } else { m };
            }
            "errors" => {
                if let Some(d) = &design {
                    let pick = |key: &str| -> Value {
                        let rows = d["timeline"].as_array().into_iter().flatten().filter(|f| !f[key].is_null());
                        Value::Array(rows.map(|f| json!({"feature": f["id"], "name": f["name"], key: f[key]})).collect())
                    };
                    reply["errors"] = pick("error");
                    reply["warnings"] = pick("warning");
                    let params = d["params"].as_array().into_iter().flatten().filter(|p| !p["error"].is_null());
                    reply["parameter_errors"] = Value::Array(params.map(|p| json!({"name": p["name"], "error": p["error"]})).collect());
                }
            }
            "cylinders" => {
                if let Some(d) = &design {
                    let mut bodies: Vec<String> =
                        d["bodies"].as_array().into_iter().flatten().filter_map(|body| body["name"].as_str()).map(str::to_string).collect();
                    if let Some(want) = &scope.bodies {
                        bodies.retain(|n| want.contains(n));
                    }
                    reply["cylinders"] = Value::Array(cylinders(b, &bodies));
                }
            }
            _ => {}
        }
    }
    Ok(reply)
}

/// Set the values with one `parameters.change {changes}`, so the design rebuilds once. An app
/// without `changes` (it asks for `name`, or refuses the key) gets one `parameters.change` per
/// name instead; any other refusal (an expression that does not evaluate) is the error. Returns
/// each parameter's value now and the features rebuilt.
fn apply_parameters(b: &mut dyn Backend, changes: &Map<String, Value>, own: &mut OwnSteps) -> Result<(Map<String, Value>, Value), String> {
    let mut change = |params: Value| {
        let reply = exec(b, "parameters.change", params);
        own.ran(b, "parameters.change", reply.is_ok());
        reply
    };
    match change(solidcraft_engine::batch_params::combined_params(changes)) {
        Ok(v) => Ok((v["changed"].as_object().cloned().unwrap_or_default(), v["recomputed"].clone())),
        Err(e) if e.contains("`name`") || e.contains("`changes`") => {
            let mut values = Map::new();
            let mut recomputed = 0u64;
            for (name, expression) in changes {
                let v = change(json!({"name": name, "expression": expression}))?;
                values.insert(name.clone(), v["value"].clone());
                recomputed += v["recomputed"].as_u64().unwrap_or(0);
            }
            Ok((values, json!(recomputed)))
        }
        Err(e) => Err(e),
    }
}

/// Every cylindrical face of these bodies (`model.faces`), the halves one cylinder is split
/// into merged.
fn cylinders(b: &mut dyn Backend, bodies: &[String]) -> Vec<Value> {
    let mut out = Vec::new();
    for body in bodies {
        match exec(b, "model.faces", json!({"body": body})) {
            Ok(f) => out.extend(merge_cylinders(body, f["faces"].as_array().map(Vec::as_slice).unwrap_or(&[]))),
            Err(e) => out.push(json!({"body": body, "error": e})),
        }
    }
    out
}

/// One cylinder of a body: the faces on it (one, or the halves a kernel splits it into).
struct Cylinder {
    radius: f64,
    origin: [f64; 3],
    axis: [f64; 3],
    faces: Vec<Value>,
    name: Value,
    area: f64,
}

fn vec3(v: &Value) -> Option<[f64; 3]> {
    let a = v.as_array()?;
    match (a.first()?.as_f64(), a.get(1)?.as_f64(), a.get(2)?.as_f64()) {
        (Some(x), Some(y), Some(z)) if x.is_finite() && y.is_finite() && z.is_finite() => Some([x, y, z]),
        _ => None,
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The cylindrical faces of one body as cylinders: faces with the same radius on the same
/// axis line are one cylinder, whatever point on the axis and whichever direction each half
/// reports. The origin is the axis point closest to the world origin and the axis points so
/// that its first non-zero component is positive, so the same cylinder reads the same whichever
/// kernel built it.
fn merge_cylinders(body: &str, faces: &[Value]) -> Vec<Value> {
    let mut found: Vec<Cylinder> = Vec::new();
    for f in faces {
        let c = &f["cylinder"];
        let (Some(radius), Some(origin), Some(axis)) = (c["radius"].as_f64(), vec3(&c["origin"]), vec3(&c["axis"])) else { continue };
        let len = dot(axis, axis).sqrt();
        if !(radius > 0.0) || !radius.is_finite() || !(len > 0.0) {
            continue;
        }
        let mut axis = axis.map(|x| x / len);
        if axis.iter().find(|x| x.abs() > 1e-9).is_some_and(|x| *x < 0.0) {
            // A zero component stays 0.0, not -0.0.
            axis = axis.map(|x| if x.abs() > 1e-9 { -x } else { 0.0 });
        }
        let t = dot(origin, axis);
        let origin = [origin[0] - t * axis[0], origin[1] - t * axis[1], origin[2] - t * axis[2]];
        let tol = 1e-4 * radius.max(1.0);
        let area = f["area"].as_f64().unwrap_or(0.0);
        let same = |k: &Cylinder| {
            let d = [k.origin[0] - origin[0], k.origin[1] - origin[1], k.origin[2] - origin[2]];
            (k.radius - radius).abs() <= tol && dot(k.axis, axis) >= 1.0 - 1e-8 && dot(d, d).sqrt() <= tol
        };
        match found.iter_mut().find(|k| same(k)) {
            Some(k) => {
                k.faces.push(f["index"].clone());
                k.area += area;
            }
            None => found.push(Cylinder { radius, origin, axis, faces: vec![f["index"].clone()], name: f["name"].clone(), area }),
        }
    }
    found
        .into_iter()
        .map(|k| json!({"body": body, "radius": k.radius, "origin": k.origin, "axis": k.axis, "faces": k.faces, "name": k.name, "area": k.area}))
        .collect()
}

static SHOT: AtomicU64 = AtomicU64::new(0);

/// `screenshot`: render or capture to a file, return it as an MCP image content block.
fn screenshot(b: &mut dyn Backend, a: &Map<String, Value>) -> Value {
    match capture(b, a) {
        Ok((png, info)) => solidcraft_mcp_server::image_result(&png, "image/png", info.to_string()),
        Err(e) => text_result(&Value::String(e), true, Options::default()),
    }
}

/// Shared render helper for Conjure's automatic screenshots, `capture_views` and `cross_section`.
pub(crate) fn capture_model_png(b: &mut dyn Backend, a: &Map<String, Value>) -> Result<(Vec<u8>, Value), String> {
    capture(b, a)
}

/// `compare_picture`: run the engine comparison, which writes the overlay PNG to a scratch file
/// (as a screenshot is), and hand the picture back as an MCP image block, the numbers as text: an
/// agent sees the picture, and no command reply carries it as text.
fn compare_picture(b: &mut dyn Backend, a: &Map<String, Value>, opts: Options) -> Value {
    let n = SHOT.fetch_add(1, Ordering::Relaxed);
    let scratch = match crate::ScratchPicture::new(&format!("compare-{n}")) {
        Ok(p) => p,
        Err(e) => return text_result(&Value::String(e), true, opts),
    };
    let path = scratch.path();
    let mut params = pick(a, &["reference", "view", "camera", "bodies", "crop_px", "crop_fraction", "part_fills_crop", "fit", "rows"]);
    params["overlay"] = json!(path);
    let ran = exec(b, "inspect.compare_picture", params);
    let png = vfs::read(path, MAX_IMAGE_BYTES).map_err(|e| format!("{path}: {e} (is the app on another machine?)"));
    scratch.done(ran.as_ref().err().map(String::as_str));
    match ran {
        Ok(mut info) => {
            if let Some(obj) = info.as_object_mut() {
                obj.remove("overlay");
            }
            match png {
                Ok(png) => solidcraft_mcp_server::image_result(&png, "image/png", info.to_string()),
                Err(e) => {
                    info["overlay_error"] = json!(e);
                    json!({"content": [{"type": "text", "text": info.to_string()}]})
                }
            }
        }
        Err(e) => text_result(&Value::String(e), true, opts),
    }
}

/// Reading back a file the app writes for this server. An app a server follows without
/// `--allow-path` judges the write with its open design's folder, which this server does not know
/// (`Backend::design_path`), so for the reads made through this the file counts too (#39798). Its
/// folder does not, and a server with `--allow-path` keeps to its own folders. The server of the app's
/// Assistant, which the app starts with the Assistant's own working folder, is as one that follows: the
/// app adds the open design's folder to its requests as well.
///
/// Where the path leads is taken before the app is asked to write, and only a file there counts: a
/// link put in its place afterwards is refused, not followed. Read only what the app confirmed.
pub(crate) struct ReadBack(Option<std::path::PathBuf>);

impl ReadBack {
    pub(crate) fn before_writing(b: &dyn Backend, path: &str) -> ReadBack {
        let assistants = |s: &vfs::PathScope| {
            let work = solidcraft_engine::recovery::assistant_dir();
            vfs::destination(&work.to_string_lossy()).is_some_and(|work| s.roots().contains(&work))
        };
        let scope = vfs::current_scope().filter(|s| !b.in_process() && (s.follows_open_design() || assistants(s)));
        ReadBack(scope.and_then(|s| vfs::destination(path).filter(|file| !s.contains(file))))
    }

    /// Whether the file is read only because the app wrote it: this server's own folders did not
    /// hold it before the app was asked. Never judged again, as the path may lead elsewhere since.
    pub(crate) fn needed(&self) -> bool {
        self.0.is_some()
    }

    pub(crate) fn run<T>(&self, read: impl FnOnce() -> T) -> T {
        match (vfs::current_scope(), &self.0) {
            (Some(scope), Some(file)) => vfs::scoped(Some(scope.with_file_to_read(file)), read),
            _ => read(),
        }
    }
}

fn capture(b: &mut dyn Backend, a: &Map<String, Value>) -> Result<(Vec<u8>, Value), String> {
    if let Some(path) = str_arg(a, "path").filter(|p| !p.trim().is_empty()) {
        return capture_to(b, a, path, true);
    }
    let scratch = crate::ScratchPicture::new(&format!("shot-{}", SHOT.fetch_add(1, Ordering::Relaxed)))?;
    let captured = capture_to(b, a, scratch.path(), false);
    scratch.done(captured.as_ref().err().map(String::as_str));
    captured
}

/// [`capture`] through the file `path`, which the reply names when the caller keeps it.
fn capture_to(b: &mut dyn Backend, a: &Map<String, Value>, path: &str, keep: bool) -> Result<(Vec<u8>, Value), String> {
    // Reject degree-valued FOV upfront with a clear radians suggestion instead of a generic camera failure.
    if let Some(fov) = a.get("camera").and_then(|c| c.get("fov")).and_then(Value::as_f64)
        && (!fov.is_finite() || !(0.0..std::f64::consts::PI).contains(&fov))
    {
        return Err(format!(
            "screenshot: camera `fov` is {fov}, but must be a number of radians from 0 up to, but not including, π (0 is orthographic; e.g. 0.56 rad ≈ 32°), not degrees"
        ));
    }
    // Guides, thread marks and labels shape a model render; the window shows what it shows.
    let guides: Vec<(&str, bool)> =
        ["grid", "axes", "threads"].into_iter().filter_map(|k| a.get(k).and_then(Value::as_bool).map(|v| (k, v))).collect();
    let labels = match a.get("labels").filter(|v| !v.is_null()) {
        Some(v) if v.as_str() == Some("bodies") => true,
        Some(_) => return Err("screenshot: `labels` must be \"bodies\"".into()),
        None => false,
    };
    let transparent = a.get("transparent").and_then(Value::as_bool).unwrap_or(false);
    if transparent && labels {
        return Err("screenshot: `transparent` and `labels` cannot be used together".into());
    }
    let targeted_document = a.get("document").is_some_and(|v| !v.is_null());
    // Bodies hidden, isolated or faded in this picture only: a model render of a copy.
    let shown: Vec<(&str, Value)> =
        solidcraft_engine::view::PICTURE_SHOWN_KEYS.into_iter().filter_map(|k| a.get(k).filter(|v| !v.is_null()).map(|v| (k, v.clone()))).collect();
    let window = match str_arg(a, "source") {
        Some("model") => false,
        Some("window") if labels => return Err("screenshot: `labels` applies to model renders; use source \"model\"".into()),
        Some("window") if transparent => return Err("screenshot: `transparent` applies to model renders; use source \"model\"".into()),
        Some("window") if !shown.is_empty() => {
            return Err("screenshot: `hide`, `isolate` and `opacity` apply to model renders; use source \"model\"".into());
        }
        Some("window") if !guides.is_empty() => {
            return Err(
                "screenshot: `grid`, `axes` and `threads` apply to model renders; use source \"model\" (the window shows what it shows)".into()
            );
        }
        Some("window") => true,
        _ => b.has_ui() && guides.is_empty() && !targeted_document && !labels && !transparent && shown.is_empty(),
    };
    if labels && !b.supports_body_labels()? {
        return Err(crate::backend::BODY_LABELS_NOT_ADVERTISED.into());
    }
    let apply = |b: &mut dyn Backend, params: Value| b.call("engine.execute", json!({"command": "view.apply", "params": params}));
    match (str_arg(a, "view"), a.get("camera").filter(|c| !c.is_null())) {
        (Some(_), Some(_)) => return Err("screenshot: give `view` or `camera`, not both".into()),
        (None, Some(c)) => {
            apply(b, json!({"camera": c}))?;
        }
        (Some(v), None) if VIEWS.contains(&v) => {
            b.call("ui.view", json!({"view": v}))?;
            // Turning to a standard view also frames the model (like a axis view click).
            if v != "fit" && v != "home" {
                b.call("ui.view", json!({"view": "fit"}))?;
            }
        }
        // A saved named view.
        (Some(v), None) => {
            apply(b, json!({"view": v}))?;
        }
        (None, None) => {}
    }
    // `fit: true` frames the model from where the camera now looks; a standard view did already,
    // but `home` keeps a saved home camera as it is.
    if a.get("fit").and_then(Value::as_bool) == Some(true) && !str_arg(a, "view").is_some_and(|v| VIEWS.contains(&v) && v != "home") {
        b.call("ui.view", json!({"view": "fit"}))?;
    }
    let back = ReadBack::before_writing(b, path);
    let size = |k: &str, d: u64| a.get(k).and_then(Value::as_u64).unwrap_or(d).clamp(16, 4096);
    let render = |b: &mut dyn Backend| {
        let mut params = json!({"path": path, "width": size("width", 960), "height": size("height", 600)});
        for (k, v) in &guides {
            params[*k] = json!(v);
        }
        if labels {
            params["labels"] = json!("bodies");
        }
        if transparent {
            params["transparent"] = json!(true);
        }
        for (k, v) in &shown {
            params[*k] = v.clone();
        }
        // The view was fitted to the design; this picture shows other bodies than it does.
        if !shown.is_empty() && (a.get("fit").and_then(Value::as_bool) == Some(true) || str_arg(a, "view") == Some("fit")) {
            params["fit"] = json!(true);
        }
        b.call("ui.render", params)
    };
    let asked_window = str_arg(a, "source") == Some("window");
    let mut fallback = None;
    let (info, source) = if window {
        match b.call("ui.screenshot", json!({"path": path})) {
            Ok(v) => (v, "window"),
            // Asked for the window: say why there is none, so the caller can show it or ask for
            // a model render (#1677).
            Err(e) if asked_window => {
                return Err(format!("screenshot: the window gave no picture ({e}); show the window, or use source \"model\""));
            }
            // No presented frame (minimised or hidden window): a model render, and the reply says so.
            Err(e) => {
                fallback = Some(e);
                (render(b)?, "model")
            }
        }
    } else {
        (render(b)?, "model")
    };
    let png = back
        .run(|| vfs::read(path, MAX_IMAGE_BYTES))
        .map_err(|e| format!("{path}: {e} (is the app on another machine?)"))
        // The path may name another file here than it does for an app on another machine, so
        // outside this server's folders only a picture is handed over. In them the app may have
        // written another format, by the file's extension.
        .and_then(|picture| {
            if picture.starts_with(b"\x89PNG") || !back.needed() {
                Ok(picture)
            } else {
                Err(format!("{path}: not a PNG picture (is the app on another machine?)"))
            }
        })?;
    let (w, h) = match source {
        "model" => (json!(size("width", 960)), json!(size("height", 600))),
        _ => (info.get("width").cloned().unwrap_or(Value::Null), info.get("height").cloned().unwrap_or(Value::Null)),
    };
    let bytes = png.len();
    let mut reply = json!({"source": source, "path": keep.then_some(path), "width": w, "height": h, "bytes": bytes});
    if let Some(why) = fallback {
        reply["fallback"] = json!(format!("the window gave no picture ({why}); this is a model render"));
    }
    // What drew a model render (gpu, gpu-software or cpu), and the warning a CPU render carries.
    for k in ["renderer", "warning"] {
        if let Some(v) = info.get(k).filter(|v| !v.is_null()) {
            reply[k] = v.clone();
        }
    }
    if labels {
        let fields = ["labelled", "unlabelled", "hidden"];
        if info.get("labels").and_then(Value::as_str) != Some("bodies") || fields.iter().any(|k| !info[*k].is_array()) {
            return Err("screenshot: the model renderer did not return body labels; if connected to the app, update it and try again".into());
        }
        reply["labels"] = json!("bodies");
        for k in fields {
            reply[k] = info[k].clone();
        }
    }
    Ok((png, reply))
}
