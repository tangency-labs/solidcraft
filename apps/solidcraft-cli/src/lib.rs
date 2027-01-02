//! SolidCraft headless command line.
//!
//! ```text
//! solidcraft-cli run <script.json|-|design.sc|part.step|mesh.3mf> [--in design|part.step|mesh.3mf] [--out FILE]... [--save FILE] [--quiet] [--results] [--timings] [--profile] [--json-out FILE] [--allow-errors] [--fail-on-import-warnings] [--fail-on-missing-fonts]
//!                    [--param-check off|warn|strict] [--quality standard|fine|finest | --chord MM] [--flat-faces shaped|compact] [--curved-faces shaped|chord]
//!                    [--purpose interchange|distribution] [--script-relative]
//!                    [--param NAME=EXPR]... [--params-file FILE.json]
//! solidcraft-cli eval <script.json|design.sc|part.step> [--in design.sc|part.step] [--json-out FILE] [--allow-errors] [--fail-on-import-warnings] [--fail-on-missing-fonts] [--fail-on-warnings] (alias: inspect) measurements as JSON
//! solidcraft-cli check <design.sc|script.json> [--drawing ID|NAME] [--sheet ID|NAME] [--json-out FILE] Check Drawing on its drawings; exit 1 on findings
//! solidcraft-cli script <design.sc> [--out script.json]     the design's history as a command script
//! solidcraft-cli textconv <design.sc|design.json|drawing.scdwg|template.scdwgt> a design, drawing or template file as text, for git diff
//! solidcraft-cli export-snapshot <design.sc> --out snapshot.json [--param NAME=VALUE]... [--tolerance MM | --relative-tolerance SHARE] [--body NAME]... [--suppress ID]... [--edits edits.json] [--record]
//!                                                             the exchange snapshot analysis tools read (docs/formats/exchange-snapshot.md)
//! solidcraft-cli bench-open <design.sc | part.step> [--parse-only] [--save OUT.sc] [--display LEVEL [--edit NAME EXPR]] [--ops script.json] loading timings as JSON lines
//! solidcraft-cli bench-agent [--scale F] [--save F] [--script-out F] a ~1,300-body design built command by command, timed
//! solidcraft-cli bench-assistant --connect 127.0.0.1:PORT [--token T] --base-url URL --model NAME [--tasks 1,2,5] [--repeat N]
//!                                 [--timeout-s 300] [--json out.json] [--markdown out.md]
//!                                                             the standard Assistant model test (#4851) on a running app
//! solidcraft-cli snapshot <script.json|design> [--in design|part.step] --out shot.png [--width W] [--height H] [--view iso|front|top|…|NAME | --camera JSON] [--no-grid] [--no-axes] [--threads] [--transparent] [--labels bodies] [--quality LEVEL] [--supersample 1|2]
//!                                                             [--body NAME:opacity=0.3,color=#rrggbb]... [--tool NAME]... [--section z=27] [--param NAME=EXPR]... [--params-file FILE.json]
//! solidcraft-cli thumbnail <design.sc> --out picture.png      the preview picture saved in the design, without opening it
//! solidcraft-cli exec [--in design.sc|part.step] [--save FILE] <command> [json-params] run one command on an empty design or --in
//! solidcraft-cli commands [FILTER] [--schemas]              the command registry as JSON, with --schemas each command's JSON Schemas
//! solidcraft-cli recipe <recipe.json>                         translate an oracle recipe to a script
//! solidcraft-cli oracle <case-dir>...                         replay recipes and compare with expected.json
//! solidcraft-cli kernel-cases [--json] [--dumps=DIR] [--validation=MODE] <case-dir>... the kernel regression rig (tests/kernel-cases)
//! solidcraft-cli mcp [--headless] [--in design|script] [--connect HOST:PORT [--token T]] [--allow-path DIR]... [--allow-any-path] [--require-allow-path]
//!                    [--param-check off|warn|strict] [--render-gpu] [--compact] [--structured] [--all-tools] [--step-mode] [--step-log FILE] [--conjure [--conjure-text-only]]
//!                    [--http 127.0.0.1:PORT [--http-token-file FILE] [--http-info-file FILE] [--http-session-designs]]
//!                                                             MCP server on stdio or local loopback Streamable HTTP (docs/mcp.md)
//! solidcraft-cli mcp setup [--dry-run] [--client NAME] [--live] (alias: mcp install) add it to OpenCode, Claude Desktop, Claude Code, Cursor
//! solidcraft-cli plugin check <folder|plugin.zip> [--json]    what Install and a call would refuse, with fixes
//! solidcraft-cli plugin test <folder|plugin.zip> [--json] [--out DIR] [--require-cases]  run the plugin's tests/*.json on the real host
//! solidcraft-cli licences                                     SolidCraft's licence and the third-party licences
//! solidcraft-cli icon --out F.png|F.ico [--size N]             the app icon (packaging; drawn, not a file)
//!
//! --plugin-limits FILE.json (local sessions only)              user plugin resource ceilings; connected desktops use their own preferences
//! --plugins-dir DIR (local sessions only)                     installed plugins (default: the app's own)
//! --keep-plugin-approvals (local sessions only)               keep plugin approvals between runs, in the plugins folder's grant store
//! --debug (with any command)                                  SolidCraft's debug log on stderr (or RUST_LOG=LEVEL)
//! --max-file-size SIZE (with any command)                     read STEP and design files up to SIZE (2GB, 1500MB; at most 16GB)
//! ```
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod bench_agent;
mod bench_assistant;
mod check;
mod compare;
mod crashes;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(dead_code)]
#[path = "../evaluation_source.rs"]
mod evaluation_source_script;
#[cfg(test)]
mod evaluation_source_tests;
mod fuzz;
// The kernel rig's cases and the STEP oracle run and trace the kernel's own calls: a build with no
// kernel (`kernel-stub`) has none to run, and answers both commands with that.
#[cfg(feature = "solidcore")]
mod kernel_cases;
#[cfg(feature = "solidcore")]
mod kernel_cases_export;
mod logger;
#[cfg(feature = "solidcore")]
mod oracle;
mod plugin;
mod preview;
mod profiling;
mod recipe;
mod render;
#[cfg(all(test, feature = "kernel-scx", feature = "solidcore"))]
mod scx_tests;
// The STEP oracle's mesh comparisons, used by it alone.
#[cfg(feature = "solidcore")]
mod spatial;
mod textconv;
mod thumbnail;

use std::process::ExitCode;

use serde_json::{Value, json};
use solidcraft_viewport::app_icon;

use solidcraft_engine::Session;
use solidcraft_engine::view::Guides;

/// One command the CLI takes: the name to type, the usage it prints for `--help`,
/// and whether the top-level usage lists it (an alias answers to another command's name).
struct Command {
    name: &'static str,
    usage: &'static str,
    listed: bool,
}

/// `run`'s lines in the usage.
const USAGE_RUN: &str = "  solidcraft-cli run <script.json|-|design.sc|part.step> [--in design.sc|part.step] [--out FILE]... [--save FILE] [--quiet] [--results] [--timings] [--profile] [--profile-out trace.json] [--json-out FILE] [--allow-errors] [--fail-on-import-warnings] [--fail-on-missing-fonts] [--validation each_step|each_feature|off]\n                     [--param-check off|warn|strict] [--quality standard|fine|finest | --chord MM] [--flat-faces shaped|compact] [--curved-faces shaped|chord]\n                     [--purpose interchange|distribution] [--script-relative]\n                     [--param NAME=EXPR]... [--params-file FILE.json]\n  solidcraft-cli run --in <design.sc|part.step> [--out FILE]...\n      (missing sketch fonts warn on stderr; --fail-on-missing-fonts exits 1 before --out or --save, even with --allow-errors)\n      (--fail-on-import-warnings exits 1 on any STEP, mesh or point cloud input warning before running a script\n       or writing the design, exports or report, even with --allow-errors; a script step that imports such a file\n       with a warning fails, so the run stops there)\n      (a timeline feature that fails fails the run and nothing is written for --out or --save; --allow-errors writes them\n       anyway. A file the script's own steps wrote, as file.save does, is already written: the error names it)\n      (a body the kernel cannot measure is left out of the totals, so they are not the whole part: the run names it\n       on stderr and fails, as a failed feature does; --allow-errors exits 0 anyway)\n      (a step of the script that fails stops the run, with --allow-errors too: nothing is written for --out or --save, the\n       error names the files the steps before it reported, and --results gives {results: those of the steps before it,\n       error: {step, command, error}}, to --json-out FILE as well)\n      (-: read the command script or recipe as JSON from stdin)\n      (--quality: how closely an STL, OBJ or 3MF --out follows curved faces, as file.export's quality: a chord of\n       2e-4, 5e-5 or 1e-5 of each body's size, never under 1 µm, default standard)\n      (--chord MM: instead of --quality, one chord tolerance in mm (0.001 to 1000) for every body in a mesh --out;\n       refused with --quality)\n      (--flat-faces compact: the faces on a plane of an STL, OBJ or 3MF --out meshed from their boundary alone, so a box is 12\n       triangles; --curved-faces chord: the curved faces refined to the chord alone, not shaped to a 25° smallest angle; as\n       file.export's flat_faces and curved_faces, default shaped for both; a --out in another format is written as before,\n       and with no mesh --out at all either is refused)\n      (--purpose distribution: an OpenUSD --out for viewers, such as a .usdz for AR Quick Look on an iPhone: meshes only,\n       the pictures shown on the model, Y up; interchange, the default, is for CAD: exact shapes beside the meshes, Z up;\n       as file.export's purpose; refused when no --out is OpenUSD)\n      (--validation: when SMLib's full check runs on the features computed (diagnostics.validation), default each_feature)\n      (--param-check checks each step against its command's contract: warn reports on stderr, strict stops the run)\n      (--param NAME=EXPR sets an existing parameter as parameters.change does, before the script's own commands run and without\n       touching the file; repeat it to set several, applied in the order given. --params-file FILE.json holds {\"NAME\": \"EXPR\", ...},\n       applied before any --param. The first step that sets a parameter the script adds itself (parameters.add) takes the value\n       given instead, so a script can be a template; its later parameters.change steps still apply. A script given as --in is\n       refused. An unknown name, a missing `=` or a bad expression fails the run. Also taken by eval and snapshot)\n      (--script-relative runs command file paths from the positional script's folder; command-line file paths\n       stay relative to the caller's folder, which remains the default for scripts without this option)\n      (--timings prints {timings: [{index, command, ms}], total_ms} for a script, with --results its results too;\n       --profile adds each command's profile: {boolean_ms, tessellate_ms, other_ms}, the kernel's share)\n      (--profile also records where the time goes, SMLib's calls, kernel operations, features, commands and import stages,\n       and prints the table to stderr: count, total, self time and longest per span; --profile-out FILE writes the spans\n       as a Chrome trace for chrome://tracing or ui.perfetto.dev; SOLIDCRAFT_PROFILE=1 does the same for any command)\n";
/// `eval`'s lines in the usage.
const USAGE_SKILL: &str = "  solidcraft-cli skill [NAME [FILE]]\n      (the guides for AI agents that ship in this build, the ones the MCP server's skill_reference serves. An agent that\n       writes command scripts for run reads the solidcraft-modeling guide and its reference.md before its first command.\n       Alone: each guide, when to use it and its files. NAME prints that guide's SKILL.md; FILE names another of its\n       files, such as reference.md)\n";

const USAGE_EVAL: &str = "  solidcraft-cli eval <script.json|design.sc|part.step> [--in design.sc|part.step] [--json-out FILE] [--allow-errors] [--fail-on-import-warnings] [--fail-on-missing-fonts] [--fail-on-warnings] [--quiet] [--profile] [--profile-out trace.json] [--validation each_step|each_feature|off]     (alias: inspect)\n  solidcraft-cli eval --in <script.json|design.sc|part.step> [--json-out FILE]\n      (missing sketch fonts warn on stderr; --fail-on-missing-fonts exits 1 after the report, even with --allow-errors)\n      (--fail-on-warnings lists every timeline feature that has a warning on stderr and exits 1 after the report, even with\n       --allow-errors; without it a warning is only in the report, as the feature's warning in timeline)\n      (--fail-on-import-warnings as for run, before running a script or writing a report)\n      (with both inputs, runs the positional script on --in before measuring; does not automatically save the modified design)\n      (--json-out FILE writes the JSON that run (with --results, else the measurement) and eval print to FILE instead of stdout,\n       as plain UTF-8: a shell's > can re-encode it, e.g. Windows PowerShell adds a byte-order mark)\n      (--profile, --profile-out and --validation as for run; --quiet prints no report to stdout, as for run: the exit status\n       still says whether a feature failed or a body could not be measured, and a --json-out file is still written)\n      (a body the kernel cannot measure is left out of the totals, so they are not the whole part: eval names it on stderr\n       and exits 1, as a failed feature does; --allow-errors exits 0 anyway)\n";
/// `check`'s lines in the usage.
const USAGE_CHECK: &str = "  solidcraft-cli check <design.sc|script.json> [--drawing ID|NAME] [--sheet ID|NAME] [--json-out FILE]\n      (Check Drawing, drawing.check, on each drawing of the design, or the one --drawing names, by id or name: prints\n       {drawings: [{id, name, check: drawing.check's reply}], findings: the total}, or writes it to --json-out FILE;\n       --sheet checks that sheet only; exits with 1 when anything is found, after the report, and on an error, with none)\n";
/// `script`'s lines in the usage.
const USAGE_SCRIPT: &str = "  solidcraft-cli script <design.sc|script.json> [--out script.json]\n      (the design's history as a command script that eval and run replay)\n";
/// `textconv`'s lines in the usage.
const USAGE_TEXTCONV: &str = "  solidcraft-cli textconv <design.sc|design.json|drawing.scdwg|template.scdwgt>\n      (prints a design, drawing or template file as text for git diff. A container's container.json comes first on one line, then\n       its design or drawing, laid out as a .json save lays it out. Then each other file it holds gets one line with its\n       size and SHA-256. The model cache, the preview and plugin caches are left out, since a save or a plugin writes them afresh. A file it cannot show prints\n       one line with its size and SHA-256 and still exits 0. The user guide's Designs in Git section has the git setup.)\n";
/// `export-snapshot`'s lines in the usage.
const USAGE_EXPORT_SNAPSHOT: &str = "  solidcraft-cli export-snapshot <design.sc> --out snapshot.json [--param NAME=VALUE]... [--tolerance MM | --relative-tolerance SHARE] [--body NAME]... [--suppress ID]... [--edits edits.json] [--record]\n      (the design evaluated at the parameter values given, as the exchange snapshot analysis tools read: parameters, materials,\n       a welded mesh per body with named, typed faces, edges and corners, and the feature timeline; docs/formats/exchange-snapshot.md.\n       --suppress F<ID> rebuilds without that feature; --edits applies a JSON array of edits (suppress, partition, split_face) after it. VALUE is a number in the parameter's\n       own unit or an expression (`3 cm`, `width / 2`); --tolerance is the chord tolerance in mm, --relative-tolerance a share\n       of each body's size (default 2e-4); --body keeps only the bodies named; --record adds each body's exact B-rep; the JSON is the same bytes for the same input)\n";
/// `bench-open`'s lines in the usage.
const USAGE_BENCH_OPEN: &str = "  solidcraft-cli bench-open <design.sc | part.step> [--parse-only] [--save OUT.sc] [--display LEVEL [--edit NAME EXPR]] [--ops script.json] [--profile] [--profile-out trace.json]\n      (--profile and --profile-out as for run)\n      (--ops: after opening, run each command of the script and undo it, timing the command, the\n       evaluations it caused and the view it leaves: placing and meshing what changed)\n";
/// `bench-agent`'s lines in the usage.
const USAGE_BENCH_AGENT: &str = "  solidcraft-cli bench-agent [--scale F] [--save design.sc] [--script-out script.json]\n";
/// `bench-assistant`'s lines in the usage.
const USAGE_BENCH_ASSISTANT: &str = "  solidcraft-cli bench-assistant --connect 127.0.0.1:PORT [--token T] --base-url URL --model NAME [--tasks 1,2,5] [--repeat N] [--timeout-s 300] [--json out.json] [--markdown out.md]\n";
/// `snapshot`'s lines in the usage.
const USAGE_SNAPSHOT: &str = "  solidcraft-cli snapshot <script.json|design> [--in design.sc|part.step] --out shot.png [--width W] [--height H] [--view NAME | --camera JSON] [--no-grid] [--no-axes] [--threads] [--transparent] [--labels bodies]\n      [--body NAME:opacity=0.3,color=#rrggbb]... [--tool NAME]... [--section z=27] [--quality coarse|normal|fine|ultra] [--supersample 1|2]\n      [--param NAME=EXPR]... [--params-file FILE.json]\n  solidcraft-cli snapshot --in <design.sc|part.step> --out shot.png ...\n      (as with run, --in starts from a design and the script runs on top of it; an option snapshot doesn't take is an error;\n       --param NAME=EXPR and --params-file FILE.json override existing parameters of the design before any script runs, without\n       touching the file, as in run and eval;\n       --view: iso, front, back, top, bottom, left, right, or the name of a view saved in the design with view.save;\n       --camera: {target: [x,y,z], yaw, pitch, distance, fov?} in mm and radians, as the MCP screenshot takes it (docs/mcp.md);\n       --no-grid and --no-axes leave the ground grid (on Z 0) and the origin's axes out of the picture;\n       --threads: draw the marks of cosmetic threads, as the app does (left out by default);\n       --transparent: a transparent background instead of the gradient: alpha 0 where nothing is drawn,\n         the model opaque, its anti-aliased edges and see-through bodies partly so; drawn twice (over black\n         and over white), so it takes about twice as long; the grid and the axes stay unless left out;\n       --labels bodies: put body names or numbers on the model and list labelled, unlabelled and hidden bodies in the JSON reply;\n       --body: how one body is drawn, as appearance.assign takes it: opacity 0-1 (below 1 is see-through, so what is inside\n         it shows) and color #rrggbb, either or both, once per body;\n       --tool: draw this body solid in the tool colour and every other body see-through, so a cut's or a join's tool body\n         is visible inside the material it meets; NAME may also be a part inserted by parts.insert or file.insert_step, or\n         one of its placements, by the name it was given: the bodies inside it are drawn; a later --body overrides it;\n       --section: cut the model as inspect.section does, so the inside shows: z=27 (the plane through that world\n         coordinate, keeping the smaller side), add ,flip to keep the other side, or XY, XZ, YZ, or its own JSON;\n       --quality: the display quality the bodies are meshed at, as the app's setting (default normal);\n       --supersample: on a GPU, draw the picture this many times larger each way and filter it down, as the app's\n         Supersampling (default 2 on a hardware GPU, 1 on a software one; pictures use the GPU's best anti-aliasing, up to 8x))\n";
/// `thumbnail`'s lines in the usage.
const USAGE_THUMBNAIL: &str = "  solidcraft-cli thumbnail <design.sc> --out picture.png\n      (writes the preview picture a save keeps in the design, without opening the design or drawing it again;\n       a design with no saved picture is an error; snapshot draws a new picture)\n";
/// `render`'s lines in the usage.
const USAGE_RENDER: &str = "  solidcraft-cli render <script.json|design> --out image.png [--setup NAME] [--width W] [--height H] [--transparent] [--overwrite] [--timeout SECONDS]\n      [--progressive] [--samples N] [--max-depth N] [--seed N] [--exposure EV] [--lighting FILE.json] [--environment FILE.json] [--tone-map reinhard|aces_fitted] [--legacy-memory-admission]\n      --legacy-memory-admission skips available-RAM checks; fixed shared/host budgets and allocation limits still apply.\n";
/// `exec`'s lines in the usage.
const USAGE_EXEC: &str = "  solidcraft-cli exec [--in design.sc|part.step] [--save FILE] <command> [json-params]\n      (runs one command on an empty design or on --in; --save writes the resulting design)\n";
/// `commands`'s lines in the usage.
const USAGE_COMMANDS: &str = "  solidcraft-cli commands [FILTER] [--schemas] | --id COMMAND\n      (the command registry as JSON; FILTER keeps the commands whose id contains it, in any case, e.g. `commands config`;\n       --schemas adds each command's input and output JSON Schemas (`input`, `output`; null for a command without one yet),\n         for generating bindings: the output depends only on the build, so the same build always prints the same bytes;\n       --id COMMAND prints that one command's documentation and its input and output schemas, as MCP's describe_command does)\n";
/// `recipe`'s lines in the usage.
const USAGE_RECIPE: &str = "  solidcraft-cli recipe <recipe.json>\n";
/// `oracle`'s lines in the usage.
const USAGE_ORACLE: &str = "  solidcraft-cli oracle <case-dir>... [--json]\n";
/// `kernel-cases`'s lines in the usage.
const USAGE_KERNEL_CASES: &str = "  solidcraft-cli kernel-cases <case-dir>... [--json] [--dumps=DIR] [--export=DIR] [--validation=each_step|each_feature|off] [--certify=on|off]\n      (the kernel regression rig, tests/kernel-cases, on SMLib; --dumps: each case's\n       failing SMLib calls leave their inputs for replay in DIR/<area>-<case>; --export: each case's\n       kernel operations, input records and expected values for solidcore's rig, in DIR/<area>/<case>.json; --validation: when SMLib's\n       full check runs (diagnostics.validation), default each_feature;\n       --certify=off: the cases built as designs with Certify Geometry off are, for comparison; default on)\n";
/// `fuzz`'s lines in the usage.
const USAGE_FUZZ: &str =
    "  solidcraft-cli fuzz [--from N] [--count N] [--jobs J] [--timeout S] [--steps N] [--minimise] [--out DIR] [--report FILE]\n";
/// `mcp`'s lines in the usage.
const USAGE_MCP: &str = "  solidcraft-cli mcp [--headless] [--in design.sc|script.json] [--connect 127.0.0.1:PORT [--token T]] [--allow-path DIR]... [--allow-any-path] [--require-allow-path]\n                     [--param-check off|warn|strict] [--render-gpu] [--compact] [--structured] [--all-tools] [--step-mode] [--step-log FILE] [--conjure [--conjure-text-only]]\n                     [--http 127.0.0.1:PORT [--http-token-file FILE] [--http-info-file FILE] [--http-session-designs]]\n      (--http ADDR: serve MCP Streamable HTTP on a loopback address (127.0.0.1:PORT, 127.0.0.1:0, or [::1]:PORT;\n       non-loopback addresses are refused) so local clients share one warm session by default; requires Authorization:\n       Bearer <token> supplied via --http-token-file / SOLIDCRAFT_MCP_TOKEN, or generated from OS entropy and\n       written to --http-info-file FILE as {\"url\", \"token\", \"pid\"} (0600 on Unix; on Windows place it in a\n       user-private directory); generated tokens are never printed to stderr)\n      (--allow-path DIR: limit the agent to this folder and the folders of designs it opens or saves; repeat it for more.\n       Without it the agent can use every folder you can. --require-allow-path: refuse to start when no --allow-path\n       folder can be used. --allow-any-path: no limit, even with --allow-path)\n      (--http-session-designs with --http and --headless: start each session with a blank design, up to 8.\n       Save before closing the session or leaving it idle for an hour. Cannot use --in or --connect.)\n      (--compact, SOLIDCRAFT_MCP_COMPACT=1 or the app's Preferences › AI (with --connect): compact tool output for\n       agents: inspect_design summarises sketches and takes `sketches` by name and a `bodies` filter, and tool JSON\n       is not pretty-printed; off by default)\n      (--structured: every tool result also carries its reply as data, structuredContent {result, notes?}, for\n       programs that call the tools, such as a Python client; chat clients leave it off; off by default)\n      (tools/list gives the core tools: find_commands and call_command, which reach every command, with batch, measure,\n       inspect_design, body_topology, screenshot, conjure_mode, skill_reference and pending (plus the six assistant_* tools when connected to the\n       desktop app for external clients); every other tool still answers by name. --all-tools or\n       SOLIDCRAFT_MCP_ALL_TOOLS=1 lists them all)\n      (--step-mode or SOLIDCRAFT_MCP_STEP_MODE=1: execute, call_command and batch add `delta`, what each command did\n       to the design, unless a call says delta: false; for local models, where checking every step costs time, not\n       tokens; off by default)\n      (--conjure: start in Conjure mode with automatic step deltas, isometric model\n       screenshots, invalid-solid rollback, and Conjure tools; add --conjure-text-only\n       alongside --conjure to omit automatic per-step screenshots)\n      (--step-log FILE or SOLIDCRAFT_MCP_STEP_LOG=FILE: append one JSON line per step that gets a delta, or that is\n       refused while one was asked: {tool, index?, command, params, delta or error, expect?, expectation?}; local only)\n  solidcraft-cli mcp setup [--dry-run] [--client opencode|claude-desktop|claude-code|cursor] [--live]\n      (adds a `solidcraft` server, with this program's path, to each installed AI client; --live adds `solidcraft-live` for the running app; alias: mcp install)\n";
/// The plugin operations' lines in the usage. The macro holds one text for each operation, so
/// `plugin --help` prints both and an operation's own `--help` prints its own lines alone
/// (#19237): what the operation does, its arguments and its exit codes.
macro_rules! define_plugin_usage {
    ($check:literal, $test:literal, $precompile:literal) => {
        /// `check`'s lines: what `plugin check --help` prints.
        const USAGE_PLUGIN_CHECK: &str = $check;
        /// `test`'s lines: what `plugin test --help` prints.
        const USAGE_PLUGIN_TEST: &str = $test;
        /// `precompile`'s lines: what `plugin precompile --help` prints.
        const USAGE_PLUGIN_PRECOMPILE: &str = $precompile;
        /// Every operation's lines: what `plugin --help` and the top-level usage print.
        const USAGE_PLUGIN: &str = concat!($check, $test, $precompile);
    };
}
define_plugin_usage!(
    "  solidcraft-cli plugin check <folder|plugin.zip> [--json]    what Install and a call would refuse, with fixes\n      (check: what Install and a call would refuse, without running the plugin: the manifest and its size, permissions\n       (net is refused), limits, the component's WIT world and version; each problem with how to fix it; exits non-zero on an error;\n       a folder is checked without its tests folder and hidden files; plugin.inspect and plugin.run need the folder named after\n       the plugin's id, as Install names it)\n",
    "  solidcraft-cli plugin test <folder|plugin.zip> [--json] [--out DIR] [--require-cases]  run the plugin's tests/*.json on the real host\n      (test: installs the package in a scratch folder and runs its test cases, tests/*.json, on the real host and limits;\n       an entry with no case runs once with its defaults when it can; --json prints pass or fail per case; --out DIR keeps\n       each case's resulting design and log; exits non-zero when a case fails; --require-cases also fails an entry no case\n       covers, instead of skipping it; see the plugin guide in the docs)\n",
    "  solidcraft-cli plugin precompile <plugin>    compile an installed plugin into the disk cache\n      (precompile: compiles an installed plugin with the optimizing compiler into the plugin compile cache and returns, so\n       later command-line and headless runs load it from the cache; exits non-zero when the plugin is unknown or there is\n       no cache folder)\n"
);

/// `compare`'s lines in the usage.
const USAGE_COMPARE: &str = "  solidcraft-cli compare <a.sc> <b.sc> [--json] [--tolerance MM] [--time-limit SECONDS]\n      (what changed in the shape from design a to design b: each body added, removed or changed, matched by name, then by\n       shape for a renamed body; unchanged bodies are counted. Both designs are evaluated here; nothing is opened for\n       editing. --tolerance: how far a surface may move and still be the same\n       (default 0.1% of the designs' size, kept within 0.001 to 1 mm); --time-limit: stop with an error this long after both files are read (default 300 s);\n       --json prints the bodies, the tolerance and any warnings as JSON)\n";
/// `crashes`'s lines in the usage.
const USAGE_CRASHES: &str = "  solidcraft-cli crashes [list [--json] | show <id> | replay <id> | dir | clear [<id>]]\n";
/// `licences`'s lines in the usage.
const USAGE_LICENCES: &str = "  solidcraft-cli licences\n";
/// `gpu`'s lines in the usage.
const USAGE_GPU: &str = "  solidcraft-cli gpu [--policy auto|hardware|software|cpu]\n      (the GPU adapters a headless render can open, best first, the one the policy picks and the tier it\n       lands on: gpu, gpu-software, or the CPU rasterizer (auto with no adapter, or cpu); the policy defaults\n       to SOLIDCRAFT_GPU, else auto; exits with an error when hardware or software finds no such adapter)\n";
/// `icon`'s lines in the usage.
const USAGE_ICON: &str = "  solidcraft-cli icon --out icon.png [--size 256] | --out icon.ico\n";
/// `fuzz-one`'s lines in the usage: a seed and the flags of one fuzz run.
const USAGE_FUZZ_ONE: &str = "  solidcraft-cli fuzz-one <seed> [--steps N] [--minimise]\n";
/// `bench-edit`'s lines in the usage: the parameter a script changes.
const USAGE_BENCH_EDIT: &str = "  solidcraft-cli bench-edit <script.json|recipe.json> <param> <expr>\n";
/// `save-stress`'s lines in the usage: the file saved over and over.
const USAGE_SAVE_STRESS: &str = "  solidcraft-cli save-stress <path> <rounds>\n";
/// The flags every command takes, at the end of the top-level usage.
const USAGE_DEBUG: &str = "  --debug, with any command: what SolidCraft logs (why a body has no display plan, why a save left its\n      model cache out), on stderr; RUST_LOG=error|warn|info|debug|trace sets one level for every crate\n  --max-file-size SIZE, with any command: read STEP and import files and design files up to SIZE for this run\n      (for example 2GB or 1500MB; at most 16GB; the defaults are 512 MB and 256 MB, and a smaller SIZE keeps them)\n";

const USAGE_PLUGIN_LIMITS: &str = "  --plugin-limits FILE.json, with local commands: user ceilings {max_fuel, max_memory_mib, max_host_calls, max_deadline_ms}; defaults 100000000000 / 128 MiB / 256 calls / 30000 ms, invocation defaults remain 10000000 / 64 MiB / 256 calls / 5000 ms of guest time. With mcp use --headless; connected desktops keep their own preferences.\n";

const USAGE_PLUGINS_DIR: &str = "  --plugins-dir DIR, with local commands: the folder plugin.install installs to and importers are found in;\n      default: the desktop app's plugins folder.\n  --keep-plugin-approvals, with local commands: keep plugin approvals between runs, in the plugins folder's grant\n      store (DIR/.grants), shared with the desktop app, so a plugin installed and approved there or in an earlier run\n      is used here; list them with plugin.grants and take one back with plugin.revoke. Without it, approvals last for\n      the run.\n";

/// The commands the CLI takes, in the order the top-level usage lists them.
const COMMANDS: &[Command] = &[
    // First, so that an agent reading the usage from the top meets the guides before the commands.
    Command { name: "skill", usage: USAGE_SKILL, listed: true },
    Command { name: "run", usage: USAGE_RUN, listed: true },
    Command { name: "eval", usage: USAGE_EVAL, listed: true },
    Command { name: "inspect", usage: USAGE_EVAL, listed: false },
    Command { name: "check", usage: USAGE_CHECK, listed: true },
    Command { name: "script", usage: USAGE_SCRIPT, listed: true },
    Command { name: "textconv", usage: USAGE_TEXTCONV, listed: true },
    Command { name: "compare", usage: USAGE_COMPARE, listed: true },
    Command { name: "export-snapshot", usage: USAGE_EXPORT_SNAPSHOT, listed: true },
    Command { name: "bench-open", usage: USAGE_BENCH_OPEN, listed: true },
    Command { name: "bench-agent", usage: USAGE_BENCH_AGENT, listed: true },
    Command { name: "bench-assistant", usage: USAGE_BENCH_ASSISTANT, listed: true },
    Command { name: "snapshot", usage: USAGE_SNAPSHOT, listed: true },
    Command { name: "thumbnail", usage: USAGE_THUMBNAIL, listed: true },
    Command { name: "render", usage: USAGE_RENDER, listed: true },
    Command { name: "exec", usage: USAGE_EXEC, listed: true },
    Command { name: "commands", usage: USAGE_COMMANDS, listed: true },
    Command { name: "recipe", usage: USAGE_RECIPE, listed: true },
    Command { name: "oracle", usage: USAGE_ORACLE, listed: true },
    Command { name: "kernel-cases", usage: USAGE_KERNEL_CASES, listed: true },
    Command { name: "fuzz", usage: USAGE_FUZZ, listed: true },
    Command { name: "fuzz-one", usage: USAGE_FUZZ_ONE, listed: false },
    Command { name: "mcp", usage: USAGE_MCP, listed: true },
    Command { name: "plugin", usage: USAGE_PLUGIN, listed: true },
    Command {
        name: "config",
        usage: "  solidcraft-cli config keygen <out> | sign --key <private-key-file> <doc.json> | verify --public-key <hex-key> <doc.json>\n",
        listed: true,
    },
    Command { name: "crashes", usage: USAGE_CRASHES, listed: true },
    Command { name: "licences", usage: USAGE_LICENCES, listed: true },
    Command { name: "licenses", usage: USAGE_LICENCES, listed: false },
    Command { name: "gpu", usage: USAGE_GPU, listed: true },
    Command { name: "icon", usage: USAGE_ICON, listed: true },
    Command { name: "bench-edit", usage: USAGE_BENCH_EDIT, listed: false },
    Command { name: "save-stress", usage: USAGE_SAVE_STRESS, listed: false },
];

/// Whether this process should run the CLI rather than a window.
///
/// SolidCraft.app ships one engine binary under two names: its `Contents/MacOS/solidcraft-cli`
/// starts the same executable with `--cli` (packaging/macos/package.sh). A process started under
/// the CLI's own name runs the CLI too, as the standalone `solidcraft-cli` binary does.
pub fn invoked_as_cli() -> bool {
    let mut args = std::env::args_os();
    let program = args.next();
    program.as_deref().is_some_and(is_cli_name) || args.next().is_some_and(|arg| arg == "--cli")
}

/// The path that runs this CLI again: what `mcp setup` writes into clients' settings, and what
/// `fuzz` starts its children with.
///
/// The macOS app bundle's `solidcraft-cli` starts the app's own executable with `--cli`; there the
/// path to run again is that launcher beside the app, not the app's executable, which would open
/// the window.
pub fn program() -> Result<std::path::PathBuf, String> {
    /// The launcher each package installs beside the app.
    #[cfg(windows)]
    const LAUNCHER: &str = "solidcraft-cli.exe";
    #[cfg(not(windows))]
    const LAUNCHER: &str = "solidcraft-cli";

    let exe = std::env::current_exe().map_err(|e| format!("cannot find this executable: {e}"))?;
    // A direct CLI invocation is already the program to run again. `--cli` means a launcher started
    // the app's executable: the path to give a client or a child is the launcher, never this
    // executable without the flag (that would open the window).
    if std::env::args_os().nth(1).is_none_or(|arg| arg != "--cli") {
        return Ok(exe);
    }
    match exe.parent().map(|dir| dir.join(LAUNCHER)) {
        Some(launcher) if launcher.is_file() => Ok(launcher),
        _ => Err(format!("cannot find {LAUNCHER} beside {}; run the CLI from the installed package", exe.display())),
    }
}

/// Whether `program` is the CLI's own name, `solidcraft-cli` (or `solidcraft-cli.exe`).
fn is_cli_name(program: &std::ffi::OsStr) -> bool {
    std::path::Path::new(program).file_stem().is_some_and(|stem| stem.eq_ignore_ascii_case("solidcraft-cli"))
}

/// A kernel handed to the router: [`compiled_kernels`]'s element type.
pub type Kernel = std::sync::Arc<dyn solidcraft_engine::kernel::api::HeldKernel>;

/// The kernels a binary wrapping this crate added before it started ([`register_kernel`]).
static REGISTERED: std::sync::Mutex<Vec<Kernel>> = std::sync::Mutex::new(Vec::new());

/// Set once the router has taken [`compiled_kernels`] ([`install_kernel`], [`run`]): a kernel
/// registered after that would never be asked, so [`register_kernel`] refuses it.
static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Adds `kernel` to the kernels this binary is built with ([`compiled_kernels`]), for
/// `SOLIDCRAFT_KERNEL`, `--kernel` and `--kernel-route` to choose by its name. This is the hook for
/// a kernel whose adapter lives outside this tree (built against `solidcraft-kernel-api` alone,
/// like `crates/kernel-probe`): its own binary registers the kernel, then runs this crate.
///
/// ```ignore
/// fn main() -> std::process::ExitCode {
///     if let Err(e) = solidcraft_cli::register_kernel(std::sync::Arc::new(my_adapter::Kernel::new())) {
///         eprintln!("{e}");
///         return std::process::ExitCode::FAILURE;
///     }
///     solidcraft_cli::run()
/// }
/// ```
///
/// Nothing in this tree calls it, so the builds we ship have no kernel but solidcore. Refused, by
/// name: a kernel registered after the router started (it would never be asked), a name the router
/// handles itself (`solidcore`, `loopback`, `occt`), an empty name, and a name this binary already
/// has.
pub fn register_kernel(kernel: Kernel) -> Result<(), String> {
    let name = kernel.backend().0;
    if INSTALLED.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(format!("kernel {name} registered after the kernel router started; register it before `run`"));
    }
    if name.trim().is_empty() || name.trim() != name {
        return Err(format!("kernel name `{name}` is empty or has spaces around it"));
    }
    if solidcraft_engine::kernel::held_kernel::reserved(name) {
        return Err(format!("kernel name {name} is one the router handles itself; give the kernel a name of its own"));
    }
    if compiled_kernels().iter().any(|k| k.backend().0 == name) {
        return Err(format!("this binary already has a kernel named {name}"));
    }
    REGISTERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(kernel);
    Ok(())
}

/// The kernels besides solidcore this binary is built with, for `SOLIDCRAFT_KERNEL` to choose
/// from: the composition root's list (`docs/design/kernel-layer.md` §3, "Only the composition root
/// names a kernel"), for the window and the CLI alike. None in the builds we ship; the probe
/// kernel with the `kernel-probe` feature, for testing the seam; scx with the `kernel-scx` feature,
/// work in progress; and any kernel a binary wrapping this crate registered ([`register_kernel`]).
pub fn compiled_kernels() -> Vec<Kernel> {
    #[cfg(feature = "kernel-probe")]
    let probe: Option<Kernel> = Some(std::sync::Arc::new(solidcraft_kernel_probe::ProbeKernel));
    #[cfg(not(feature = "kernel-probe"))]
    let probe: Option<Kernel> = None;
    #[cfg(feature = "kernel-scx")]
    let scx: Option<Kernel> = Some(std::sync::Arc::new(solidcraft_kernel_scx::ScxKernel));
    #[cfg(not(feature = "kernel-scx"))]
    let scx: Option<Kernel> = None;
    let registered = REGISTERED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    probe.into_iter().chain(scx).chain(registered).collect()
}

/// [`compiled_kernels`], for the router to take: after this no kernel can be registered.
fn kernels_to_install() -> Vec<Kernel> {
    INSTALLED.store(true, std::sync::atomic::Ordering::SeqCst);
    compiled_kernels()
}

/// Registers the kernel `SOLIDCRAFT_KERNEL` names, of [`compiled_kernels`]: the one place a
/// binary picks its kernel. Called once at start by the window and the CLI.
pub fn install_kernel() -> Option<&'static str> {
    solidcraft_engine::kernel::held_kernel::install(kernels_to_install())
}

/// The CLI's leading `--kernel NAME`, `--kernel-route SPEC` and `--kernel-fallback
/// solidcore|refuse` (before the command), taken out of `args`: the kernel asked first, the
/// route and what happens to an operation the routed kernel does not make, over
/// `SOLIDCRAFT_KERNEL`, `SOLIDCRAFT_KERNEL_ROUTE` and `SOLIDCRAFT_KERNEL_FALLBACK`
/// (`docs/design/kernel-layer.md` §8). A command's own `--kernel` (the rig's) comes after the
/// command and is left alone.
fn kernel_flags(args: &mut Vec<String>) -> Result<KernelFlags, String> {
    let mut flags = KernelFlags::default();
    while let Some(flag) = args.first().filter(|a| matches!(a.as_str(), "--kernel" | "--kernel-route" | "--kernel-fallback")).cloned() {
        let Some(value) = args.get(1).cloned() else { return Err(format!("{flag} needs a value")) };
        args.drain(..2);
        match flag.as_str() {
            "--kernel" => flags.kernel = Some(value),
            "--kernel-route" => flags.route = Some(value),
            _ => {
                solidcraft_engine::kernel::held_kernel::fallback_of(&value).map_err(|e| format!("--kernel-fallback: {e}"))?;
                flags.fallback = Some(value);
            }
        }
    }
    Ok(flags)
}

/// The CLI's leading kernel flags ([`kernel_flags`]).
#[derive(Debug, Default, PartialEq, Eq)]
struct KernelFlags {
    kernel: Option<String>,
    route: Option<String>,
    fallback: Option<String>,
}

/// After a run with another kernel registered: every fallback to solidcore it made, and the
/// records of held bodies read, so no operation ran on solidcore unseen.
fn report_kernel(kernel: &str) {
    let fallbacks = solidcraft_engine::kernel::held_kernel::fallbacks();
    let total: u64 = fallbacks.iter().map(|(_, n)| n).sum();
    solidcraft_engine::note!("kernel {kernel}: {total} fallback(s) to solidcore");
    for (what, n) in &fallbacks {
        solidcraft_engine::note!("  {n:>6}  {what}");
    }
    for ((op, by), c) in solidcraft_engine::kernel::held_kernel::counts() {
        solidcraft_engine::note!(
            "  {op} on {by}: {} made, {} declined, {} failed ({} refused by solidcore too), {} on operands not its own, {} operand(s) imported in {:.3} s",
            c.made,
            c.declined,
            c.failed,
            c.refused_too,
            c.not_held,
            c.imported,
            std::time::Duration::from_nanos(c.import_nanos).as_secs_f64()
        );
    }
    let reads = solidcraft_engine::kernel::record_reads();
    solidcraft_engine::note!("kernel {kernel}: records of held bodies: {} made, {} reads", reads.conversions, reads.reads);
}

/// The commit this program was built from, `"unknown"` without Git (build_stamp.rs).
pub const COMMIT: &str = env!("SOLIDCRAFT_COMMIT");
/// The short commit, with `+` when the tree had uncommitted changes (build_stamp.rs).
pub const SHORT_COMMIT: &str = env!("SOLIDCRAFT_SHORT_COMMIT");
/// The UTC build date, `YYYY-MM-DD` (build_stamp.rs).
pub const BUILD_DATE: &str = env!("SOLIDCRAFT_BUILD_DATE");
/// The digest of the source that computes models, `"unknown"` when it could not be hashed
/// (evaluation_source.rs).
pub const EVALUATION_SOURCE: &str = env!("SOLIDCRAFT_EVALUATION_SOURCE");

/// A program's arguments as text, or why one can't be: an argument that is not valid Unicode (a
/// file name in an older encoding on Linux, a lone UTF-16 surrogate on Windows) is refused, where
/// `std::env::args` would stop the program. It is not read with `�` in its bad part: as a file
/// name, that is another file, which a write would overwrite. The refusal shows it that way.
pub fn text_arguments(args: impl IntoIterator<Item = std::ffi::OsString>) -> Result<Vec<String>, String> {
    args.into_iter()
        .map(|arg| {
            arg.into_string().map_err(|bad| {
                format!("the argument `{}` is not valid Unicode, so it can't be used (`\u{FFFD}` marks the part that isn't)", bad.to_string_lossy())
            })
        })
        .collect()
}

/// Runs the command this process's arguments name, as `solidcraft-cli` does.
pub fn run() -> ExitCode {
    // The command families that live in crates of their own, before the first command lookup.
    solidcraft_engine_app::install();
    solidcraft_engine::io::set_source_commit(COMMIT);
    solidcraft_engine::io::set_evaluation_source(EVALUATION_SOURCE);
    let mut args: Vec<String> = match text_arguments(std::env::args_os().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            solidcraft_engine::note!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    // The app bundle's `solidcraft-cli` starts the app's own executable with `--cli`, so one
    // binary serves both the window and the CLI.
    if args.first().is_some_and(|arg| arg == "--cli") {
        args.remove(0);
    }
    logger::init(&mut args);
    let kernel_flags = match kernel_flags(&mut args) {
        Ok(flags) => flags,
        Err(e) => {
            solidcraft_engine::note!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    // The kernel's fix set, named to solidcore-ops before any call runs on it.
    solidcraft_engine::kernel::start();
    // Each design's work runs with its own "Certify geometry", as in the app; the kernel rig's
    // cases always certify unless `--certify=off` asks (`kernel_cases::run`).
    if args.first().map(String::as_str) != Some("kernel-cases") {
        solidcraft_engine::kernel::rigor::follow_designs();
    }
    let kernel = solidcraft_engine::kernel::held_kernel::install_with(
        kernels_to_install(),
        kernel_flags.kernel.as_deref(),
        kernel_flags.route.as_deref(),
        kernel_flags.fallback.as_deref(),
    );
    // Designs that hold STEP files open from the converted imports this build kept (the rig's
    // cases read every file themselves). `thumbnail` opens no design, and a file browser runs it
    // for every file of a folder, so it doesn't go through the kept imports either.
    if !matches!(args.first().map(String::as_str), Some("kernel-cases" | "thumbnail")) {
        solidcraft_engine::use_step_import_store();
    }
    // `--profile` / `--profile-out` (run, eval, bench-open) or SOLIDCRAFT_PROFILE (any command):
    // record from here, and print the table when the command ends.
    let profiling = match args.first().map(String::as_str) {
        Some("run" | "eval" | "inspect" | "bench-open") => profiling::start(&args[1..]),
        _ => profiling::start(&[]),
    };
    let profiling = match profiling {
        Ok(p) => p,
        Err(e) => {
            solidcraft_engine::note!("error: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = max_file_size(&mut args) {
        solidcraft_engine::note!("error: {e}");
        return ExitCode::FAILURE;
    }
    if let Err(e) = plugin_limits(&mut args) {
        solidcraft_engine::note!("error: {e}");
        return ExitCode::FAILURE;
    }
    if let Err(e) = plugins_dir(&mut args) {
        solidcraft_engine::note!("error: {e}");
        return ExitCode::FAILURE;
    }
    // Compiled plugins are kept in the per-user cache folder, as the desktop app keeps them.
    solidcraft_engine::plugin::configure_compile_cache();
    // The command, wrapped in solidcore-ops' per-call kernel profiler when a kernel profile
    // file is named (feature `solidcore-profile`).
    #[cfg(feature = "solidcore-profile")]
    let (r, ops_call_profiles) = if std::env::var_os("SOLIDCRAFT_KERNEL_PROFILE").is_some() {
        let (r, profiles) = solidcraft_engine::kernel::profiled(|| run_command(&args));
        (r, Some(profiles))
    } else {
        (run_command(&args), None)
    };
    #[cfg(not(feature = "solidcore-profile"))]
    let r = run_command(&args);
    // The STEP imports this run converted are written before it ends: the next run of a design that
    // holds one reads the kept import instead of the file. The models kept for the designs it
    // opened likewise: the next run opens them without rebuilding.
    solidcraft_engine::kernel::finish_kept_imports();
    solidcraft_engine::wait_for_kept_designs();
    // The table also when the command failed: where it spent its time before failing.
    let r = match (r, profiling.map(profiling::Profiling::finish)) {
        (Ok(()), Some(Err(e))) => Err(e),
        (r, _) => r,
    };
    // Solidcore's own profiler too (feature `solidcore-profile`), when a file is named: the
    // kernel's scopes and counted work of this run, as JSON Lines, failing runs included.
    #[cfg(feature = "solidcore-profile")]
    if let Ok(path) = std::env::var("SOLIDCRAFT_KERNEL_PROFILE") {
        match std::fs::File::create(&path) {
            Ok(mut file) => {
                use std::io::Write as _;
                let _ = solidcraft_engine::kernel::write_kernel_profiles(&mut file);
                if let Some(calls) = ops_call_profiles {
                    for call in calls {
                        let marker = serde_json::json!({"type": "ops_call", "name": call.call});
                        let _ = writeln!(file, "{marker}");
                        let _ = call.profile.write_jsonl(&mut file);
                    }
                }
            }
            Err(e) => {
                solidcraft_engine::note!("warning: SOLIDCRAFT_KERNEL_PROFILE {path}: not written: {e}");
            }
        }
    }
    if let Some(kernel) = kernel {
        report_kernel(kernel);
    }
    // The device that drew this run's pictures closes before the process exits: with it open, a
    // driver's exit handler can crash after the work is done (#19431).
    solidcraft_viewport_gpu::capture::close_shared_before_exit();
    exit_code(r)
}

fn exit_code(r: Result<(), String>) -> ExitCode {
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            solidcraft_engine::note!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The command `args` names, run once (main's dispatch).
fn run_command(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        // Asked-for help is not an error: the command's usage on stdout, exit 0. It is read
        // before the command runs, so `--help` never starts a run (a fuzz run, a server).
        Some(cmd) if wants_help(&args[1..]) && is_command(cmd) => {
            use std::io::Write as _;
            let _ = std::io::stdout().lock().write_all(command_usage(cmd, &args[1..]).as_bytes());
            Ok(())
        }
        Some("run") => cmd_run(&args[1..]),
        Some("eval" | "inspect") => cmd_eval(&args[1..]),
        Some("check") => check::run(&args[1..]),
        Some("script") => cmd_script(&args[1..]),
        Some("textconv") => textconv::run(&args[1..]),
        Some("compare") => compare::run(&args[1..]),
        Some("export-snapshot") => cmd_export_snapshot(&args[1..]),
        Some("snapshot") => cmd_snapshot(&args[1..]),
        Some("thumbnail") => thumbnail::run(&args[1..]),
        Some("render") => render::run(&args[1..]),
        Some("exec") => cmd_exec(&args[1..]),
        Some("gpu") => cmd_gpu(&args[1..]),
        Some("commands") => cmd_commands(&args[1..]),
        Some("skill") => cmd_skill(&args[1..]),
        Some("recipe") => cmd_recipe(&args[1..]),
        #[cfg(feature = "solidcore")]
        Some("oracle") => oracle::run(&args[1..]),
        #[cfg(feature = "solidcore")]
        Some("kernel-cases") => kernel_cases::run(&args[1..]),
        #[cfg(not(feature = "solidcore"))]
        Some(cmd @ ("oracle" | "kernel-cases")) => Err(format!("{cmd}: this build has no geometry kernel")),
        Some("fuzz") => fuzz::run(&args[1..]),
        Some("fuzz-one") => fuzz::one(&args[1..]),
        Some("mcp") => {
            let result = cmd_mcp(&args[1..]);
            solidcraft_mcp::cleanup_scratch_dir();
            result
        }
        Some("plugin") => plugin::run(&args[1..]),
        Some("config") => config_run(&args[1..]),
        Some("crashes") => crashes::run(&args[1..]),
        Some("icon") => cmd_icon(&args[1..]),
        Some("licences" | "licenses") => {
            // Written, not print!ed: a closed pipe (`| head`) is not a crash.
            use std::io::Write as _;
            let text = solidcraft_engine::licences::all().map_err(|e| e.to_string())?;
            let _ = std::io::stdout().lock().write_all(text.as_bytes());
            Ok(())
        }
        // Hidden, for the kill-mid-save test: save a large design over and over.
        Some("save-stress") => cmd_save_stress(&args[1..]),
        // Hidden: time recomputes after parameter edits (docs/perf.md).
        Some("bench-edit") => cmd_bench_edit(&args[1..]),
        Some("bench-open") => cmd_bench_open(&args[1..]),
        // A ~1,300-body design built command by command, as an agent builds one over MCP.
        Some("bench-agent") => bench_agent::run(&args[1..]),
        // The standard Assistant model test (#4851), run against a desktop app over its control channel.
        Some("bench-assistant") => bench_assistant::run(&args[1..]),
        Some("--version" | "-V") => print_line(concat!("solidcraft-cli ", env!("CARGO_PKG_VERSION"))),
        // Asked-for help is not an error: usage on stdout, exit 0.
        Some("--help" | "-h" | "help") => {
            use std::io::Write as _;
            let _ = std::io::stdout().lock().write_all(usage().as_bytes());
            Ok(())
        }
        _ => Err(usage()),
    }
}

/// Take `--max-file-size SIZE` (or `--max-file-size=SIZE`), which any command takes, out of the
/// arguments and raise the file size limits for this run (#4086). A bad size is an error.
fn max_file_size(args: &mut Vec<String>) -> Result<(), String> {
    let mut size = None;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if arg == "--max-file-size" {
            let value = args.get(i + 1).cloned().ok_or("--max-file-size needs a size, for example --max-file-size 2GB")?;
            args.drain(i..i + 2);
            size = Some(value);
        } else if let Some(value) = arg.strip_prefix("--max-file-size=") {
            size = Some(value.to_string());
            args.remove(i);
        } else {
            i += 1;
        }
    }
    let Some(size) = size else { return Ok(()) };
    let bytes = solidcraft_engine::io::limits::parse_flag(&size).map_err(|e| format!("--max-file-size: {e}"))?;
    solidcraft_engine::io::limits::set_override(Some(bytes))
}

/// Explicit host policy for local sessions only. A script or package cannot change this.
fn plugin_limits(args: &mut Vec<String>) -> Result<(), String> {
    let mut path = None;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let value = if arg == "--plugin-limits" {
            let value = args.get(i + 1).filter(|v| !v.starts_with("--")).cloned().ok_or("--plugin-limits needs a JSON settings file")?;
            args.drain(i..i + 2);
            Some(value)
        } else if let Some(value) = arg.strip_prefix("--plugin-limits=") {
            let value = value.to_string();
            args.remove(i);
            Some(value)
        } else {
            i += 1;
            None
        };
        if let Some(value) = value
            && (value.is_empty() || path.replace(value).is_some())
        {
            return Err("provide one --plugin-limits JSON settings file".into());
        }
    }
    let Some(path) = path else { return Ok(()) };
    if args.iter().any(|v| v == "--connect" || v.starts_with("--connect="))
        || (args.first().map(String::as_str) == Some("mcp") && !args.iter().any(|v| v == "--headless"))
    {
        return Err("--plugin-limits controls local sessions; use mcp --headless or change the connected desktop's Preferences > Plugins".into());
    }
    let bytes =
        solidcraft_engine::io::vfs::read(&path, solidcraft_engine::plugin::MAX_MANIFEST_BYTES).map_err(|e| format!("--plugin-limits: {e}"))?;
    // Windows editors and PowerShell 5.1 may write a UTF-8 BOM in this user settings file.
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let limits: solidcraft_engine::plugin::HostLimits = serde_json::from_slice(bytes).map_err(|e| format!("--plugin-limits: {e}"))?;
    solidcraft_engine::plugin::configure_process_host_limits(limits).map_err(|e| e.to_string())
}

/// `--plugins-dir DIR` (or `--plugins-dir=DIR`): the local sessions' plugins folder.
/// `--keep-plugin-approvals`: local sessions keep plugin approvals between runs in that folder's
/// grant store. Without it, approvals last for the session, as they always did.
fn plugins_dir(args: &mut Vec<String>) -> Result<(), String> {
    let mut dir = None;
    let mut keep = false;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let value = if arg == "--plugins-dir" {
            let value = args.get(i + 1).filter(|v| !v.starts_with("--")).cloned().ok_or("--plugins-dir needs a folder")?;
            args.drain(i..i + 2);
            Some(value)
        } else if let Some(value) = arg.strip_prefix("--plugins-dir=") {
            let value = value.to_string();
            args.remove(i);
            Some(value)
        } else if arg == "--keep-plugin-approvals" {
            args.remove(i);
            keep = true;
            None
        } else {
            i += 1;
            None
        };
        if let Some(value) = value
            && (value.is_empty() || dir.replace(value).is_some())
        {
            return Err("provide one --plugins-dir folder".into());
        }
    }
    if (dir.is_some() || keep)
        && (args.iter().any(|v| v == "--connect" || v.starts_with("--connect="))
            || (args.first().map(String::as_str) == Some("mcp") && !args.iter().any(|v| v == "--headless")))
    {
        return Err(
            "--plugins-dir and --keep-plugin-approvals control local sessions; use mcp --headless, or the connected desktop's own plugins".into()
        );
    }
    let dir = match dir {
        Some(dir) => {
            let dir = std::path::PathBuf::from(dir);
            let dir = if dir.is_absolute() { dir } else { std::env::current_dir().map_err(|e| format!("--plugins-dir: {e}"))?.join(dir) };
            if dir.exists() && !dir.is_dir() {
                return Err(format!("--plugins-dir: {} is not a folder", dir.display()));
            }
            Some(dir)
        }
        None => None,
    };
    if dir.is_none() && !keep {
        return Ok(());
    }
    solidcraft_engine::plugin::configure_process_plugins(dir, keep).map_err(|e| e.to_string())
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// The whole usage: every command's lines under one `usage:` line. The lines come from the
/// same place a command's own `--help` prints, so the two cannot drift apart.
fn usage() -> String {
    let mut s = String::from("usage:\n");
    for c in COMMANDS.iter().filter(|c| c.listed) {
        s.push_str(c.usage);
    }
    s.push_str(USAGE_DEBUG);
    s.push_str(USAGE_PLUGIN_LIMITS);
    s.push_str(USAGE_PLUGINS_DIR);
    s
}

/// A command's own usage: its lines under a `usage:` line. A command with operations of its own
/// prints the operation's lines when the user names one: `plugin check --help` says what `check`
/// does, and `plugin --help` what both do (#19237).
fn command_usage(cmd: &str, args: &[String]) -> String {
    if cmd == "plugin" {
        return plugin_usage(args.first().map(String::as_str));
    }
    match COMMANDS.iter().find(|c| c.name == cmd) {
        Some(c) => format!("usage:\n{}", c.usage),
        None => usage(),
    }
}

/// The plugin command's usage: both operations, or the one the user named (`plugin check --help`
/// prints what `check` does alone) (#19237).
fn plugin_usage(operation: Option<&str>) -> String {
    match operation {
        Some("check") => format!("usage:\n{USAGE_PLUGIN_CHECK}"),
        Some("precompile") => format!("usage:\n{USAGE_PLUGIN_PRECOMPILE}"),
        Some("test") => format!("usage:\n{USAGE_PLUGIN_TEST}"),
        _ => format!("usage:\n{USAGE_PLUGIN}"),
    }
}

/// Whether the name is a command the CLI takes.
fn is_command(cmd: &str) -> bool {
    COMMANDS.iter().any(|c| c.name == cmd)
}

/// Whether the arguments ask for help.
fn wants_help(args: &[String]) -> bool {
    args.iter().any(|a| a == "--help" || a == "-h")
}

pub fn read_json(path: &str) -> Result<Value, String> {
    // Through the engine's file access, which refuses anything that is not a regular file and
    // reads no more than the cap: a character device or a FIFO would otherwise never end.
    let s = solidcraft_engine::io::vfs::read_to_string(path, solidcraft_engine::io::limits::max_design_bytes())
        .map_err(|e| format!("{path}: {}", solidcraft_engine::io::limits::explain(solidcraft_engine::io::limits::Kind::Design, e)))?;
    serde_json::from_str(&s).map_err(|e| format!("{path}: {e}"))
}

/// Read a JSON command script (or oracle recipe) from `path`, or from stdin when `path == "-"`.
/// A file must be a `.json` file (`script_path`).
fn read_script_json(path: &str) -> Result<Value, String> {
    if path == "-" {
        read_stdin_json()
    } else {
        script_path(path)?;
        read_json(path)
    }
}

/// Whether the file at `path` may be run as a command script or an oracle recipe: only a `.json`
/// file. A file named as a design (`.sc`, `.solidcraft`) or anything else is never run as
/// commands, whatever it holds, so a preview of a design someone sent runs none of its commands.
fn script_path(path: &str) -> Result<(), String> {
    let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default();
    if ext.eq_ignore_ascii_case("json") {
        Ok(())
    } else if ext.eq_ignore_ascii_case("sc") || ext.eq_ignore_ascii_case("solidcraft") {
        Err(format!("{path}: not a SolidCraft design (a command script or recipe runs only from a .json file)"))
    } else {
        Err(format!("{path}: neither a design nor a .json command script or recipe"))
    }
}

/// Read a JSON document from stdin, capped at the design size limit (`--max-file-size` raises it).
fn read_stdin_json() -> Result<Value, String> {
    use std::io::Read as _;
    let limit = solidcraft_engine::io::limits::max_design_bytes();
    let take_cap = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    std::io::stdin().lock().take(take_cap).read_to_end(&mut bytes).map_err(|e| format!("stdin: {e}"))?;
    if bytes.len() > limit {
        return Err(format!("stdin: input is larger than the {limit}-byte design limit (--max-file-size raises it)"));
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    serde_json::from_slice(bytes).map_err(|e| format!("stdin: {e}"))
}

/// A session from a design file, a STEP/3MF/STL file, a point cloud, a command script, or an oracle recipe.
pub fn load(path: &str) -> Result<Session, String> {
    load_checked(path, solidcraft_engine::schema::ParamCheck::Off)
}

/// `load`, with scripts and recipes run at the parameter-check level `check`, which the
/// session keeps.
fn load_checked(path: &str, check: solidcraft_engine::schema::ParamCheck) -> Result<Session, String> {
    let options = InputOptions { check, validation: solidcraft_engine::kernel::Validation::default(), fail_on_import_warnings: false };
    load_with(path, options, Next::Other, &mut Vec::new()).map(|(s, _)| s)
}

/// Options for the input file, before any positional script or parameter overrides.
#[derive(Clone, Copy)]
struct InputOptions {
    check: solidcraft_engine::schema::ParamCheck,
    validation: solidcraft_engine::kernel::Validation,
    fail_on_import_warnings: bool,
}

/// What a command does first with the design it loads: what it can start on while the imports'
/// checks still run ([`settle_import_checks_before`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// Anything else: nothing is started before the checks end.
    Other,
    /// It measures every body (`eval`).
    Measure,
}

/// `load_checked` with the command's input options. `next` is what the caller does first. With the
/// session, what came out differently in its design ([`note_rebuilt_differently`]). The files a
/// command script's own steps wrote are added to `written`, also when a later step fails.
fn load_with(path: &str, options: InputOptions, next: Next, written: &mut Vec<String>) -> Result<(Session, Vec<String>), String> {
    let (mut s, other_build, said) = read_input(path, options, written)?;
    settle_import_checks_before(&mut s, next);
    // The reader's own warnings stopped the load in `read_input`. SMLib's check of the parts
    // ends only here, after the read: a part it fails is said with or without the option, and
    // with it a part it healed is an import warning too.
    let warned = is_import_file(path) && print_import_check_warnings(path, &s, None, &said, options.fail_on_import_warnings);
    if warned && options.fail_on_import_warnings {
        return Err(import_warnings_stop(path));
    }
    // After the checks: a part one healed is another body, and the one the command goes on with.
    let differs = other_build.map(|saved| note_rebuilt_differently(path, &mut s, &saved)).unwrap_or_default();
    Ok((s, differs))
}

/// Wait for the imports' SMLib checks of their parts that are still running, and take what they
/// found. An import's check runs on beside the read, as a window wants: the CLI reports the
/// design as checked, so the same file says the same every run (#5727), and saves it so, as
/// `file.save_as` keeps no model cache while a check runs (#20133): a design saved then is
/// rebuilt in full every time it opens.
fn settle_import_checks(s: &mut Session) {
    settle_import_checks_before(s, Next::Other);
}

/// [`settle_import_checks`], with the caller's first work on the bodies as read (`next`) done
/// while the checks run, rather than after them on one thread: `eval` measured a STEP rod for
/// 1.0 s after its 1.3 s check, where 0.52 measured it beside the check. A body the checks
/// leave as it was keeps what was worked out on it (the measure is kept on the body), so what
/// follows reads it; a body they heal is a new body, worked on again after them. Either way the
/// command reads the design as the checks left it, as before.
fn settle_import_checks_before(s: &mut Session, next: Next) {
    if next == Next::Measure
        && s.model.checking_imports()
        && let Ok(state) = s.world_state()
    {
        let bodies: Vec<_> = state.bodies.iter().collect();
        // Errors are left to the measure that reports them; the checks run on their own threads.
        let _ = solidcraft_engine::kernel::map_on_threads(&bodies, 16, |b| b.measure());
    }
    for (_, checks) in s.model.running_import_checks() {
        checks.wait();
    }
    s.settle_import_checks();
}

/// The session of [`read_input`] alone, its imports' checks still running.
#[cfg(test)]
fn read_session(
    path: &str,
    check: solidcraft_engine::schema::ParamCheck,
    validation: solidcraft_engine::kernel::Validation,
) -> Result<Session, String> {
    read_input(path, InputOptions { check, validation, fail_on_import_warnings: false }, &mut Vec::new()).map(|(s, ..)| s)
}

/// Say on stderr, one line each, what came out differently in the design `s` as this build
/// rebuilt it, against `saved`, the model another build saved in its file at `path`, and return
/// the lines (#36738). `doc.open` keeps the bodies as they were saved and says so; the command
/// line goes on with the rebuilt ones. A body an older version kept because it could not read its
/// feature is left there once (#38762), which is said too.
fn note_rebuilt_differently(path: &str, s: &mut Session, saved: &solidcraft_engine::doc::SavedModel) -> Vec<String> {
    let mut lines = s.leave_out_doubled(saved);
    lines.extend(s.rebuilt_differently(saved));
    for line in &lines {
        solidcraft_engine::note!("{path}: warning: {line}");
    }
    lines
}

/// Put what the read of the design said came out differently in the report `out`, as
/// `rebuilt_differently`; left out when nothing did. A `--results` list is no object and has no
/// room for it: there it is on stderr alone.
fn report_rebuilt_differently(out: &mut Value, differs: &[String]) {
    if !differs.is_empty()
        && let Some(out) = out.as_object_mut()
    {
        out.insert("rebuilt_differently".into(), json!(differs));
    }
}

/// The session the input file at `path` gives, and the model another build saved in it, which the
/// session does not use: `None` for a file without one, such as one this build saved, a signed one
/// or plain JSON. Last, the import warnings it printed. `written` is [`load_with`]'s.
fn read_input(
    path: &str,
    InputOptions { check, validation, fail_on_import_warnings }: InputOptions,
    written: &mut Vec<String>,
) -> Result<(Session, Option<solidcraft_engine::doc::SavedModel>, Vec<String>), String> {
    // Designs with a newer format or cyclic links still open. Keep stdout for the caller.
    let warn = |warning: &str| solidcraft_engine::note!("{path}: warning: {warning}");
    let mut s = Session::default();
    s.param_check = check;
    s.set_validation(validation);
    if is_import_file(path) {
        // The caller waits for the check of the parts ([`settle_import_checks_before`]), measuring
        // them meanwhile.
        s.set_answers_import_checks(false);
        let opened = s.execute("doc.open", &json!({"path": path})).map_err(|e| e.to_string())?;
        let warned = print_file_warnings(path, &opened);
        if warned && fail_on_import_warnings {
            return Err(import_warnings_stop(path));
        }
        let said = opened["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        return Ok((s, None, said));
    }
    if let Some(why) = solidcraft_engine::io::step_package::unread_kind(path) {
        return Err(format!("{path}: {why}"));
    }
    let bytes = solidcraft_engine::io::limits::read(path, solidcraft_engine::io::limits::Kind::Design).map_err(|e| format!("{path}: {e}"))?;
    if solidcraft_engine::io::is_design_container(&bytes) {
        // Only this command's profiling request disables reuse. A kernel case running
        // beside it can also switch on the process-wide profiler.
        let (mut session, warnings) =
            Session::opened_container_at(&bytes, path, validation, !profiling::asked()).map_err(|e| format!("{path}: {e}"))?;
        for warning in warnings {
            warn(&warning);
        }
        // As a window's `doc.open` sets it: the file's stamp, so `doc.info`'s `disk` says what
        // was read from the file, on the command line as in the window (#30605).
        session.disk = solidcraft_engine::io::design_lock::stamp(path).map(|stamp| stamp.with_bytes(&bytes));
        session.param_check = check;
        return Ok((session, solidcraft_engine::io::read_stale_model(&bytes), Vec::new()));
    }
    if says_design(&bytes).map_err(|e| format!("{path}: {e}"))? {
        s.set_answers_import_checks(false);
        let opened = s.execute("doc.open", &json!({"path": path})).map_err(|e| e.to_string())?;
        for warning in opened["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            warn(warning);
        }
    } else {
        script_path(path)?;
        let script = script_of(serde_json::from_slice(&bytes).map_err(|e| format!("{path}: {e}"))?)?;
        // It makes a new design, on the kernel new designs run on.
        s = Session::new_design("Untitled");
        s.param_check = check;
        s.set_validation(validation);
        run_script_warning(&mut s, path, &script, written, fail_on_import_warnings)?;
    }
    Ok((s, None, Vec::new()))
}

/// The command script `v` is: itself, or the script an oracle recipe (`features`, no `commands`)
/// turns into.
fn script_of(v: Value) -> Result<Value, String> {
    if v.get("features").is_some() && v.get("commands").is_none() { recipe::to_script(&v) } else { Ok(v) }
}

/// `run --save FILE` over a design another SolidCraft has open (a fresh lock beside it, #16199):
/// the save goes ahead as before, and stderr says who has it open, since that app goes on
/// showing the design it opened and its next `file.save` is refused.
fn warn_if_open_elsewhere(path: &str) {
    use solidcraft_engine::io::design_lock;
    if let Some(lock) = design_lock::held_elsewhere(std::path::Path::new(path), design_lock::now_secs()) {
        solidcraft_engine::note!(
            "{path}: warning: open in SolidCraft {} by {} on {}; saved all the same, and that window still shows the design it opened",
            lock.app,
            lock.user,
            lock.host
        );
    }
}

/// A STEP, mesh or point cloud file: the inputs `--fail-on-import-warnings` is about.
fn is_import_file(path: &str) -> bool {
    solidcraft_engine::io::is_step_path(path) || solidcraft_engine::io::is_mesh_path(path) || solidcraft_engine::io::is_point_cloud_path(path)
}

/// The error `--fail-on-import-warnings` stops the load of `path` with, after its warnings.
fn import_warnings_stop(path: &str) -> String {
    format!("{path}: stopping on import warnings (--fail-on-import-warnings)")
}

fn print_file_warnings(path: &str, reply: &Value) -> bool {
    let mut warned = false;
    for warning in reply.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        solidcraft_engine::note!("{path}: warning: {warning}");
        warned = true;
    }
    warned
}

/// What the imports' checks found once they ended, on stderr as the reader's own warnings are
/// ([`print_file_warnings`]): each part that needs repair and, with `repaired`, each that was
/// repaired, but none the reader `said` already. [`read_input`] leaves this out of `doc.open`'s
/// reply, for a file it read as for an import reused from an earlier run. Returns whether there
/// was one. With `feature`, only what that feature's import found.
fn print_import_check_warnings(path: &str, s: &Session, feature: Option<u64>, said: &[String], repaired: bool) -> bool {
    use solidcraft_engine::kernel::IssueKind;
    let mut warned = false;
    let results = s.model.results.iter().filter(|r| feature.is_none_or(|id| r.id == id));
    for report in results.filter_map(|r| r.import_report.as_ref()) {
        let told = |kind: IssueKind| kind == IssueKind::NeedsRepair || (repaired && kind == IssueKind::Repaired);
        for issue in report.current().issues.iter().filter(|issue| told(issue.kind) && !said.contains(&issue.detail)) {
            solidcraft_engine::note!("{path}: warning: {}", issue.detail);
            warned = true;
        }
    }
    warned
}

/// Run `script`, read from `path`, on `s`. Each step's warnings go to stderr as the step
/// completes (its `param_warnings` at the warn level), even when a later step fails (stdout stays the caller's).
/// The files its steps wrote are added to `written`. With `strict` (`--fail-on-import-warnings`), a step
/// that imports a file with a warning fails.
fn run_script_warning(s: &mut Session, path: &str, script: &Value, written: &mut Vec<String>, strict: bool) -> Result<Vec<Value>, String> {
    let mut notes = StepNotes::default();
    let result = run_script_noting(s, path, script, &mut notes, strict);
    written.append(&mut notes.written);
    result
}

/// What a command keeps of its script's steps as they complete, so it has it when a later one fails.
#[derive(Default)]
struct StepNotes {
    /// What each `component.update_links` step warned about ([`note_lost_references`]).
    lost: Vec<String>,
    /// The files the steps wrote ([`note_written_files`]).
    written: Vec<String>,
}

/// The command that step `step` of `script` names, by its own id; empty when it names none.
fn step_command(script: &Value, step: usize) -> &str {
    let step = solidcraft_engine::script_steps(script).ok().and_then(|steps| steps.get(step));
    let id = step.and_then(|step| step.get("command").or_else(|| step.get("id"))).and_then(Value::as_str).unwrap_or_default();
    solidcraft_engine::find_command(id).map_or(id, |command| command.id)
}

/// The files that `command`'s result `r` says it wrote, added to `written` as full paths, each
/// once. An export answers with the `path` it wrote, any other writer with its `path` and size in
/// `bytes`, and a set (OBJ, URDF) with all its `files`; the few that answer otherwise are named
/// here. `file.save_all`, `file.export_parts` and `component.split_all` list such answers, and a
/// save's `also_exported` lists the files beside the design, each with an `error` when it failed.
fn note_written_files(command: &str, r: &Value, written: &mut Vec<String>) {
    if r.get("dry_run").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let text = |of: &Value, key: &str| of.get(key).and_then(Value::as_str).map(str::to_string);
    let list = |key: &str| r.get(key).and_then(Value::as_array).into_iter().flatten();
    let path_alone = command.split('.').skip(1).any(|part| part.starts_with("export"))
        || matches!(command, "assembly.bom" | "component.split_all" | "drawing.template.import");
    let other_key = match command {
        // Their `path` is the link's, from the design's folder.
        "component.extract" | "component.save_part" => "file",
        "diagnostics.profile" => "trace",
        "inspect.compare_picture" => "overlay",
        _ => "output_path",
    };
    let mut paths: Vec<String> = list("files").filter_map(Value::as_str).map(str::to_string).collect();
    // A set's own `path` is one of its `files`, or their folder.
    let set = !paths.is_empty();
    for one in std::iter::once(r).chain(list("saved")).chain(list("files")).chain(list("parts")) {
        if !set && (path_alone || one.get("bytes").is_some_and(Value::is_u64)) {
            paths.extend(text(one, "path"));
        }
        let beside = one.get("also_exported").and_then(Value::as_array).into_iter().flatten();
        paths.extend(beside.filter(|file| file.get("error").is_none_or(Value::is_null)).filter_map(|file| text(file, "path")));
    }
    paths.extend(text(r, other_key));
    for path in paths {
        // In full: with `--script-relative` a step's path is not relative to the caller's folder.
        let path = std::path::absolute(&path).map_or(path, |full| full.to_string_lossy().into_owned());
        if !written.contains(&path) {
            written.push(path);
        }
    }
}

/// `error`, which stopped a run before its `--out` and `--save` files, with the files the script's
/// own steps had written by then, the input design among them when a `file.save` step saved over it
/// (#45529).
fn naming_written(error: String, written: &[String]) -> String {
    if written.is_empty() {
        return error;
    }
    format!("{error}\nFiles the script's own steps had already written, as the steps reported them:\n  {}", written.join("\n  "))
}

/// Whether a command id might read or restore undo/redo step evaluations.
fn command_may_undo(id: &str) -> bool {
    matches!(id, "edit.undo" | "edit.redo" | "edit.checkpoint" | "edit.restore_checkpoint" | "engine.batch") || id.starts_with("plugin.")
}

/// Whether a CLI script contains any command that might undo, redo, or restore a checkpoint.
/// Scripts without one never consume kept step evaluations, so disabling them avoids pinning
/// superseded model states across an edit's evaluation (#29271).
fn script_may_undo(script: &Value) -> bool {
    let steps = script.as_array().or_else(|| script.get("commands").and_then(Value::as_array));
    let Some(list) = steps else {
        return true;
    };
    list.iter().any(|step| step.get("command").or_else(|| step.get("id")).and_then(Value::as_str).is_none_or(command_may_undo))
}

/// [`run_script_warning`], also keeping in `notes` what each `component.update_links` step
/// warned about (a feature that newly fails after the update, as `<feature>: <error>`).
fn run_script_noting(s: &mut Session, path: &str, script: &Value, notes: &mut StepNotes, strict: bool) -> Result<Vec<Value>, String> {
    let prev = s.keep_step_evaluations();
    if !script_may_undo(script) {
        s.set_keep_step_evaluations(false);
    }
    let run = s.run_script_checked(script, None, &mut |s, step, r| {
        print_step_warnings(path, step, r);
        note_lost_references(r, &mut notes.lost);
        note_written_files(step_command(script, step), r, &mut notes.written);
        if strict { stop_on_import_step(s, script, step, r) } else { Ok(()) }
    });
    s.set_keep_step_evaluations(prev);
    let run = run.map_err(|e| e.to_string())?;
    match run.failure {
        Some(f) => Err(f.into_error().to_string()),
        None => Ok(run.results),
    }
}

/// `--fail-on-import-warnings` for a step of a script that imported a STEP, mesh or point cloud
/// file: its error when the reader warned (`r`, the step's reply, already on stderr) or the check
/// of the parts it brought in found one to report, which is waited for and printed here (#45012).
fn stop_on_import_step(s: &mut Session, script: &Value, step: usize, r: &Value) -> solidcraft_engine::Result<()> {
    let Some(call) = solidcraft_engine::script_steps(script)?.get(step) else {
        return Ok(());
    };
    let id = call.get("command").or_else(|| call.get("id")).and_then(Value::as_str).unwrap_or_default();
    let imports = ["doc.open", "file.import", "file.insert_step", "file.insert_mesh"].iter().any(|c| c.eq_ignore_ascii_case(id));
    let params = solidcraft_engine::script_step_params(script, call)?;
    let Some(path) = params.get("path").and_then(Value::as_str).filter(|p| imports && is_import_file(p)) else {
        return Ok(());
    };
    let said: Vec<String> = r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    settle_import_checks(s);
    // An insert checks its own feature; `doc.open` replaced the design, so all of them are new.
    let checked = print_import_check_warnings(path, s, r.get("feature").and_then(Value::as_u64), &said, true);
    if checked || !said.is_empty() {
        return Err(solidcraft_engine::EngineError::Other("stopping on import warnings (--fail-on-import-warnings)".into()));
    }
    Ok(())
}

/// The warnings of a `component.update_links` result that updated something, added to `lost`.
/// Such a result says which timeline features the update left failing, each as
/// `<feature>: <error>`; any other result adds nothing.
/// Each link the result could not update is named on stderr, since the step itself succeeds.
fn note_lost_references(r: &Value, lost: &mut Vec<String>) {
    // Said whatever --quiet says: the design keeps that component's old bodies.
    for f in r.get("failed").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(name), Some(error)) = (f.get("name").and_then(Value::as_str), f.get("error").and_then(Value::as_str))
            && r.get("unchanged").is_some_and(Value::is_array)
        {
            solidcraft_engine::note!("warning: component.update_links: {name} keeps its bodies: {error}");
        }
    }
    let updated = r.get("updated").and_then(Value::as_array).is_some_and(|u| !u.is_empty());
    if updated && r.get("unchanged").is_some_and(Value::is_array) {
        lost.extend(r.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
    }
}

/// Step `step`'s warnings on stderr, one per line, named after the script at `path`: its
/// `param_warnings`, what the command itself warns of (`warning`, `warnings`: a point on two
/// touching parts and the one that was changed, #40867; a feature that a changed parameter gives a
/// warning, by its name), and a plugin's.
fn print_step_warnings(path: &str, step: usize, r: &Value) {
    for w in r.get("param_warnings").and_then(Value::as_array).into_iter().flatten() {
        solidcraft_engine::note!("{path}: step {}: {}", step + 1, w.as_str().unwrap_or_default());
    }
    let own = r.get("warnings").and_then(Value::as_array).into_iter().flatten().chain(r.get("warning"));
    for w in own {
        // `parameters.change` lists each feature it gives a warning as `{feature, warning}`.
        let feature = w.get("feature").and_then(Value::as_str);
        let text = w.as_str().or_else(|| feature.and(w.get("warning")).and_then(Value::as_str)).unwrap_or_default();
        if !text.is_empty() {
            let of = feature.map(|name| format!("{name}: ")).unwrap_or_default();
            solidcraft_engine::note!("{path}: step {}: warning: {of}{text}", step + 1);
        }
    }
    for m in r.get("messages").and_then(Value::as_array).into_iter().flatten() {
        let level = m.get("level").and_then(Value::as_str).unwrap_or("info");
        let msg = m.get("message").and_then(Value::as_str).unwrap_or_default();
        if level == "warn" || level == "error" {
            let step_num = step + 1;
            solidcraft_engine::note!("{path}: step {step_num}: {level}: {msg}");
        }
    }
}

/// `--param-check off|warn|strict`: how calls that break a command's parameter contract are
/// treated (docs/mcp.md); off when the option isn't given.
fn parse_param_check(cmd: &str, args: &[String]) -> Result<solidcraft_engine::schema::ParamCheck, String> {
    match flag(args, "--param-check") {
        None if args.iter().any(|a| a == "--param-check") => Err(format!("{cmd}: --param-check wants off, warn or strict")),
        None => Ok(solidcraft_engine::schema::ParamCheck::Off),
        Some(v) => {
            solidcraft_engine::schema::ParamCheck::parse(v).ok_or_else(|| format!("{cmd}: --param-check wants off, warn or strict, not `{v}`"))
        }
    }
}

/// Refuse an `--out` name nothing writes before anything is loaded or run, so no other output of
/// the same run is left behind. A script (`--in` or the positional one) that may install an exporter
/// plugin, or one read from stdin, is left to the export itself. JSON can spell a command's name
/// with `\u` escapes, so a script holding one may install too.
fn check_out_names(args: &[String], base: Option<&str>, script: Option<&String>) -> Result<(), String> {
    let limit = solidcraft_engine::io::limits::max_design_bytes();
    let may_install = [base, script.map(String::as_str)].into_iter().flatten().any(|p| {
        p == "-"
            || script_path(p).is_ok()
                && solidcraft_engine::io::vfs::read_to_string(p, limit).is_ok_and(|text| text.contains("plugin.install") || text.contains("\\u"))
    });
    if may_install {
        return Ok(());
    }
    let session = Session::default();
    for out in flags(args, "--out") {
        solidcraft_engine::cmd::check_export_path(&session, out).map_err(|e| format!("run: --out {out}: {e}"))?;
    }
    Ok(())
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn flags<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    args.windows(2).filter(|w| w[0] == name).map(|w| w[1].as_str()).collect()
}

/// The first argument that is not an option or an option's value.
fn positional(args: &[String]) -> Option<&String> {
    args.get(positional_index(args)?)
}

fn positional_index(args: &[String]) -> Option<usize> {
    let mut i = 0;
    while let Some(a) = args.get(i) {
        if a.starts_with("--") {
            i += if matches!(
                a.as_str(),
                "--quiet"
                    | "--results"
                    | "--timings"
                    | "--profile"
                    | "--allow-errors"
                    | "--fail-on-import-warnings"
                    | "--fail-on-missing-fonts"
                    | "--fail-on-warnings"
                    | "--no-grid"
                    | "--no-axes"
                    | "--threads"
                    | "--schemas"
                    | "--script-relative"
                    | "--transparent"
                    | "--record"
            ) {
                1
            } else {
                2
            };
            continue;
        }
        return Some(i);
    }
    None
}

/// What `run`, `eval` and `snapshot` say about a second file: the design a script starts from goes after `--in`.
const SCRIPT_ON_A_DESIGN: &str = "; to run a script on a design, give the design with --in";

/// `positional`, for a command that reads one file (`takes` says which): a second plain word is
/// refused, since the command would otherwise leave it out without a word.
fn one_positional<'a>(cmd: &str, takes: &str, hint: &str, args: &'a [String]) -> Result<Option<&'a String>, String> {
    let Some(i) = positional_index(args) else { return Ok(None) };
    let first = args.get(i);
    let rest = args.get(i + 1..).unwrap_or_default();
    let second = positional_index(rest).and_then(|j| rest.get(j));
    // A short option such as `-o` is no file, before the file or after it: say so, as `known_args`
    // does for `--o`. `-` alone is stdin.
    if let Some(option) = [first, second].into_iter().flatten().find(|word| word.starts_with('-') && word.as_str() != "-") {
        return Err(format!("{cmd} doesn't take {option}"));
    }
    match second {
        Some(extra) => Err(format!("{cmd} takes {takes}, and `{extra}` is a second one{hint}")),
        None => Ok(first),
    }
}

/// Is `path` a command script (or a recipe), not a design: a `.json` file of JSON that is no
/// saved design (`script_path`).
fn is_script(path: &str) -> bool {
    if script_path(path).is_err() {
        return false;
    }
    let Ok(bytes) = solidcraft_engine::io::vfs::read(path, solidcraft_engine::io::limits::max_design_bytes()) else { return false };
    if solidcraft_engine::io::is_design_container(&bytes) {
        return false;
    }
    says_design(&bytes).is_ok_and(|design| !design)
}

/// Whether JSON is a saved design, by its `format`; an error when it isn't JSON. Everything else in
/// it is passed over rather than kept: a design's own reader holds it to a memory limit, which
/// building the whole file here first would get round.
fn says_design(bytes: &[u8]) -> serde_json::Result<bool> {
    use serde::de::{DeserializeSeed, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};

    /// The text of the file's `format` (`top`), or of that value itself; `None` for anything else.
    struct Format {
        top: bool,
    }
    impl<'de> DeserializeSeed<'de> for Format {
        type Value = Option<String>;
        fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
            d.deserialize_any(self)
        }
    }
    impl<'de> Visitor<'de> for Format {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("any JSON value")
        }
        fn visit_bool<E: Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_i64<E: Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E: Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_f64<E: Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_str<E: Error>(self, text: &str) -> Result<Self::Value, E> {
            Ok((!self.top).then(|| text.to_owned()))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            while seq.next_element::<IgnoredAny>()?.is_some() {}
            Ok(None)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut format = None;
            while let Some(key) = map.next_key::<String>()? {
                if self.top && key == "format" {
                    format = map.next_value_seed(Format { top: false })?;
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(format)
        }
    }

    let mut json = serde_json::Deserializer::from_slice(bytes);
    let format = Format { top: true }.deserialize(&mut json)?;
    json.end()?;
    Ok(format.is_some_and(|f| solidcraft_engine::doc::format::version_of(&f).is_some()))
}

/// `--json-out FILE`: where the JSON a command prints goes instead of stdout.
fn json_out(args: &[String]) -> Result<Option<&str>, String> {
    if !args.iter().any(|a| a == "--json-out") {
        return Ok(None);
    }
    match flag(args, "--json-out") {
        Some(file) if !file.starts_with("--") => Ok(Some(file)),
        _ => Err("--json-out needs a FILE".to_string()),
    }
}

/// Refuse `file`, the value of an option that writes a report, a script or a picture, when it is
/// named as a design, drawing or drawing template: writing there would replace the user's work,
/// often the very file the command reads.
pub(crate) fn not_a_design(option: &str, file: &str) -> Result<(), String> {
    let ext = std::path::Path::new(file).extension().and_then(|e| e.to_str()).unwrap_or_default();
    use solidcraft_engine::io::{DRAWING_EXT, TEMPLATE_EXT, is_design_ext};
    if is_design_ext(ext) || [DRAWING_EXT, TEMPLATE_EXT].iter().any(|drawing| ext.eq_ignore_ascii_case(drawing)) {
        return Err(format!("{option} {file}: a .{ext} file is a SolidCraft design or drawing, which this would replace; give another name"));
    }
    Ok(())
}

/// `v` as indented JSON with a final newline: on stdout, or in `file`. The file is plain UTF-8
/// with no byte-order mark, whatever the platform's shell does to redirected output (Windows
/// PowerShell's `>` writes UTF-16, or UTF-8 with a BOM), so strict JSON readers take it.
fn print_json(v: &Value, file: Option<&str>) -> Result<(), String> {
    match file {
        Some(file) => {
            let mut text = pretty(v);
            text.push('\n');
            write_report(file, text.as_bytes()).map_err(|e| format!("{file}: {e}"))
        }
        None => print_line(&pretty(v)),
    }
}

/// Write `--json-out`'s file through the atomic writer, so a full disk or a crash leaves the
/// report that was there whole. Anything but a new name or a regular file the caller can write is
/// written as it is: replacing the name would take a pipe from its reader or a link from its
/// place (`/dev/stdout` is one), or get past a file's protection.
fn write_report(file: &str, bytes: &[u8]) -> std::io::Result<()> {
    let replaceable = match std::fs::symlink_metadata(file) {
        // Opening to write, without truncating, asks whether the caller may write it.
        Ok(there) => there.is_file() && std::fs::OpenOptions::new().write(true).open(file).is_ok(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if replaceable { solidcraft_engine::io::write_atomic(std::path::Path::new(file), bytes, false) } else { std::fs::write(file, bytes) }
}

/// `text` and a newline on stdout. A reader that stops early (`| head`) is not a failure, but any
/// other failed write is one (a full disk): an error, never the panic `println!` makes.
pub(crate) fn print_line(text: &str) -> Result<(), String> {
    use std::io::Write as _;
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.write_all(b"\n")).and_then(|()| out.flush()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(format!("stdout: {e}")),
    }
}

fn cmd_run(args: &[String]) -> Result<(), String> {
    let json_out = json_out(args)?;
    // Before the option check, so a bare `--param-check` gets the words `mcp` uses.
    let check = parse_param_check("run", args)?;
    known_args(
        "run",
        args,
        &[
            "--in",
            "--out",
            "--save",
            "--json-out",
            "--param-check",
            "--profile-out",
            "--validation",
            "--quality",
            "--chord",
            "--flat-faces",
            "--curved-faces",
            "--purpose",
            "--param",
            "--params-file",
        ],
        &[
            "--quiet",
            "--results",
            "--timings",
            "--profile",
            "--allow-errors",
            "--fail-on-import-warnings",
            "--fail-on-missing-fonts",
            "--script-relative",
        ],
        true,
    )?;
    if let Some(file) = json_out {
        not_a_design("--json-out", file)?;
    }
    let validation = validation_flag("run", args)?;
    let input = InputOptions { check, validation, fail_on_import_warnings: args.iter().any(|a| a == "--fail-on-import-warnings") };
    let quality = export_quality("run", args)?;
    let chord = export_chord("run", args)?;
    if quality.is_some() && chord.is_some() {
        return Err("run: give --quality or --chord, not both: --chord sets the tolerance --quality would".into());
    }
    let face_modes = export_face_modes("run", args)?;
    let purpose = export_purpose("run", args)?;
    // The file check comes before `--params-file` is read, so a second file is named, not a read error.
    let path = one_positional("run", "one script or design", SCRIPT_ON_A_DESIGN, args)?;
    let overrides = param_overrides("run", args)?;
    if args.iter().any(|a| a == "--script-relative") {
        return run_from_script_directory(args);
    }
    install_renderer();
    let base = flag(args, "--in");
    if path.is_none() && base.is_none() {
        return Err(usage());
    }
    check_out_names(args, base, path)?;
    let want_results = args.iter().any(|a| a == "--results");
    let allow_errors = args.iter().any(|a| a == "--allow-errors");
    // `--profile` records the profiler's spans (the table goes to stderr, `profiling.rs`); for a
    // script it also times each command and splits out its kernel time, implying `--timings`.
    let script = path.is_some_and(|p| p == "-" || is_script(p));
    let profile = script && args.iter().any(|a| a == "--profile" || a == "--profile-out");
    let timings = profile || args.iter().any(|a| a == "--timings");
    let mut notes = StepNotes::default();
    let (mut s, results, differs) = if want_results || timings {
        // Collect every command's result or time (scripts only), then process requested files too.
        let (mut s, for_script, differs) = match base {
            // A command script as `--in` runs as it loads, before any override could be set.
            Some(b) if !overrides.is_empty() && is_script(b) => return Err(overrides_need_design("run")),
            Some(b) => {
                let (mut s, differs) = load_with(b, input, Next::Other, &mut notes.written).map_err(|e| naming_written(e, &notes.written))?;
                let rest = apply_known_overrides("run", &mut s, &overrides)?;
                (s, rest, differs)
            }
            None => {
                let mut s = Session::new_design("Untitled");
                s.set_validation(validation);
                (s, overrides.clone(), Vec::new())
            }
        };
        s.param_check = check;
        let needs = if want_results { "--results needs a script" } else { "--timings needs a script" };
        let script = path.ok_or(needs)?;
        let mut v = read_script_json(script).and_then(script_of).map_err(|e| naming_written(e, &notes.written))?;
        override_script("run", &mut v, &for_script, base.is_some())?;
        let prev_keep = s.keep_step_evaluations();
        if !script_may_undo(&v) {
            s.set_keep_step_evaluations(false);
        }
        let run = s
            .run_script_checked(&v, timings.then_some(profile), &mut |s, step, r| {
                print_step_warnings(script, step, r);
                note_lost_references(r, &mut notes.lost);
                note_written_files(step_command(&v, step), r, &mut notes.written);
                if input.fail_on_import_warnings { stop_on_import_step(s, &v, step, r) } else { Ok(()) }
            })
            .map_err(|e| e.to_string());
        s.set_keep_step_evaluations(prev_keep);
        let run = run.map_err(|e| naming_written(e, &notes.written))?;
        let mut out = match run.timings {
            Some(mut t) => {
                if want_results && let Some(o) = t.as_object_mut() {
                    o.insert("results".into(), Value::Array(run.results));
                }
                t
            }
            None if run.failure.is_some() => json!({"results": run.results}),
            None => Value::Array(run.results),
        };
        report_rebuilt_differently(&mut out, &differs);
        // A failing step still hands over what the steps before it gave, with its error, and
        // then fails the run: no `--out` or `--save` is written from a script that stopped (#19964).
        if let Some(failure) = run.failure {
            if let Some(o) = out.as_object_mut() {
                o.insert("error".into(), failure.to_json());
            }
            print_json(&out, json_out).map_err(|e| naming_written(e, &notes.written))?;
            return Err(naming_written(failure.into_error().to_string(), &notes.written));
        }
        (s, Some(out), differs)
    } else {
        let (s, differs) =
            open_overriding(base, path, input, "run", &overrides, &mut notes, Next::Other).map_err(|e| naming_written(e, &notes.written))?;
        (s, None, differs)
    };
    let StepNotes { mut lost, written } = notes;
    // The checks of what the script imported end before anything is checked, written or
    // measured, as those of the design it opened did (`load_with`).
    settle_import_checks(&mut s);
    check_sketches(&s, args).map_err(|e| naming_written(e, &written))?;
    // A feature that fails leaves the bodies as they were before it (a parameter change can
    // break a feature without failing the command that made it): writing them would hand out
    // the wrong part with success, so fail the run unless asked to write it anyway.
    // A feature only a newer SolidCraft can build isn't a broken design: saving the design keeps it
    // and hands out no part. Exporting bodies without it would, so that still stops. Likewise a
    // feature whose reference `component.update_links` just lost: the design keeps it, failed, so
    // it can be reselected there (the update warned about it), while body files are not written.
    let saves_only = flags(args, "--out").is_empty();
    if !saves_only {
        lost.clear();
    }
    if !allow_errors {
        timeline_ok(&s, saves_only, &lost, "so nothing was written for --out or --save (--allow-errors writes the bodies anyway)")
            .map_err(|e| naming_written(e, &written))?;
    }
    for out in flags(args, "--out") {
        let mut params = json!({"path": out});
        if let Some(q) = quality {
            params["quality"] = json!(q);
        }
        if let Some(c) = chord {
            params["chord"] = json!(c);
        }
        if writes_mesh(out) {
            for (key, mode) in &face_modes {
                params[*key] = json!(mode);
            }
        }
        if let Some(purpose) = purpose
            && solidcraft_engine::io::is_usd_path(out)
        {
            params["purpose"] = json!(purpose);
        }
        let reply = s.execute("file.export", &params).map_err(|e| e.to_string())?;
        // What the export noted (a mesh that is not a clean closed surface, a face short of its
        // shape) goes to stderr, as a newer file's warnings do, unless --quiet: the file is
        // written, but not silently.
        let quiet = args.iter().any(|a| a == "--quiet");
        // A body left out of the file is said whatever --quiet says: a part is missing from it.
        for line in skipped_body_lines(out, &reply) {
            solidcraft_engine::note!("{line}");
        }
        if !quiet {
            for w in reply.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                if !w.contains(SKIPPED_NOTE) {
                    solidcraft_engine::note!("{out}: warning: {w}");
                }
            }
        }
    }
    if let Some(p) = flag(args, "--save") {
        warn_if_open_elsewhere(p);
        let reply = s.execute("file.save_as", &json!({"path": p})).map_err(|e| e.to_string())?;
        print_file_warnings(p, &reply);
    }
    // The features the update left failing are saved failed: say so, unless asked to be quiet.
    if saves_only && !args.iter().any(|a| a == "--quiet") && !allow_errors {
        for r in &s.model.results {
            if let Some(e) = r.error.as_ref().filter(|e| lost.contains(&lost_text(&r.name, e))) {
                solidcraft_engine::note!("warning: {}", lost_text(&r.name, e));
            }
        }
    }
    let quiet = args.iter().any(|a| a == "--quiet");
    // The measurement the run prints and the one it checks are the same call: measuring a large
    // design twice would double its cost. `--quiet` printed no measurement before; it now makes one
    // to check it, unless `--allow-errors` has already said the run may report anything.
    let want_report = results.is_none() && (json_out.is_some() || !quiet);
    let mut measure = if want_report || !allow_errors { Some(s.execute("inspect.measure", &json!({})).map_err(|e| e.to_string())?) } else { None };
    if let Some(m) = &mut measure {
        report_rebuilt_differently(m, &differs);
    }
    if let Some(results) = results {
        print_json(&results, json_out)?;
    } else if let Some(m) = &measure {
        // `--quiet` silences stdout; a file that was asked for is still written.
        if json_out.is_some() || !quiet {
            print_json(m, json_out)?;
        }
    }
    // A body the kernel can't measure is left out of every total: with no other body the report
    // reads as an empty part, and with one that does measure the totals are that body's alone.
    // `unmeasured_bodies` and the bodies' own `error` say so, and a caller that checks the exit
    // status alone takes that for a good run: fail it, as a failed timeline feature does, and name
    // the bodies where a caller that reads no JSON will see it.
    if !allow_errors && let Some(m) = &measure {
        measure_ok(m, "so its totals are not the whole part (--allow-errors exits 0 anyway)")?;
    }
    Ok(())
}

/// What an export's note for a body it could not mesh has after the body's name.
const SKIPPED_NOTE: &str = ": skipped: meshing failed";

/// One line for each body the export of `out` left out because it could not be meshed, naming the
/// body and why: `reply` is `file.export`'s.
fn skipped_body_lines(out: &str, reply: &Value) -> Vec<String> {
    let notes = reply.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    notes
        .filter_map(|w| w.split_once(SKIPPED_NOTE))
        .map(|(body, why)| {
            let why = why.trim().trim_start_matches('(').trim_end_matches(')');
            let because = if why.is_empty() { String::new() } else { format!(": {why}") };
            format!("{out}: warning: body {body} is NOT in this file, it could not be meshed{because}")
        })
        .collect()
}

/// Only this standalone CLI invocation changes directory, before the renderer or session starts.
/// Commands then resolve every file as if the caller had entered the script's folder, including
/// nested assets and future commands, without guessing which JSON fields are file paths.
fn run_from_script_directory(args: &[String]) -> Result<(), String> {
    const NEED_SCRIPT: &str = "run: --script-relative needs a positional command script or recipe";
    let script_index = positional_index(args).ok_or(NEED_SCRIPT)?;
    let script = args.get(script_index).ok_or(NEED_SCRIPT)?;
    if script == "-" {
        return Err("run: --script-relative needs a positional command script or recipe file, not stdin (`-`)".into());
    }
    if !is_script(script) {
        return Err(NEED_SCRIPT.into());
    }
    let caller = std::env::current_dir().map_err(|e| format!("run: current directory: {e}"))?;
    let script = std::path::absolute(script).map_err(|e| format!("run: script path: {e}"))?;
    let directory = script.parent().ok_or(NEED_SCRIPT)?;
    let mut rebased = Vec::with_capacity(args.len());
    for (i, arg) in args.iter().enumerate() {
        if arg == "--script-relative" {
            continue;
        }
        let file_option = i
            .checked_sub(1)
            .and_then(|j| args.get(j))
            .is_some_and(|previous| matches!(previous.as_str(), "--in" | "--out" | "--save" | "--json-out" | "--profile-out" | "--params-file"));
        let value = if i == script_index || file_option {
            std::path::absolute(arg)
                .map_err(|e| format!("run: {arg}: {e}"))?
                .into_os_string()
                .into_string()
                .map_err(|_| format!("run: {arg}: the absolute path is not UTF-8"))?
        } else {
            arg.clone()
        };
        rebased.push(value);
    }
    std::env::set_current_dir(directory).map_err(|e| format!("run: {}: {e}", directory.display()))?;
    let result = cmd_run(&rebased);
    // Profiling writes its command-line output after cmd_run returns, even after a failed run.
    std::env::set_current_dir(&caller).map_err(|e| format!("run: restore {}: {e}", caller.display()))?;
    result
}

/// The session `run`, `eval` and `snapshot` start from: `--in` (a design or STEP file) with the
/// positional script (or stdin `-`) run on top of it, or either one alone, with `overrides`
/// (`--param`, `--params-file`) set on the design before the script's own commands run. One the
/// design doesn't have, or any when there is no design, is a parameter the script sets itself: the
/// script runs with the value given instead (#22309). `next` is what the command does first with
/// the design it opens ([`Next`]), when nothing else runs on it before. With the session, what came
/// out differently in the design it opened ([`note_rebuilt_differently`]). `notes` keeps what the
/// steps said, also when one fails.
fn open_overriding(
    base: Option<&str>,
    path: Option<&String>,
    input: InputOptions,
    cmd: &str,
    overrides: &[(String, String)],
    notes: &mut StepNotes,
    next: Next,
) -> Result<(Session, Vec<String>), String> {
    // Overrides or a script after the load change the bodies before the command reads them.
    let load = |p: &str, then_more: bool, written: &mut Vec<String>| {
        load_with(p, input, if then_more || !overrides.is_empty() { Next::Other } else { next }, written)
    };
    let InputOptions { check, validation, fail_on_import_warnings: strict } = input;
    match (base, path) {
        // A command script as `--in` runs as it loads, before any override could be set.
        (Some(b), _) if !overrides.is_empty() && is_script(b) => Err(overrides_need_design(cmd)),
        (Some(b), Some(p)) => {
            let (mut s, differs) = load(b, true, &mut notes.written)?;
            let rest = apply_known_overrides(cmd, &mut s, overrides)?;
            let mut script = script_of(read_script_json(p)?)?;
            override_script(cmd, &mut script, &rest, true)?;
            run_script_noting(&mut s, p, &script, notes, strict)?;
            Ok((s, differs))
        }
        (Some(b), None) => {
            let (mut s, differs) = load(b, false, &mut notes.written)?;
            apply_overrides(cmd, &mut s, overrides)?;
            Ok((s, differs))
        }
        (None, Some(p)) if p == "-" => {
            let mut script = script_of(read_stdin_json()?)?;
            if !overrides.is_empty() {
                override_script(cmd, &mut script, overrides, false)?;
            }
            let mut s = Session::new_design("Untitled");
            s.param_check = check;
            s.set_validation(validation);
            run_script_noting(&mut s, "-", &script, notes, strict)?;
            Ok((s, Vec::new()))
        }
        (None, Some(p)) if !overrides.is_empty() && is_script(p) => {
            let mut script = script_of(read_script_json(p)?)?;
            override_script(cmd, &mut script, overrides, false)?;
            let mut s = Session::new_design("Untitled");
            s.param_check = check;
            s.set_validation(validation);
            run_script_noting(&mut s, p, &script, notes, strict)?;
            Ok((s, Vec::new()))
        }
        (None, Some(p)) => {
            let (mut s, differs) = load(p, false, &mut notes.written)?;
            apply_overrides(cmd, &mut s, overrides)?;
            Ok((s, differs))
        }
        (None, None) => Err(usage()),
    }
}

fn overrides_need_design(cmd: &str) -> String {
    format!(
        "{cmd}: --param and --params-file can't reach a command script given as --in, which runs as it loads; give the script without --in (`{cmd} SCRIPT --param NAME=EXPR`), or a design"
    )
}

/// Sets the overrides the design in `s` has, as [`apply_overrides`] does, and returns the rest, in
/// order, for the script that runs next to set.
fn apply_known_overrides(cmd: &str, s: &mut Session, overrides: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let (known, rest): (Vec<_>, Vec<_>) = overrides.iter().cloned().partition(|(name, _)| design_has(s, name));
    apply_overrides(cmd, s, &known)?;
    Ok(rest)
}

/// Each override a parameter the script sets itself: the first `parameters.add` or
/// `parameters.change` step that sets that name takes the expression given instead of the
/// script's, so a command script can be a template whose sizes come from the command line
/// (#22309). Later steps that change it still do, as they would without the override. An override
/// no step sets is refused, naming it; `design` says whether a design came first, for the words.
fn override_script(cmd: &str, script: &mut Value, overrides: &[(String, String)], design: bool) -> Result<(), String> {
    let mut steps = match script {
        Value::Array(steps) => Some(steps),
        Value::Object(o) => o.get_mut("commands").and_then(Value::as_array_mut),
        _ => None,
    };
    for (name, expr) in overrides {
        let mut set = false;
        for step in steps.as_deref_mut().into_iter().flatten() {
            let command = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str);
            if !matches!(command, Some("parameters.add" | "parameters.change")) {
                continue;
            }
            let Some(params) = step.get_mut("params").and_then(Value::as_object_mut) else { continue };
            if params.get("name").and_then(Value::as_str).map(str::trim) != Some(name.as_str()) {
                continue;
            }
            params.remove("value");
            params.insert("expression".into(), Value::String(expr.clone()));
            set = true;
            break;
        }
        if !set {
            let had = if design { "the design has no parameter" } else { "no parameter" };
            return Err(format!("{cmd}: --param {name}: {had} `{name}`, and the script sets none (parameters.add)"));
        }
    }
    Ok(())
}

/// Whether the design in `s` has a parameter `name`: a user parameter, a text one, or a feature's.
fn design_has(s: &Session, name: &str) -> bool {
    s.doc.param(name).is_some() || s.doc.text_param(name).is_some() || s.doc.features.iter().any(|f| f.param_names.iter().any(|n| n == name))
}

/// The parameters `--params-file` (an object of names and expressions, applied first) and each
/// `--param NAME=EXPR` (in the order given) set. A number in the file is taken as its text.
fn param_overrides(cmd: &str, args: &[String]) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    if flags(args, "--params-file").len() > 1 {
        return Err(format!("{cmd}: --params-file is given more than once"));
    }
    if let Some(file) = flag(args, "--params-file") {
        let v = read_json(file)?;
        let Some(object) = v.as_object() else { return Err(format!("{cmd}: {file}: --params-file wants a JSON object of NAME: EXPR")) };
        for (name, value) in object {
            let expr = match value {
                Value::String(e) => e.clone(),
                Value::Number(n) => n.to_string(),
                _ => return Err(format!("{cmd}: {file}: `{name}` wants an expression as text or a number")),
            };
            out.push(checked_override(cmd, name, &expr)?);
        }
    }
    for arg in flags(args, "--param") {
        let Some((name, expr)) = arg.split_once('=') else { return Err(format!("{cmd}: --param wants NAME=EXPR, not `{arg}`")) };
        out.push(checked_override(cmd, name, expr)?);
    }
    Ok(out)
}

fn checked_override(cmd: &str, name: &str, expr: &str) -> Result<(String, String), String> {
    let (name, expr) = (name.trim(), expr.trim());
    if name.is_empty() {
        return Err(format!("{cmd}: --param `={expr}` has no parameter name"));
    }
    if expr.is_empty() {
        return Err(format!("{cmd}: --param {name}= has no expression"));
    }
    Ok((name.to_string(), expr.to_string()))
}

/// Sets each override as `parameters.change` does, in order; the first refusal (an unknown name,
/// an expression that does not evaluate) fails the run, naming the parameter.
fn apply_overrides(cmd: &str, s: &mut Session, overrides: &[(String, String)]) -> Result<(), String> {
    for (name, expr) in overrides {
        // `parameters.change` would add an unknown name as a new parameter; an override only sets one the design has.
        if !design_has(s, name) {
            return Err(format!("{cmd}: --param {name}: no parameter `{name}` in the design"));
        }
        s.execute("parameters.change", &json!({"name": name, "expression": expr})).map_err(|e| format!("{cmd}: --param {name}: {e}"))?;
    }
    Ok(())
}

/// `--quality standard|fine|finest`: how closely the meshes `--out` writes (STL, OBJ, 3MF)
/// follow curved faces, as `file.export`'s `quality` (#12270). Checked before anything runs;
/// given twice it is refused, since only one quality can apply.
fn export_quality<'a>(cmd: &str, args: &'a [String]) -> Result<Option<&'a str>, String> {
    if flags(args, "--quality").len() > 1 {
        return Err(format!("{cmd}: --quality is given more than once"));
    }
    match flag(args, "--quality") {
        Some(q) if solidcraft_engine::io::MeshQuality::from_name(q).is_some() => Ok(Some(q)),
        Some(q) => Err(format!("{cmd}: --quality must be standard, fine or finest, not `{q}`")),
        None => Ok(None),
    }
}

/// `--chord MM`: one chord tolerance in mm (`MIN_CHORD` to `MAX_CHORD`) for every body in a mesh
/// `--out`, as `file.export`'s `chord`. Checked before anything runs; given twice it is refused.
fn export_chord(cmd: &str, args: &[String]) -> Result<Option<f64>, String> {
    if flags(args, "--chord").len() > 1 {
        return Err(format!("{cmd}: --chord is given more than once"));
    }
    match flag(args, "--chord") {
        Some(raw) => raw.parse::<f64>().ok().filter(|&mm| solidcraft_engine::io::MeshQuality::from_chord(mm).is_some()).map(Some).ok_or_else(|| {
            format!(
                "{cmd}: --chord must be a number of mm from {} to {}, not `{raw}`",
                solidcraft_engine::io::MIN_CHORD,
                solidcraft_engine::io::MAX_CHORD
            )
        }),
        None => Ok(None),
    }
}

/// `--flat-faces shaped|compact` and `--curved-faces shaped|chord`: how the meshes `--out` writes
/// (STL, OBJ, 3MF) mesh flat and curved faces, as `file.export`'s `flat_faces` (#24520) and
/// `curved_faces` (#25950), as `(key, mode)` pairs for those exports. Checked before anything runs.
/// A `--out` in another format takes neither, as it ignores `--quality`; with no mesh `--out` at
/// all, either is refused, since it would change nothing.
fn export_face_modes<'a>(cmd: &str, args: &'a [String]) -> Result<Vec<(&'static str, &'a str)>, String> {
    let mut modes = Vec::new();
    for (option, key, modes_taken) in [("--flat-faces", "flat_faces", ["shaped", "compact"]), ("--curved-faces", "curved_faces", ["shaped", "chord"])]
    {
        match flag(args, option) {
            Some(m) if modes_taken.contains(&m) => modes.push((key, m)),
            Some(m) => return Err(format!("{cmd}: {option} must be {} or {}, not `{m}`", modes_taken[0], modes_taken[1])),
            None => {}
        }
    }
    if let Some((key, _)) = modes.first()
        && !flags(args, "--out").iter().any(|out| writes_mesh(out))
    {
        let option = if *key == "flat_faces" { "--flat-faces" } else { "--curved-faces" };
        return Err(format!("{cmd}: {option} is for an STL, OBJ or 3MF --out, and no --out here writes one"));
    }
    Ok(modes)
}

/// `--purpose interchange|distribution`: what the OpenUSD files `--out` writes are for, as
/// `file.export`'s `purpose` (#33370). Checked before anything runs. A `--out` in another format is
/// written as before; with no OpenUSD `--out` at all it is refused, since it would change nothing.
fn export_purpose<'a>(cmd: &str, args: &'a [String]) -> Result<Option<&'a str>, String> {
    let Some(purpose) = flag(args, "--purpose") else { return Ok(None) };
    if !matches!(purpose, "interchange" | "distribution") {
        return Err(format!("{cmd}: --purpose must be interchange or distribution, not `{purpose}`"));
    }
    if !flags(args, "--out").iter().any(|out| solidcraft_engine::io::is_usd_path(out)) {
        return Err(format!("{cmd}: --purpose is for an OpenUSD --out (.usd, .usda, .usdc or .usdz), and no --out here writes one"));
    }
    Ok(Some(purpose))
}

/// Whether `file.export` writes `out` as a triangle mesh it meshes itself (STL, OBJ, 3MF), the
/// files `flat_faces` and `curved_faces` apply to.
fn writes_mesh(out: &str) -> bool {
    use solidcraft_engine::io::Format;
    Format::from_name(out).is_ok_and(|f| f.takes("flat_faces"))
}

/// `--validation MODE` (`diagnostics.validation`): the default, each_feature, when not given.
fn validation_flag(cmd: &str, args: &[String]) -> Result<solidcraft_engine::kernel::Validation, String> {
    match flag(args, "--validation") {
        Some(m) => solidcraft_engine::kernel::Validation::parse(m)
            .ok_or_else(|| format!("{cmd}: --validation must be each_step, each_feature or off, not `{m}`")),
        None => Ok(solidcraft_engine::kernel::Validation::default()),
    }
}

/// Refuses an option `cmd` doesn't take, and one missing its value: a typo, or another
/// command's option, would otherwise be ignored without a word. `positionals` says whether the
/// command takes a word of its own (a file, a seed): `fuzz` takes none, and would start a run.
/// A valued option given twice is refused too, unless [`may_repeat`]: only the first is read.
fn known_args(cmd: &str, args: &[String], valued: &[&str], switches: &[&str], positionals: bool) -> Result<(), String> {
    let mut i = 0;
    while let Some(a) = args.get(i) {
        if valued.contains(&a.as_str()) {
            match args.get(i + 1) {
                Some(v) if !v.starts_with("--") => {}
                _ => return Err(format!("{cmd}: {a} needs a value")),
            }
            if !may_repeat(cmd, a) && args.iter().take(i).any(|earlier| earlier == a) {
                return Err(format!("{cmd}: {a} may be given only once"));
            }
            i += 2;
        } else if switches.contains(&a.as_str()) {
            i += 1;
        } else if a.starts_with("--") || !positionals {
            let taken = [valued, switches].concat().join(", ");
            let takes = if taken.is_empty() { String::new() } else { format!(" (it takes {taken})") };
            return Err(format!("{cmd} doesn't take {a}{takes}"));
        } else {
            i += 1;
        }
    }
    Ok(())
}

/// Whether every value of `option` counts, or `cmd` checks a second one itself, in its own words.
fn may_repeat(cmd: &str, option: &str) -> bool {
    matches!(option, "--param" | "--body" | "--tool" | "--suppress" | "--allow-path" | "--params-file")
        || (cmd, option) == ("commands", "--id")
        || (cmd == "run" && matches!(option, "--out" | "--quality" | "--chord"))
}

/// How `component.update_links` words a feature that fails after the update: `<feature>: <error>`.
fn lost_text(name: &str, error: &str) -> String {
    if error.starts_with(&format!("{name}: ")) { error.to_string() } else { format!("{name}: {error}") }
}

fn failed_features(s: &Session) -> impl Iterator<Item = (&solidcraft_engine::doc::FeatureResult, &str)> {
    s.model.results.iter().filter_map(|r| r.error.as_deref().map(|error| (r, error)))
}

/// Every failing timeline feature, one per line, as an error that says `what_now` (what the
/// command did about it); Ok when none fails. `run` and `eval` fail on this one rule (#11225).
/// With `skip_newer_features`, a feature from a newer SolidCraft that this build can't rebuild
/// doesn't count.
fn timeline_ok(s: &Session, skip_newer_features: bool, lost: &[String], what_now: &str) -> Result<(), String> {
    let newer = |id: u64| {
        skip_newer_features && s.doc.feature(id).is_some_and(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::NewerFileFeature { .. }))
    };
    // A feature `component.update_links` left failing, with the very error it warned about, is not
    // skipped when the error has changed since: that failure is a different one.
    let failed: Vec<String> = failed_features(s)
        .filter(|(r, error)| !newer(r.id) && (lost.is_empty() || !lost.contains(&lost_text(&r.name, error))))
        .map(|(r, error)| format!("  {}: {error}", r.name))
        .collect();
    if failed.is_empty() {
        return Ok(());
    }
    Err(format!("{} timeline feature(s) failed, {what_now}:\n{}", failed.len(), failed.join("\n")))
}

/// Every warning in the report's `timeline`, one feature per line, as the error `eval`'s
/// `--fail-on-warnings` ends with; Ok when there is none (#34669).
fn warnings_ok(timeline: &Value) -> Result<(), String> {
    let warned: Vec<String> = timeline
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let warning = f.get("warning").and_then(Value::as_str)?;
            Some(format!("  {}: {warning}", f.get("name").and_then(Value::as_str).unwrap_or_default()))
        })
        .collect();
    if warned.is_empty() {
        return Ok(());
    }
    Err(format!("{} timeline feature(s) have a warning, so eval exits with status 1 (--fail-on-warnings):\n{}", warned.len(), warned.join("\n")))
}

/// Every body `inspect.measure` left out of its totals because the kernel could not measure it, one
/// per line, as an error that says `what_now`; Ok when every body measures. `run` and `eval` fail
/// on this as they do on a failed timeline feature (#25680): the measurement itself is reported as
/// before, with each body in `unmeasured_bodies` and its own `error`.
fn measure_ok(m: &Value, what_now: &str) -> Result<(), String> {
    let left: Vec<String> = m
        .get("unmeasured_bodies")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let body = b.get("body").and_then(Value::as_str)?;
            let reason = b.get("reason").and_then(Value::as_str).unwrap_or("no reason given");
            Some(format!("  {body}: {reason}"))
        })
        .collect();
    if left.is_empty() {
        return Ok(());
    }
    Err(format!("{} body(s) could not be measured, {what_now}:\n{}", left.len(), left.join("\n")))
}

/// `skill`: the guides for AI agents built into this program, as the MCP server's `skill_reference`
/// serves them, for an agent that drives the CLI from a shell and has no MCP session (#26027).
/// Alone it lists each guide with its `description` and files; a name prints that guide's
/// `SKILL.md`, and a second word another of its files.
fn cmd_skill(args: &[String]) -> Result<(), String> {
    use std::io::Write as _;
    if let Some(a) = args.iter().find(|a| a.starts_with("--")) {
        return Err(format!("skill doesn't take {a} (it takes a guide's name and one of its files)"));
    }
    let text = match args {
        [] => skill_list(),
        [name] => solidcraft_mcp::skill_file(name, "SKILL.md").map_err(|e| format!("skill: {e}"))?.to_owned(),
        [name, file] => solidcraft_mcp::skill_file(name, file).map_err(|e| format!("skill: {e}"))?.to_owned(),
        _ => return Err("skill takes a guide's name and one of its files, at most".into()),
    };
    // Written, not print!ed: a closed pipe (`| head`) is not a crash, but any other failed write is
    // reported, as `commands` does.
    match std::io::stdout().lock().write_all(text.as_bytes()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(format!("stdout: {e}")),
    }
}

/// What `skill` prints alone: each guide, the `description` its `SKILL.md` opens with, and its files.
fn skill_list() -> String {
    let mut s = String::from("Guides for AI agents, built into this program. Print one with `solidcraft-cli skill NAME [FILE]`.\n");
    for (name, files) in solidcraft_mcp::skills() {
        s.push_str(&format!("\n{name}\n"));
        if let Some(d) = solidcraft_mcp::skill_file(name, "SKILL.md").ok().and_then(skill_description) {
            s.push_str(&format!("  {d}\n"));
        }
        s.push_str(&format!("  files: {}\n", files.join(", ")));
    }
    s
}

/// The `description` in the front matter a `SKILL.md` opens with, without its quotes.
fn skill_description(skill_md: &str) -> Option<&str> {
    let front = skill_md.strip_prefix("---")?.split("\n---").next()?;
    let d = front.lines().find_map(|l| l.strip_prefix("description:"))?.trim();
    Some(d.strip_prefix('"').and_then(|d| d.strip_suffix('"')).unwrap_or(d))
}

/// `commands`: the command registry, whole by default. A word narrows it to the commands whose id
/// contains it (any case); `--id COMMAND` prints that one command's documentation and schemas
/// instead, as the MCP server's `describe_command` does (#20923).
fn cmd_commands(args: &[String]) -> Result<(), String> {
    use std::io::Write as _;
    known_args("commands", args, &["--id"], &["--schemas"], true)?;
    let ids = args.iter().filter(|a| *a == "--id").count();
    if ids > 1 {
        return Err("commands takes one --id".into());
    }
    let schemas = args.iter().any(|a| a == "--schemas");
    if args.len().saturating_sub(2 * ids + usize::from(schemas)) > 1 {
        return Err("commands takes one filter word".into());
    }
    let filter = positional(args);
    let id = flag(args, "--id");
    if filter.is_some() && id.is_some() {
        return Err("commands: give a filter or --id, not both".into());
    }
    if schemas && id.is_some() {
        return Err("commands: --id already prints the command's schemas; leave out --schemas".into());
    }
    let mut s = Session::default();
    let v = match id {
        Some(id) => s.execute("engine.describe", &json!({"command": id})).map_err(|e| e.to_string())?,
        None => {
            let all = s.execute("engine.commands", &json!({})).map_err(|e| e.to_string())?;
            match filter {
                Some(word) => {
                    let word = word.to_lowercase();
                    let kept: Vec<Value> = all
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| c["id"].as_str().is_some_and(|id| id.to_lowercase().contains(&word)))
                        .cloned()
                        .collect();
                    Value::Array(kept)
                }
                None => all,
            }
        }
    };
    let v = if schemas { with_schemas(&mut s, v)? } else { v };
    // A pipeline consumer may stop early (e.g. `commands | head`).
    // Unlike println!, writing explicitly lets us handle that without a panic.
    match writeln!(std::io::stdout().lock(), "{}", pretty(&v)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(format!("stdout: {e}")),
    }
}

/// `commands --schemas`: each registry entry with `input` and `output`, the command's JSON
/// Schemas from `engine.describe` (null for a command without one yet), so a binding generator
/// reads every command from one call.
fn with_schemas(s: &mut Session, list: Value) -> Result<Value, String> {
    let Value::Array(list) = list else { return Err("commands: the registry is not a list".into()) };
    let mut out = Vec::with_capacity(list.len());
    for mut entry in list {
        let id = entry["id"].as_str().ok_or("commands: a registry entry has no id")?.to_string();
        let described = s.execute("engine.describe", &json!({"command": id})).map_err(|e| format!("commands: describing `{id}`: {e}"))?;
        let Value::Object(fields) = &mut entry else { return Err(format!("commands: the entry for `{id}` is not an object")) };
        for key in ["input", "output"] {
            fields.insert(key.into(), described.get(key).cloned().unwrap_or(Value::Null));
        }
        out.push(entry);
    }
    Ok(Value::Array(out))
}

/// Names on stderr, `--quiet` or not, each sketch whose solve failed in the finished design (#44693).
/// Such a sketch stays as it was, in part or whole, or turns a side over, and its feature only warns,
/// so what is built on it can be in the wrong place without any feature failing. A missing font is
/// said and, when asked, stopped at.
///
/// Only recheck fonts on sketches with a warning. The same lookup as the sketch distinguishes
/// a missing face from a missing glyph or a lost projection without parsing the warning text.
fn check_sketches(s: &Session, args: &[String]) -> Result<(), String> {
    use solidcraft_engine::sketch::{LinkSource, font_data_saved};

    let state = s.model.state();
    let mut warned = false;
    for result in &s.model.results {
        let Some(warning) = &result.warning else { continue };
        let Some(sketch) = state.sketch(result.id) else { continue };
        let missing = sketch.sketch.links.iter().filter(|link| !link.lost).any(|link| {
            let LinkSource::Text { font, style, .. } = &link.source else { return false };
            matches!(font_data_saved(font.as_deref(), style.bold, style.italic), Ok((_, Some(_))))
        });
        let stayed = !sketch.report.keeps_orientation() || !sketch.report.wires_ok();
        if stayed {
            solidcraft_engine::note!(
                "{}: warning: {warning}; the sketch did not follow as its constraints ask, so what is built on it may be in the wrong place",
                result.name
            );
        } else if missing {
            solidcraft_engine::note!("{}: warning: {warning}", result.name);
        }
        warned |= missing;
    }
    if warned && args.iter().any(|a| a == "--fail-on-missing-fonts") {
        return Err("stopping on missing sketch fonts (--fail-on-missing-fonts)".into());
    }
    Ok(())
}

/// Runs `solidcraft-cli eval` (and its `inspect` alias), opening the input design or script with the requested `--validation` mode and reporting both `inspect.measure` and `document.inspect`.
fn cmd_eval(args: &[String]) -> Result<(), String> {
    let json_out = json_out(args)?;
    known_args(
        "eval",
        args,
        &["--in", "--json-out", "--profile-out", "--validation", "--param", "--params-file"],
        &["--profile", "--allow-errors", "--fail-on-import-warnings", "--fail-on-missing-fonts", "--fail-on-warnings", "--quiet"],
        true,
    )?;
    if let Some(file) = json_out {
        not_a_design("--json-out", file)?;
    }
    let validation = validation_flag("eval", args)?;
    let path = one_positional("eval", "one script or design", SCRIPT_ON_A_DESIGN, args)?;
    let overrides = param_overrides("eval", args)?;
    let (mut s, differs) = open_overriding(
        flag(args, "--in"),
        path,
        InputOptions {
            check: solidcraft_engine::schema::ParamCheck::Off,
            validation,
            fail_on_import_warnings: args.iter().any(|a| a == "--fail-on-import-warnings"),
        },
        "eval",
        &overrides,
        &mut StepNotes::default(),
        Next::Measure,
    )?;
    let m = s.execute("inspect.measure", &json!({})).map_err(|e| e.to_string())?;
    let d = s.execute("document.inspect", &json!({})).map_err(|e| e.to_string())?;
    let mut out = json!({
        "body_count": m["body_count"],
        "bodies": m["bodies"],
        "total": m["total"],
        "timeline": d["timeline"],
        "params": d["params"],
        "sketches": d["sketches"],
    });
    if let Some(file) = &s.doc.newer_file {
        out["newer_file"] = file.report();
        out["warnings"] = json!(file.warnings());
    }
    report_rebuilt_differently(&mut out, &differs);
    // `--quiet` silences stdout, as for `run`; a report that was asked for in a file is still written.
    if json_out.is_some() || !args.iter().any(|a| a == "--quiet") {
        print_json(&out, json_out)?;
    }
    // Asked to list the warnings too, a missing font doesn't end it before they are listed.
    let list_warnings = args.iter().any(|a| a == "--fail-on-warnings");
    let fonts = match check_sketches(&s, args) {
        Err(e) if !list_warnings => return Err(e),
        fonts => fonts.err(),
    };
    // The report shows a failing feature in `timeline[].error` and a body the kernel can't measure
    // in `bodies[].error`; the exit status says so too, as `run`'s does, so a script that checks
    // only the status doesn't take a broken rebuild for a good one. `--allow-errors` keeps status 0
    // for a design inspected on purpose. A newer file's features are reported under `newer_file`,
    // not counted as failures. Both checks are made on the report that was just printed, so a
    // design with both a failing feature and an unmeasurable body names both: neither one is
    // hidden behind the other (#25833 review).
    let mut problems = if args.iter().any(|a| a == "--allow-errors") { Vec::new() } else { eval_problems(&s, &m) };
    if list_warnings {
        problems.extend(warnings_ok(&out["timeline"]).err());
        problems.extend(fonts);
    }
    if problems.is_empty() { Ok(()) } else { Err(problems.join("\n")) }
}

/// What `eval` owes its caller about a design: one block per kind of problem it has, so a design
/// with both a failing feature and a body the measurement left out names both and neither is hidden
/// behind the other (#25833 review). Empty when the design is whole.
fn eval_problems(s: &Session, m: &Value) -> Vec<String> {
    [
        timeline_ok(s, true, &[], "so eval exits with status 1 (the report lists them; --allow-errors exits 0)"),
        measure_ok(m, "so eval exits with status 1 (the report gives each body's error; --allow-errors exits 0)"),
    ]
    .into_iter()
    .filter_map(Result::err)
    .collect()
}

/// `recipe`: a recipe written out as the command script it stands for.
fn cmd_recipe(args: &[String]) -> Result<(), String> {
    known_args("recipe", args, &[], &[], true)?;
    let path = one_positional("recipe", "one recipe", "", args)?.ok_or_else(usage)?;
    let script = recipe::to_script(&read_json(path)?)?;
    print_line(&pretty(&script))
}

/// A design's history as a command script (`timeline.export_script`): printed, or written to
/// `--out`; what the script leaves out goes to stderr.
fn cmd_script(args: &[String]) -> Result<(), String> {
    known_args("script", args, &["--out"], &[], true)?;
    let path = one_positional("script", "one design or script", "", args)?.ok_or_else(usage)?;
    let out = flag(args, "--out");
    if let Some(out) = out {
        not_a_design("--out", out)?;
    }
    let s = &mut load(path)?;
    let r = s.execute("timeline.export_script", &json!({"path": out})).map_err(|e| e.to_string())?;
    for what in r["omitted"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        solidcraft_engine::note!("note: the script leaves out {what}");
    }
    match out {
        Some(out) => solidcraft_engine::note!("{out}: {} steps", r["steps"]),
        None => print_line(&pretty(&r["script"]))?,
    }
    Ok(())
}

/// `export-snapshot`: a design file evaluated at the given parameter values and written as the
/// exchange snapshot's JSON (solidcraft-exchange).
fn cmd_export_snapshot(args: &[String]) -> Result<(), String> {
    use solidcraft_exchange::{BodyName, Edit, FeatureId, Options, Override, Tolerance};
    known_args(
        "export-snapshot",
        args,
        &["--out", "--param", "--tolerance", "--relative-tolerance", "--body", "--suppress", "--edits"],
        &["--record"],
        true,
    )?;
    let path = one_positional("export-snapshot", "one design", "", args)?.ok_or_else(|| command_usage("export-snapshot", &[]))?;
    let out = flag(args, "--out").ok_or("export-snapshot: --out FILE is required")?;
    not_a_design("--out", out)?;
    let bytes = solidcraft_engine::io::vfs::read(path, solidcraft_engine::io::limits::max_design_bytes())
        .map_err(|e| format!("{path}: {}", solidcraft_engine::io::limits::explain(solidcraft_engine::io::limits::Kind::Design, e)))?;
    let design = solidcraft_exchange::open(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let mut options = Options::default();
    let params = design.parameters();
    for p in flags(args, "--param") {
        let (name, value) = p.split_once('=').ok_or_else(|| format!("--param {p}: expected NAME=VALUE"))?;
        let (name, value) = (name.trim(), value.trim());
        // A bare number is in the unit the design shows the parameter in.
        let unit = params.iter().find(|q| q.name == *name).map(|q| q.display_unit.as_str()).unwrap_or_default();
        let expression = if value.parse::<f64>().is_ok() && !unit.is_empty() { format!("{value} {unit}") } else { value.to_string() };
        options = options.with_override(name, Override::Expression(expression));
    }
    let number = |flag_name: &str| -> Result<Option<f64>, String> {
        flag(args, flag_name).map(|t| t.parse::<f64>().map_err(|_| format!("{flag_name} {t}: expected a number"))).transpose()
    };
    match (number("--tolerance")?, number("--relative-tolerance")?) {
        (Some(_), Some(_)) => return Err("export-snapshot: give --tolerance or --relative-tolerance, not both".into()),
        (Some(mm), None) => options = options.with_tolerance(Tolerance::Absolute(mm)),
        (None, Some(share)) => options = options.with_tolerance(Tolerance::Relative(share)),
        (None, None) => {}
    }
    let bodies = flags(args, "--body");
    if !bodies.is_empty() {
        options = options.with_bodies(bodies.iter().map(|b| BodyName::from(*b)).collect());
    }
    let mut edits = Vec::new();
    for id in flags(args, "--suppress") {
        let n = id.trim_start_matches('F').parse::<u64>().map_err(|_| format!("--suppress {id}: expected a feature id (F12 or 12)"))?;
        edits.push(Edit::Suppress(FeatureId(n)));
    }
    if let Some(file) = flag(args, "--edits") {
        let text = solidcraft_engine::io::vfs::read(file, 16 << 20).map_err(|e| format!("{file}: {e}"))?;
        edits.extend(serde_json::from_slice::<Vec<Edit>>(&text).map_err(|e| format!("{file}: edits: {e}"))?);
    }
    if !edits.is_empty() {
        options = options.with_edits(edits);
    }
    if args.iter().any(|a| a == "--record") {
        options = options.with_record(true);
    }
    let snapshot = design.snapshot(&options).map_err(|e| format!("{path}: {e}"))?;
    let mut text = solidcraft_exchange::to_json(&snapshot).map_err(|e| e.to_string())?;
    text.push('\n');
    solidcraft_engine::io::write_atomic(std::path::Path::new(out), text.as_bytes(), false).map_err(|e| format!("{out}: {e}"))?;
    for warning in &snapshot.warnings {
        solidcraft_engine::note!("{path}: warning: {warning}");
    }
    let faces: usize = snapshot.bodies.iter().map(|b| b.faces.len()).sum();
    let triangles: usize = snapshot.bodies.iter().flat_map(|b| &b.faces).map(|f| f.triangles.len()).sum();
    solidcraft_engine::note!("{out}: {} bodies, {faces} faces, {triangles} triangles", snapshot.bodies.len());
    Ok(())
}

/// `gpu`: the headless adapter survey and the policy's pick.
fn cmd_gpu(args: &[String]) -> Result<(), String> {
    use solidcraft_viewport_gpu::select::{Policy, survey};
    let policy = match args {
        [] => solidcraft_gpu::env::policy()?,
        [flag, v] if flag == "--policy" => Policy::parse(v).ok_or_else(|| format!("--policy must be auto, hardware, software or cpu, not `{v}`"))?,
        _ => return Err("usage: solidcraft-cli gpu [--policy auto|hardware|software|cpu]".into()),
    };
    let s = survey(policy);
    let chosen = s.chosen.and_then(|i| s.adapters.get(i)).cloned();
    // The tier pictures land on: a hardware GPU, a software adapter, or the CPU rasterizer.
    let renderer = s.lands_on.map(|l| l.renderer());
    print_line(&pretty(&json!({
        "policy": policy.name(),
        "backends": s.backends,
        "adapters": s.adapters,
        "chosen": chosen,
        "lands_on": s.lands_on,
        "renderer": renderer,
    })))?;
    match s.lands_on {
        Some(solidcraft_viewport_gpu::select::Landing::Cpu) => {
            solidcraft_engine::note!("warning: {}", solidcraft_engine::capture::CPU_WARNING);
            Ok(())
        }
        Some(_) => Ok(()),
        None => Err(format!("no adapter qualifies under the {} policy", policy.name())),
    }
}

/// Draw this process's pictures (snapshots, MCP screenshots, saved thumbnails) on the GPU with the
/// viewport's pipelines: the headless device the `SOLIDCRAFT_GPU` policy picks, opened on the first
/// picture; under `auto` with no qualifying adapter (or `cpu`), the CPU rasterizer, and the
/// picture says so. Under `hardware` or `software` with no such adapter a picture fails with an
/// error that names the policy.
struct CliSequence(solidcraft_viewport_gpu::capture::CaptureSequence);

impl solidcraft_engine::capture::Sequence for CliSequence {
    fn render(
        &mut self,
        cam: &solidcraft_viewport::Camera,
        motions: &[solidcraft_engine::capture::SlotMotion],
    ) -> Result<solidcraft_engine::capture::Picture, String> {
        let renderer = self.0.renderer();
        let rgba = self.0.render(cam, motions).map_err(|e| e.to_string())?;
        if !self.0.is_transparent() && !rgba.is_empty() && rgba.len().is_multiple_of(4) && rgba.iter().skip(3).step_by(4).all(|&alpha| alpha == 0) {
            return Err("GPU picture was fully transparent".into());
        }
        Ok(solidcraft_engine::capture::Picture { rgba, renderer })
    }
}

fn install_renderer() {
    solidcraft_engine::capture::install(std::sync::Arc::new(|scene, cam, w, h| {
        let (rgba, renderer) = solidcraft_gpu::env::headless_rgba(scene, cam, w, h)?;
        Ok(solidcraft_engine::capture::Picture { rgba, renderer })
    }));
    solidcraft_engine::capture::install_sequence(std::sync::Arc::new(|scene, w, h| {
        Ok(solidcraft_gpu::env::headless_sequence(scene, w, h)?
            .map(|seq| Box::new(CliSequence(seq)) as Box<dyn solidcraft_engine::capture::Sequence>))
    }));
}

fn cmd_snapshot(args: &[String]) -> Result<(), String> {
    use solidcraft_engine::capture;

    install_renderer();
    known_args(
        "snapshot",
        args,
        &[
            "--in",
            "--out",
            "--width",
            "--height",
            "--view",
            "--camera",
            "--body",
            "--tool",
            "--section",
            "--quality",
            "--param",
            "--params-file",
            "--labels",
            "--supersample",
        ],
        &["--no-grid", "--no-axes", "--threads", "--transparent"],
        true,
    )?;
    let path = one_positional("snapshot", "one script or design", SCRIPT_ON_A_DESIGN, args)?;
    if path.is_none() && flag(args, "--in").is_none() {
        return Err(usage());
    }
    let out = flag(args, "--out").ok_or("snapshot needs --out FILE.png")?;
    // The picture is always a PNG: any other name would hold PNG bytes under the wrong extension.
    if !std::path::Path::new(out).extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err(format!("snapshot: --out must be a .png file, not `{out}`: the picture is always a PNG"));
    }
    let label_bodies = match flag(args, "--labels") {
        Some("bodies") => true,
        Some(mode) => return Err(format!("snapshot: --labels must be `bodies`, not `{mode}`")),
        None => false,
    };
    let size = |name: &str, default: u32| match flag(args, name) {
        None => Ok(default),
        Some(x) => x.parse().ok().filter(|n| (16..=8192).contains(n)).ok_or_else(|| format!("{name} must be 16 to 8192 pixels, not `{x}`")),
    };
    let (w, h) = (size("--width", 1280)?, size("--height", 800)?);
    // Supersampling: the GPU draws the picture this many times larger each way and filters it
    // down (default 2 on a hardware GPU, 1 on a software one; the CPU rasterizer ignores it).
    let supersample = match flag(args, "--supersample") {
        None => None,
        Some(x) => Some(x.parse().ok().filter(|f| (1..=2).contains(f)).ok_or_else(|| format!("--supersample must be 1 or 2, not `{x}`"))?),
    };
    let overrides = param_overrides("snapshot", args)?;
    // The display quality the bodies are meshed at, as the app's Display Quality setting: set
    // before the design opens, so every display plan is made at it.
    if let Some(q) = flag(args, "--quality") {
        use solidcraft_engine::doc::display_quality::{DisplayQuality, set_current};
        let level = DisplayQuality::parse(q).ok_or_else(|| {
            let ids: Vec<&str> = DisplayQuality::ALL.iter().map(|q| q.id()).collect();
            format!("--quality must be one of {}, not `{q}`", ids.join(", "))
        })?;
        set_current(level);
    }
    let (mut s, _) = open_overriding(
        flag(args, "--in"),
        path,
        InputOptions {
            check: solidcraft_engine::schema::ParamCheck::Off,
            validation: solidcraft_engine::kernel::Validation::default(),
            fail_on_import_warnings: false,
        },
        "snapshot",
        &overrides,
        &mut StepNotes::default(),
        Next::Other,
    )?;
    // How the bodies are drawn and where the model is cut, through the commands the app's
    // Appearance dialog and Section Analysis run (`preview`).
    preview::apply(&mut s, &flags(args, "--body"), &flags(args, "--tool"), flag(args, "--section"))?;
    // The camera choices of the MCP `screenshot`, through the same command (`view.apply`): a
    // standard view, a view saved in the design, or an explicit camera. A script that applies a
    // view itself sets the camera too; without any, the iso view framing the model.
    match (flag(args, "--view"), flag(args, "--camera")) {
        (Some(_), Some(_)) => return Err("snapshot: give --view or --camera, not both".into()),
        (Some(v), None) => {
            let hint = "standard views: iso, front, back, top, bottom, left, right";
            s.execute("view.apply", &json!({"view": v})).map_err(|e| format!("--view {v}: {e} ({hint}; or a view saved with view.save)"))?;
        }
        (None, Some(c)) => {
            let camera: Value = serde_json::from_str(c).map_err(|e| format!("--camera: not JSON: {e}"))?;
            s.execute("view.apply", &json!({"camera": camera})).map_err(|e| format!("--camera: {e}"))?;
        }
        (None, None) => {}
    }
    let cam = match s.camera {
        Some(cam) => cam,
        None => solidcraft_engine::view::home_camera(&s).map_err(|e| e.to_string())?,
    };
    let guides = Guides {
        grid: !args.iter().any(|a| a == "--no-grid"),
        axes: !args.iter().any(|a| a == "--no-axes"),
        viewport_height_px: h,
        ladder: solidcraft_engine::view::GridLadder::DEFAULT,
    };
    let mut scene = solidcraft_engine::view::scene_with_thread_markings(
        &s,
        &cam,
        &s.section,
        solidcraft_engine::view::world_curve_parts,
        &solidcraft_engine::view::Palette::DEFAULT,
        guides,
        args.iter().any(|a| a == "--threads"),
    )
    .map_err(|e| e.to_string())?;
    scene.supersample = supersample;
    let transparent = args.iter().any(|a| a == "--transparent");
    let (png, labels) = if label_bodies {
        let (png, labels) = capture::png_with_body_labels(&s, &mut scene, &cam, w, h, transparent)?;
        (png, Some(labels))
    } else if transparent {
        (capture::png_transparent(&mut scene, &cam, w, h)?, None)
    } else {
        (capture::png(&scene, &cam, w, h)?, None)
    };
    write_picture(out, &png.bytes)?;
    let mut reply = json!({"path": out, "width": w, "height": h, "bytes": png.bytes.len(), "renderer": png.renderer});
    if let Some(labels) = labels {
        labels.write_to(&mut reply);
    }
    if let Some(w) = capture::warning(png.renderer) {
        solidcraft_engine::note!("warning: {w}");
        reply["warning"] = json!(w);
    }
    print_picture_reply(&s, reply)
}

/// Keep untrusted model text within one terminal/log diagnostic. The JSON reply keeps it verbatim.
fn picture_diagnostic(name: &str, error: &str) -> String {
    lost_text(name, error).escape_debug().to_string()
}

/// Like a body export, a picture can omit even a feature from a newer version. Report every
/// failure, but keep a successful image write successful for scripts that inspect broken parts.
fn print_picture_reply(s: &Session, mut reply: Value) -> Result<(), String> {
    let mut failed = Vec::new();
    for (feature, error) in failed_features(s) {
        solidcraft_engine::note!("warning: timeline feature failed: {}", picture_diagnostic(&feature.name, error));
        failed.push(json!({"id": feature.id, "name": feature.name, "error": error}));
    }
    if !failed.is_empty() {
        reply["failed_features"] = Value::Array(failed);
    }
    print_line(&pretty(&reply))
}

/// Write a picture or an icon as the exporters write their files: after the scope check and through the
/// atomic writer, so a full disk or a crash leaves the file that was there whole, not empty.
fn write_picture(out: &str, bytes: &[u8]) -> Result<(), String> {
    solidcraft_engine::io::vfs::check(out).map_err(|e| format!("{out}: {e}"))?;
    solidcraft_engine::io::write_atomic(std::path::Path::new(out), bytes, false)
        .map_err(|e| if solidcraft_engine::io::safe_write::is_write_denied(&e) { e.to_string() } else { format!("{out}: {e}") })
}

const ICON_MIN_SIZE: usize = 8;
const ICON_MAX_SIZE: usize = 2048;

/// The app icon: the SolidCraft logo, drawn in code on a transparent background
/// (so packages need no committed image). `.ico` holds the Windows sizes as PNGs.
fn cmd_icon(args: &[String]) -> Result<(), String> {
    known_args("icon", args, &["--out", "--size"], &[], false)?;
    let out = flag(args, "--out").ok_or("icon needs --out FILE.png or FILE.ico")?;
    not_a_design("--out", out)?;
    let size: usize = match flag(args, "--size") {
        Some(raw) => raw
            .parse::<usize>()
            .ok()
            .filter(|n| (ICON_MIN_SIZE..=ICON_MAX_SIZE).contains(n))
            .ok_or_else(|| format!("icon: --size must be a whole number of pixels from {ICON_MIN_SIZE} to {ICON_MAX_SIZE}, not `{raw}`"))?,
        None => 256,
    };
    let bytes = if out.to_ascii_lowercase().ends_with(".ico") {
        let pngs: Vec<(usize, Vec<u8>)> =
            [16, 20, 24, 32, 40, 48, 64, 128, 256].into_iter().map(|s| icon_png(s).map(|p| (s, p))).collect::<Result<_, _>>()?;
        ico(&pngs)?
    } else {
        icon_png(size)?
    };
    write_picture(out, &bytes)?;
    print_line(&pretty(&json!({"path": out, "bytes": bytes.len()})))
}

fn icon_png(size: usize) -> Result<Vec<u8>, String> {
    solidcraft_viewport::png(size, size, app_icon::rgba(size)?).ok_or_else(|| "icon: PNG encoding failed".to_string())
}

/// A Windows icon file holding PNG images (Vista and later read these).
fn ico(images: &[(usize, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let n = u16::try_from(images.len()).map_err(|_| "too many icon sizes")?;
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&n.to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (size, data) in images {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[dim, dim, 0, 0, 1, 0, 32, 0]);
        out.extend_from_slice(&u32::try_from(data.len()).map_err(|_| "icon too large")?.to_le_bytes());
        out.extend_from_slice(&u32::try_from(offset).map_err(|_| "icon too large")?.to_le_bytes());
        offset += data.len();
    }
    for (_, data) in images {
        out.extend_from_slice(data);
    }
    Ok(out)
}

/// Parse `exec [--in FILE] [--save FILE] <command> [json-params]` (flags may appear before or after the command).
fn parse_exec_args(args: &[String]) -> Result<(Option<&str>, Option<&str>, &str, Option<&str>), String> {
    known_args("exec", args, &["--in", "--save"], &[], true)?;
    let mut input = None;
    let mut save = None;
    let mut positionals = Vec::new();
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--in" => {
                input = args.get(i + 1).map(String::as_str);
                i += 2;
            }
            "--save" => {
                save = args.get(i + 1).map(String::as_str);
                i += 2;
            }
            other => {
                positionals.push(other);
                i += 1;
            }
        }
    }
    let Some(&id) = positionals.first() else {
        return Err(usage());
    };
    if let Some(extra) = positionals.get(2) {
        return Err(format!("exec: unexpected argument `{extra}`"));
    }
    Ok((input, save, id, positionals.get(1).copied()))
}

fn cmd_exec(args: &[String]) -> Result<(), String> {
    install_renderer();
    let (input, save, id, raw_params) = parse_exec_args(args)?;
    let p: Value = match raw_params {
        Some(t) => serde_json::from_str(t).map_err(|e| format!("params: {e}"))?,
        None => json!({}),
    };
    if !p.is_object() && !p.is_null() {
        return Err("exec: params must be a JSON object, such as '{\"plane\": \"XZ\"}'".into());
    }
    let mut s = match input {
        Some(path) => load(path)?,
        None => Session::new_design("Untitled"),
    };
    if !command_may_undo(id) {
        s.set_keep_step_evaluations(false);
    }
    let v = s.execute(id, &p).map_err(|e| e.to_string())?;
    if let Some(path) = save {
        settle_import_checks(&mut s);
        warn_if_open_elsewhere(path);
        let reply = s.execute("file.save_as", &json!({"path": path})).map_err(|e| e.to_string())?;
        print_file_warnings(path, &reply);
    }
    print_line(&pretty(&v))
}

/// `mcp setup`: add the server to each installed AI client, with the path that runs this CLI
/// again ([`program`]): under a package's launcher (`solidcraft --cli`) that is the launcher, not
/// the app's executable, which would open the window (#29089).
fn cmd_mcp_setup(args: &[String]) -> Result<(), String> {
    use solidcraft_engine::agent_setup as setup;
    let program = program()?;
    let cli = setup::plain_path(&program.canonicalize().unwrap_or(program));
    let exe = setup::lasting_cli(&cli).ok_or(setup::NO_LASTING_CLI)?;
    let (lines, ok) = setup::setup(args, &setup::Env::from_process(), &exe)?;
    for l in lines {
        print_line(&l)?;
    }
    if ok { Ok(()) } else { Err("mcp setup: some clients could not be configured".into()) }
}

const MCP_HTTP_VALUED_FLAGS: &[&str] = &["--http", "--http-token-file", "--http-info-file"];
const MCP_VALUED_FLAGS: &[&str] = &[
    "--in",
    "--connect",
    "--token",
    "--allow-path",
    "--param-check",
    "--http",
    "--http-token-file",
    "--http-info-file",
    solidcraft_mcp::STEP_LOG_FLAG,
];
const MCP_SWITCH_FLAGS: &[&str] = &[
    "--headless",
    "--http-session-designs",
    "--allow-any-path",
    "--require-allow-path",
    "--render-gpu",
    solidcraft_mcp::COMPACT_FLAG,
    solidcraft_mcp::STRUCTURED_FLAG,
    solidcraft_mcp::ALL_TOOLS_FLAG,
    solidcraft_mcp::STEP_MODE_FLAG,
    solidcraft_mcp::CONJURE_FLAG,
    solidcraft_mcp::CONJURE_TEXT_ONLY_FLAG,
];

struct McpHttpArgs {
    session_designs: bool,
    addr: std::net::SocketAddr,
    token: String,
    token_source: solidcraft_mcp::http::TokenSource,
    info_file: Option<std::path::PathBuf>,
}

fn single_value_flag<'a>(args: &'a [String], name: &str, hint: &str) -> Result<Option<&'a str>, String> {
    let prefix = format!("{name}=");
    let mut found = None;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let value = if arg == name {
            let v = args.get(i + 1).filter(|v| !v.starts_with("--")).ok_or_else(|| format!("mcp: {name} needs {hint}"))?;
            i += 2;
            Some(v.as_str())
        } else if let Some(v) = arg.strip_prefix(&prefix) {
            if v.is_empty() {
                return Err(format!("mcp: {name} needs {hint}"));
            }
            i += 1;
            Some(v)
        } else {
            i += 1;
            None
        };
        if let Some(v) = value
            && found.replace(v).is_some()
        {
            return Err(format!("mcp: {name} may be given only once"));
        }
    }
    Ok(found)
}

fn parse_mcp_http_args(args: &[String]) -> Result<Option<McpHttpArgs>, String> {
    let raw_addr = single_value_flag(args, "--http", "a loopback address such as 127.0.0.1:8765 or 127.0.0.1:0")?;
    let token_file = single_value_flag(args, "--http-token-file", "a token file path")?.map(std::path::PathBuf::from);
    let info_file = single_value_flag(args, "--http-info-file", "an info file path")?.map(std::path::PathBuf::from);
    let session_designs = args.iter().any(|arg| arg == "--http-session-designs");
    if session_designs
        && (raw_addr.is_none() || !args.iter().any(|arg| arg == "--headless") || flag(args, "--connect").is_some() || flag(args, "--in").is_some())
    {
        return Err("mcp: --http-session-designs requires --http and --headless and cannot be combined with --in or --connect".into());
    }
    let Some(raw_addr) = raw_addr else {
        if token_file.is_some() || info_file.is_some() {
            return Err("mcp: --http-token-file and --http-info-file require --http".into());
        }
        return Ok(None);
    };
    let addr = solidcraft_mcp::http::parse_loopback_addr(raw_addr).map_err(|e| format!("mcp: {e}"))?;
    let (token, token_source) = solidcraft_mcp::http::resolve_token_from_env(token_file.as_deref()).map_err(|e| format!("mcp: {e}"))?;
    if token_source == solidcraft_mcp::http::TokenSource::Generated && info_file.is_none() {
        return Err(format!(
            "mcp: --http requires --http-info-file FILE when no bearer token is supplied (or pass --http-token-file FILE or {}); generated tokens are not printed to stderr",
            solidcraft_mcp::http::TOKEN_ENV
        ));
    }
    Ok(Some(McpHttpArgs { addr, token, token_source, info_file, session_designs }))
}

/// MCP server on stdio or local loopback Streamable HTTP (`--http`): headless (optionally starting
/// from a design or script) or bridged to a running app's control port. On stdio, stdout carries
/// only protocol messages. The agent's tool calls reach the files its user can, or with
/// `--allow-path` only those of `solidcraft_mcp::agent_scope`.
fn cmd_mcp(args: &[String]) -> Result<(), String> {
    if matches!(args.first().map(String::as_str), Some("setup" | "install")) {
        return cmd_mcp_setup(&args[1..]);
    }
    // Before the option check, so a bare `--param-check` or `--http` gets the words its own check uses.
    let param_check = parse_param_check("mcp", args)?;
    let http = parse_mcp_http_args(args)?;
    let normalized_args: Vec<String> = args
        .iter()
        .flat_map(|arg| match arg.split_once('=') {
            Some((k, v)) if MCP_HTTP_VALUED_FLAGS.contains(&k) => vec![k.to_string(), v.to_string()],
            _ => vec![arg.clone()],
        })
        .collect();
    known_args("mcp", &normalized_args, MCP_VALUED_FLAGS, MCP_SWITCH_FLAGS, false)?;
    let render_gpu = args.iter().any(|arg| arg == "--render-gpu");
    if render_gpu && flag(args, "--connect").is_some() {
        return Err("mcp: --render-gpu installs a headless image host; a connected application owns its own device".into());
    }
    if let Some(addr) = flag(args, "--connect") {
        if !addr.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok()).is_some_and(|p| p != 0) {
            return Err(format!("mcp: --connect wants HOST:PORT, such as 127.0.0.1:7878, not `{addr}`"));
        }
        // The app's token goes with the first request, so it never leaves this machine.
        if let Some(why) = solidcraft_mcp::not_loopback(addr) {
            return Err(format!("mcp: --connect only connects to this machine: {why}"));
        }
    }
    let allowed: Vec<std::path::PathBuf> = flags(args, "--allow-path").into_iter().map(std::path::PathBuf::from).collect();
    let any_path = args.iter().any(|a| a == "--allow-any-path");
    // Asked for a limit and named no folder: serving every folder instead would be the opposite.
    if allowed.is_empty() && !any_path && args.iter().any(|a| a == "--require-allow-path") {
        return Err("mcp: --require-allow-path needs at least one --allow-path DIR (without one the agent can use every folder you can)".into());
    }
    install_renderer();
    let options = solidcraft_mcp::Options::from_args_and_env(args).map_err(|e| format!("mcp: {e}"))?;
    if options.compact {
        solidcraft_engine::note!("solidcraft mcp: compact output (inspect_design summarises sketches; tool JSON is not pretty-printed)");
    }
    if options.conjure {
        let mode = if options.conjure_text_only { "text-only" } else { "visual + numeric" };
        solidcraft_engine::note!(
            "solidcraft mcp: Conjure mode ({mode}: auto step delta, auto-rollback on broken solids, capture_views, cross_section, compare_picture, finalize_part)"
        );
    }
    // The agent works for the person who started it and may use every folder they can. Naming a
    // folder limits it to the folders named.
    let scope = (!allowed.is_empty() && !any_path).then(|| solidcraft_mcp::agent_scope(allowed.iter().cloned()));
    if let Some(s) = &scope {
        // A folder that was given but can't be used is said so (#16662); with --require-allow-path, one that leaves the
        // agent with nothing it asked for stops the start rather than serving a scope it didn't mean.
        let ignored: Vec<&solidcraft_engine::io::vfs::RejectedRoot> = s.rejected().iter().filter(|r| allowed.contains(&r.path)).collect();
        for r in &ignored {
            solidcraft_engine::note!("solidcraft mcp: allow-path {} ignored: {}", r.path.display(), r.reason);
        }
        if args.iter().any(|a| a == "--require-allow-path") && ignored.len() == allowed.iter().collect::<std::collections::BTreeSet<_>>().len() {
            return Err(
                "mcp: every --allow-path folder is missing or unusable (see above); create the folder or fix the path (without --require-allow-path the server starts with the other folders)"
                    .into(),
            );
        }
    }
    if let Some(s) = &scope {
        let roots: Vec<String> = s.roots().iter().map(|r| r.display().to_string()).collect();
        solidcraft_engine::note!(
            "solidcraft mcp: files limited to {} and the folders of designs opened or saved here (--allow-path DIR adds one, --allow-any-path lifts the limit)",
            roots.join(", ")
        );
        let design_dir = flag(args, "--in")
            .and_then(|p| std::path::Path::new(p).parent())
            .map(|d| if d.as_os_str().is_empty() { std::path::Path::new(".") } else { d });
        if let Some(why) = design_dir.and_then(solidcraft_engine::io::vfs::design_folder_refusal) {
            solidcraft_engine::note!("solidcraft mcp: the design's folder is left out because {why}; add it with --allow-path if you mean it");
        }
    } else {
        solidcraft_engine::note!(
            "solidcraft mcp: the agent can use every folder you can (--allow-path DIR limits it to that folder; repeat it for more)"
        );
    }
    let fresh = || -> Result<solidcraft_mcp::Headless, String> {
        let mut headless = solidcraft_mcp::Headless::default();
        headless.session.param_check = param_check;
        if render_gpu {
            headless.session.register_render_job_host(solidcraft_gpu::path::host().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        }
        Ok(headless)
    };
    if let Some(http @ McpHttpArgs { session_designs: true, .. }) = http {
        let step_log = solidcraft_mcp::StepLog::named(flag(args, solidcraft_mcp::STEP_LOG_FLAG)).map_err(|e| format!("mcp: {e}"))?;
        return serve_mcp_http(http, |listener, config| {
            // Each client holds a complete model, rather than only an HTTP session id.
            solidcraft_mcp::Server::serve_http_sessions(listener, config.with_max_sessions(8), std::time::Duration::from_secs(3600), || {
                let backend = fresh().map_err(std::io::Error::other)?;
                Ok(solidcraft_mcp::Server::new(Box::new(backend))
                    .with_path_scope(scope.clone())
                    .with_options(options)
                    .with_step_log(step_log.clone()))
            })
        });
    }
    let backend: Box<dyn solidcraft_mcp::Backend> = match (flag(args, "--connect"), flag(args, "--in")) {
        (Some(_), Some(_)) => return Err("mcp: use either --connect or --in, not both".into()),
        (Some(addr), None) => {
            let Some(port) = addr.rsplit_once(':').and_then(|(_, p)| p.parse::<u16>().ok()).filter(|p| *p != 0) else {
                return Err(format!("mcp: --connect wants HOST:PORT, such as 127.0.0.1:7878, not `{addr}`"));
            };
            // Serve without the app too: the tools connect once it runs, and say it isn't until then.
            let mut remote = solidcraft_mcp::Remote::new(addr, flag(args, "--token")).with_param_check(param_check);
            if let Err(e) = remote.try_connect() {
                solidcraft_engine::note!(
                    "solidcraft mcp: no SolidCraft app at {addr} yet ({e}); start it with `solidcraft --control {port}` \
                     (or SOLIDCRAFT_CONTROL_PORT={port}), tool calls connect once it runs"
                );
            }
            Box::new(remote)
        }
        (None, Some(path)) => {
            let mut headless = solidcraft_mcp::Headless::new(load_checked(path, param_check)?);
            if render_gpu {
                headless.session.register_render_job_host(solidcraft_gpu::path::host().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            }
            Box::new(headless)
        }
        (None, None) => {
            let auto = !args.iter().any(|a| a == "--headless");
            if auto && let Some(port) = discover_app() {
                solidcraft_engine::note!("solidcraft mcp: bridged to the running app at 127.0.0.1:{port} (--headless starts a session of its own)");
                if render_gpu {
                    solidcraft_engine::note!("solidcraft mcp: --render-gpu is ignored while bridged to the running app");
                }
                Box::new(solidcraft_mcp::Remote::new(&format!("127.0.0.1:{port}"), flag(args, "--token")).with_param_check(param_check))
            } else {
                let headless = fresh()?;
                if auto {
                    // The app may start after the agent: look for it again until there is work here.
                    Box::new(solidcraft_mcp::Auto::new(headless, Box::new(discover_app), flag(args, "--token")).with_render_gpu(render_gpu))
                } else {
                    Box::new(headless)
                }
            }
        }
    };
    let step_log = solidcraft_mcp::StepLog::named(flag(args, solidcraft_mcp::STEP_LOG_FLAG)).map_err(|e| format!("mcp: {e}"))?;
    match http {
        Some(http) => serve_mcp_http(http, |listener, config| {
            solidcraft_mcp::Server::new(backend)
                .with_path_scope(scope)
                .with_options(options)
                .with_step_log(step_log)
                .serve_http_listener(listener, config)
        }),
        None => serve_mcp(backend, scope, options, step_log),
    }
}

fn serve_mcp(
    backend: Box<dyn solidcraft_mcp::Backend>,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    options: solidcraft_mcp::Options,
    step_log: Option<solidcraft_mcp::StepLog>,
) -> Result<(), String> {
    // The design is loaded: from here this process serves its AI app, which starts it again when
    // it needs it. It says whether it is answering a call or holds work, and stops when asked only
    // if it does neither, so the app, quitting or updating, frees the installation without
    // losing anything (solidcraft_io::at_work). A server on --http is someone's service, not an
    // AI app's: it says nothing, so it counts as at work and is only ended when the user says so.
    let _at_work = solidcraft_engine::io::at_work::report(solidcraft_engine::io::at_work::Server {
        calls: solidcraft_mcp::requests_in_progress,
        holds_work: || solidcraft_mcp::servers_holding_work() > 0,
        stop_when_idle: solidcraft_mcp::stop_when_idle,
    });
    // Not the locked handles: the server reads stdin on a thread of its own (#14007).
    let stdin = std::io::BufReader::new(std::io::stdin());
    let stdout = std::io::stdout();
    solidcraft_mcp::Server::new(backend)
        .with_path_scope(scope)
        .with_options(options)
        .with_step_log(step_log)
        .serve_stdio(stdin, stdout)
        .map_err(|e| e.to_string())
}

fn serve_mcp_http(
    http: McpHttpArgs,
    serve: impl FnOnce(std::net::TcpListener, solidcraft_mcp::http::HttpConfig) -> std::io::Result<()>,
) -> Result<(), String> {
    let listener = solidcraft_mcp::http::bind_loopback(http.addr).map_err(|e| format!("mcp: {e}"))?;
    let local_addr = listener.local_addr().map_err(|e| format!("mcp: {e}"))?;
    let url = solidcraft_mcp::http::endpoint_url(local_addr);
    let _info_guard = match &http.info_file {
        Some(path) => Some(
            solidcraft_mcp::http::write_info_file(path, &url, &http.token, std::process::id())
                .map_err(|e| format!("mcp: {}: {e}", path.display()))?,
        ),
        None => None,
    };
    solidcraft_engine::note!("solidcraft mcp: listening on {url} (loopback only, Bearer auth required)");
    match &http.token_source {
        solidcraft_mcp::http::TokenSource::File(path) => {
            solidcraft_engine::note!("solidcraft mcp: bearer token loaded from {}", path.display());
        }
        solidcraft_mcp::http::TokenSource::Env => {
            solidcraft_engine::note!("solidcraft mcp: bearer token loaded from {}", solidcraft_mcp::http::TOKEN_ENV);
        }
        solidcraft_mcp::http::TokenSource::Generated => {}
    }
    if let Some(path) = &http.info_file {
        solidcraft_engine::note!("solidcraft mcp: connection info written to {}", path.display());
    }
    let config = solidcraft_mcp::http::HttpConfig::new(http.token);
    serve(listener, config).map_err(|e| format!("mcp: {e}"))
}

/// The port of the running desktop app, from each app's own files: the running, listening control
/// channel started last (docs/control-protocol.md, "Finding the port").
fn discover_app() -> Option<u16> {
    solidcraft_engine::control_auth::APP.find_app()
}

/// `save-stress <path> <rounds>`: save a design of a few hundred kilobytes `rounds` times, its
/// parameter `save_round` set to the round number each time.
fn cmd_save_stress(args: &[String]) -> Result<(), String> {
    let (Some(path), Some(rounds)) = (args.first(), args.get(1).and_then(|n| n.parse::<u64>().ok())) else {
        return Err("usage: solidcraft-cli save-stress <path> <rounds>".into());
    };
    let mut s = Session::default();
    let filler = (0..3000).map(|i| solidcraft_engine::doc::Param {
        name: format!("p{i}"),
        expr: format!("{i} mm + 0.5 mm"),
        unit: "mm".into(),
        comment: "filler to make the file large".into(),
        model: false,
    });
    s.doc_mut().params.extend(filler);
    for r in 0..rounds {
        s.doc_mut().set_param("save_round", &r.to_string(), None, None).map_err(|e| e.to_string())?;
        s.execute("file.save", &json!({ "path": path })).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `bench-edit <script.json|recipe.json> <param> <expr>`: build the design, then time a
/// parameter edit, setting it back, undo and redo (ms and features recomputed each).
fn cmd_bench_edit(args: &[String]) -> Result<(), String> {
    let (Some(path), Some(param), Some(expr)) = (args.first(), args.get(1), args.get(2)) else {
        return Err("usage: solidcraft-cli bench-edit <script.json|recipe.json> <param> <expr>".into());
    };
    script_path(path)?;
    let v = read_json(path)?;
    let script = if v.get("features").is_some() { recipe::to_script(&v)? } else { v };
    let mut s = Session::default();
    let t = std::time::Instant::now();
    s.run_script(&script).map_err(|e| e.to_string())?;
    let build = t.elapsed().as_secs_f64() * 1000.0;
    let old = s.doc.all_param_exprs().into_iter().find(|(n, _, _)| n == param).map(|(_, e, _)| e).ok_or(format!("no parameter `{param}`"))?;
    let mut out = vec![json!({"step": "build", "ms": build, "features": s.doc.features.len()})];
    let mut time = |s: &mut Session, step: &str, id: &str, p: Value| -> Result<(), String> {
        let t = std::time::Instant::now();
        let r = s.execute(id, &p).map_err(|e| format!("{step}: {e}"))?;
        let n = r.get("recomputed").cloned().unwrap_or_else(|| json!(s.model.last_recomputed));
        out.push(json!({"step": step, "ms": t.elapsed().as_secs_f64() * 1000.0, "recomputed": n}));
        Ok(())
    };
    let expr = expr.replace("{old}", &old);
    time(&mut s, "edit", "parameters.change", json!({"name": param, "expression": expr}))?;
    time(&mut s, "set back", "parameters.change", json!({"name": param, "expression": old}))?;
    time(&mut s, "undo", "edit.undo", json!({}))?;
    time(&mut s, "redo", "edit.redo", json!({}))?;
    print_line(&pretty(&json!(out)))?;
    Ok(())
}

/// `bench-open --ops`: each command of `script` (a JSON array of `{command, params}`), then its
/// undo, each timed as the command and the view it leaves (the placed model, its meshes warmed
/// as the desktop does after a change).
fn bench_ops(mut s: Session, script: &str) -> Result<Session, String> {
    let text = std::fs::read_to_string(script).map_err(|e| format!("{script}: {e}"))?;
    let ops: Value = serde_json::from_str(&text).map_err(|e| format!("{script}: {e}"))?;
    let ops = ops.as_array().ok_or("--ops: a JSON array of {command, params}")?;
    let time = |s: &mut Session, id: &str, p: &Value| -> Result<Value, String> {
        let t = std::time::Instant::now();
        let r = s.execute(id, p).map_err(|e| format!("{id}: {e}"))?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        s.world_state().map_err(|e| e.to_string())?.warm_meshes(|| true);
        let view_ms = t.elapsed().as_secs_f64() * 1000.0;
        print_line(&json!({"step": "op", "command": id, "ms": ms, "view_ms": view_ms}).to_string())?;
        Ok(r)
    };
    for op in ops {
        let id = op.get("command").and_then(Value::as_str).ok_or("--ops: each step needs a `command`")?;
        let p = solidcraft_engine::step_params(op).map_err(|e| format!("{id}: {e}"))?;
        let steps = s.undo.len();
        time(&mut s, id, &p)?;
        // Commands that are no undo step (showing and hiding) have nothing to undo.
        if op.get("undo").and_then(Value::as_bool) != Some(false) && s.undo.len() > steps {
            time(&mut s, "edit.undo", &json!({}))?;
        }
    }
    Ok(s)
}

/// Separate file reading, JSON decoding/repair, timeline evaluation and display meshing.
pub(crate) fn cmd_bench_open(args: &[String]) -> Result<(), String> {
    let path = args.first().ok_or("usage: solidcraft-cli bench-open <design.sc | part.step> [--parse-only]")?;
    let t = std::time::Instant::now();
    let step = solidcraft_engine::io::is_step_path(path);
    let kind = if step { solidcraft_engine::io::limits::Kind::Step } else { solidcraft_engine::io::limits::Kind::Design };
    // As `doc.open` does: warned about, and read all the same, when it may need more memory than there is.
    if let Ok(size) = std::fs::metadata(path).map(|m| m.len())
        && let Some(warning) = solidcraft_engine::io::limits::memory_warning(path, size)
    {
        solidcraft_engine::note!("warning: {path}: {warning}");
    }
    let bytes = solidcraft_engine::io::limits::read(path, kind).map_err(|e| format!("{path}: {e}"))?;
    let read_ms = t.elapsed().as_secs_f64() * 1000.0;
    print_line(&json!({"step": "read", "ms": read_ms, "bytes": bytes.len()}).to_string())?;
    let t = std::time::Instant::now();
    // The file as read, held until the timeline has evaluated it (as the import command does).
    let mut read = None;
    let (doc, saved) = if step {
        let imported = solidcraft_engine::io::step_import_feature(&bytes, path).map_err(|e| e.to_string())?;
        let mut doc = solidcraft_engine::doc::Document::new(&imported.name);
        doc.add_feature(imported.kind, Some(&imported.name)).map_err(|e| e.to_string())?;
        read = Some(imported.import);
        (doc, None)
    } else {
        // As Open reads it: with the model the file keeps.
        solidcraft_engine::io::read_design_file(path, None::<fn(solidcraft_engine::io::DesignPreview)>).map_err(|e| e.to_string())?
    };
    let parse_ms = t.elapsed().as_secs_f64() * 1000.0;
    print_line(&json!({"step": "parse", "ms": parse_ms, "features": doc.features.len(), "saved_model": saved.is_some()}).to_string())?;
    if args.iter().any(|a| a == "--parse-only") {
        return Ok(());
    }
    let t = std::time::Instant::now();
    let s = Session::opened_at(doc, saved.as_ref(), (!step).then_some(path.as_str()));
    drop(read);
    // Taken from the file: nothing evaluated (SOLIDCRAFT_NO_MODEL_CACHE evaluates anyway), or
    // only the features whose state a thinned file left out.
    let adopted = saved.is_some() && s.model.last_recomputed == 0;
    print_line(
        &json!({"step": "evaluate", "ms": t.elapsed().as_secs_f64() * 1000.0, "adopted": adopted, "recomputed": s.model.last_recomputed}).to_string(),
    )?;
    for r in &s.model.results {
        print_line(&json!({"step": "feature", "id": r.id, "name": r.name, "ms": r.time_ms(), "error": r.error}).to_string())?;
    }
    let t = std::time::Instant::now();
    let st = s.world_state().map_err(|e| e.to_string())?;
    let place_ms = t.elapsed().as_secs_f64() * 1000.0;
    // As the desktop app prepares a design it opened.
    st.warm_meshes(|| true);
    let triangles: usize = st.bodies.iter().map(|b| b.mesh().triangles.len()).sum();
    print_line(&format!(
        "{}",
        json!({"step": "mesh", "ms": t.elapsed().as_secs_f64() * 1000.0, "place_ms": place_ms, "bodies": st.bodies.len(), "triangles": triangles})
    ))?;
    // The imports' checks run on after the design shows, as in the app, which then takes the
    // parts they healed (an evaluation); each checked import is kept for the next open
    // (`use_step_import_store`). Waited for here, after the open's own steps are timed, so what
    // follows works on the design as the app has it and the next run of this build finds them.
    let t = std::time::Instant::now();
    for report in s.model.results.iter().filter_map(|r| r.import_report.as_ref()) {
        report.checks.wait();
    }
    let mut s = s;
    let healed = s.settle_import_checks();
    solidcraft_engine::kernel::wait_for_kept_imports();
    print_line(&json!({"step": "import_checks", "ms": t.elapsed().as_secs_f64() * 1000.0, "healed": healed}).to_string())?;
    let flag = |name: &str| args.iter().position(|a| a == name);
    // `--save PATH`: save the opened design without its model cache (to PATH.plain.sc) and
    // as the app does, with it, then read the cache back.
    let s = match flag("--save").and_then(|i| args.get(i + 1)) {
        Some(out) => {
            let mut s = s;
            // Without the cache first, for comparison.
            let plain = format!("{out}.plain.{}", solidcraft_engine::io::DESIGN_EXT);
            let t = std::time::Instant::now();
            s.execute("file.save_as", &json!({"path": plain, "cache": false})).map_err(|e| e.to_string())?;
            let plain_ms = t.elapsed().as_secs_f64() * 1000.0;
            let plain_bytes = std::fs::metadata(&plain).map(|m| m.len()).unwrap_or(0);
            let t = std::time::Instant::now();
            let saved = s.execute("file.save_as", &json!({"path": out})).map_err(|e| e.to_string())?;
            let save_ms = t.elapsed().as_secs_f64() * 1000.0;
            let bytes = std::fs::read(out).map_err(|e| format!("{out}: {e}"))?;
            let t = std::time::Instant::now();
            let cached = solidcraft_engine::io::read_design_geometry(&bytes).map(|m| m.bodies.len());
            let read_ms = t.elapsed().as_secs_f64() * 1000.0;
            // Why bodies could not be kept exactly, when the cache was left out.
            let mut refused = std::collections::BTreeMap::<String, usize>::new();
            if cached.is_none() {
                for b in &s.model.state().bodies {
                    if let Err(e) = solidcraft_engine::kernel::encode_native_body(&b.body) {
                        *refused.entry(e.to_string()).or_default() += 1;
                    }
                }
            }
            print_line(&format!(
                "{}",
                json!({"step": "save", "ms": save_ms, "bytes": bytes.len(), "plain_ms": plain_ms, "plain_bytes": plain_bytes, "cached_bodies": cached, "cache_read_ms": read_ms, "refused": refused, "cache_not_saved": saved.get("cache_not_saved")})
            ))?;
            s
        }
        None => s,
    };
    // `--display LEVEL`: the display plans the viewport draws at that display quality, made as
    // the GPU viewport makes them; `--edit NAME EXPR` then changes a parameter and times the
    // evaluation and the plans of the bodies it changed.
    let s = match flag("--ops").and_then(|i| args.get(i + 1)) {
        Some(ops) => bench_ops(s, ops)?,
        None => s,
    };
    let Some(level) = flag("--display").and_then(|i| args.get(i + 1)) else { return Ok(()) };
    let q = solidcraft_engine::doc::display_quality::DisplayQuality::parse(level).ok_or("--display: coarse, normal, fine or ultra")?;
    let plans = |st: &solidcraft_engine::doc::ModelState| {
        let t = std::time::Instant::now();
        solidcraft_engine::kernel::for_each_on_threads(st.bodies.as_slice(), 16, |b| {
            let _ = b.plan_mesh_at(q);
        });
        let triangles: usize = st.bodies.iter().filter_map(|b| b.plan_mesh_at(q)).map(|m| m.triangles.len()).sum();
        (t.elapsed().as_secs_f64() * 1000.0, triangles)
    };
    let (ms, triangles) = plans(&st);
    print_line(&json!({"step": "display", "quality": q.id(), "ms": ms, "triangles": triangles}).to_string())?;
    if let Some(i) = flag("--edit") {
        let (Some(name), Some(expr)) = (args.get(i + 1), args.get(i + 2)) else { return Err("--edit NAME EXPR".into()) };
        let mut s = s;
        let t = std::time::Instant::now();
        s.execute("parameters.change", &json!({"name": name, "expression": expr})).map_err(|e| e.to_string())?;
        let eval_ms = t.elapsed().as_secs_f64() * 1000.0;
        let st = s.world_state().map_err(|e| e.to_string())?;
        let t = std::time::Instant::now();
        st.warm_meshes(|| true);
        let mesh_ms = t.elapsed().as_secs_f64() * 1000.0;
        let (ms, triangles) = plans(&st);
        print_line(&format!(
            "{}",
            json!({"step": "edit", "quality": q.id(), "evaluate_ms": eval_ms, "mesh_ms": mesh_ms, "display_ms": ms, "triangles": triangles})
        ))?;
    }
    Ok(())
}

/// `read_session` is private to this binary, so its tests live here rather than in `tests/`
/// (`tests/model_cache.rs` covers the same through the engine's `doc.open`).
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use serde_json::json;
    use solidcraft_engine::Session;

    use super::{
        MCP_SWITCH_FLAGS, MCP_VALUED_FLAGS, SCRIPT_ON_A_DESIGN, eval_problems, export_chord, export_purpose, known_args, measure_ok, naming_written,
        note_written_files, one_positional, parse_exec_args, parse_mcp_http_args, read_session, says_design, skipped_body_lines, step_command,
    };

    #[test]
    fn picture_diagnostic_escapes_control_characters() {
        assert_eq!(super::picture_diagnostic("Fillet1\n\u{1b}[31m", "bad\r\nerror"), r"Fillet1\n\u{1b}[31m: bad\r\nerror");
        assert_eq!(super::picture_diagnostic("Échanfrein", "failed"), "Échanfrein: failed");
    }

    /// A file is a design by its own `format` alone, wherever that stands in it, and is read to its
    /// end: a cut-off file or one with text after it is neither a design nor a script.
    #[test]
    fn a_design_is_told_from_a_script_by_its_format() {
        for design in [
            r#"{"format":"solidcraft/98","name":"A","features":[]}"#,
            r#"{"name":"A","features":[{"format":1}],"format":"solidcraft/1"}"#,
            r#"{"format":"solvecraft/3"}"#,
            r#"{"format":"solidcraft/9999"}"#,
        ] {
            assert!(says_design(design.as_bytes()).unwrap(), "{design}");
        }
        for script in [
            r#"{"commands":[{"command":"sketch.create","params":{"plane":"XY"}}]}"#,
            r#"{"commands":[],"format":"mine/1"}"#,
            r#"{"commands":[],"format":{"format":"solidcraft/98"}}"#,
            r#"{"nested":{"format":"solidcraft/98"}}"#,
            r#"["solidcraft/98"]"#,
            r#""solidcraft/98""#,
            r#"{"format":["solidcraft/98"]}"#,
            "null",
            "-1",
            "1.5",
        ] {
            assert!(!says_design(script.as_bytes()).unwrap(), "{script}");
        }
        for broken in ["", "{", r#"{"format":"solidcraft/98""#, r#"{"format":"solidcraft/98"} x"#, "ISO-10303-21;"] {
            assert!(says_design(broken.as_bytes()).is_err(), "{broken}");
        }
    }

    /// An argument that is not valid Unicode is refused, by name, never a crash (`std::env::args`
    /// panics on it) and never read with `�` in its bad part, which as a file to write would be
    /// another file. Arguments that are all Unicode are read as given.
    #[test]
    fn an_argument_that_is_not_unicode_is_refused_not_read_as_another_name() {
        #[cfg(unix)]
        let bad = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(b"caf\xe9.json".to_vec())
        };
        #[cfg(windows)]
        let bad = {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[0x63, 0x61, 0x66, 0xD800, 0x2E, 0x6A, 0x73, 0x6F, 0x6E])
        };
        assert!(bad.to_str().is_none(), "the argument must not be Unicode");
        let refused = super::text_arguments(["eval".into(), "valid.sc".into(), "--json-out".into(), bad]).unwrap_err();
        assert!(refused.contains("`caf\u{FFFD}.json` is not valid Unicode"), "{refused}");
        let read = super::text_arguments(["eval".into(), "café.sc".into(), "--json-out".into(), "out.json".into()]);
        assert_eq!(read.unwrap(), ["eval", "café.sc", "--json-out", "out.json"]);
    }

    /// The leading `--kernel`, `--kernel-route` and `--kernel-fallback` are the CLI's; a
    /// command's own come after it.
    #[test]
    fn the_leading_kernel_flags_are_the_clis() {
        let mut args: Vec<String> =
            ["--kernel-route", "fillet=probe", "--kernel", "alt", "--kernel-fallback", "refuse", "kernel-cases", "--kernel", "x"]
                .map(String::from)
                .to_vec();
        let want = super::KernelFlags { kernel: Some("alt".to_owned()), route: Some("fillet=probe".to_owned()), fallback: Some("refuse".to_owned()) };
        assert_eq!(super::kernel_flags(&mut args), Ok(want));
        assert_eq!(args, ["kernel-cases", "--kernel", "x"]);
        let mut none: Vec<String> = vec!["run".to_owned()];
        assert_eq!(super::kernel_flags(&mut none), Ok(super::KernelFlags::default()));
        assert!(super::kernel_flags(&mut vec!["--kernel".to_owned()]).is_err());
        assert!(
            super::kernel_flags(&mut ["--kernel-fallback", "never"].map(String::from).to_vec()).is_err(),
            "a fallback it cannot read stops the run"
        );
    }

    /// A file removed when the test ends, failed or not.
    struct Temp(std::path::PathBuf);

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn snapshot_and_render_fail_before_writing_when_a_visible_body_cannot_mesh() {
        use solidcraft_engine::kernel::{api, held_kernel};
        use std::sync::Arc;

        #[derive(Debug)]
        struct MissingBoundary;
        impl api::HeldKernel for MissingBoundary {
            fn backend(&self) -> api::BackendId {
                api::BackendId("missing-boundary")
            }
            fn primitive(&self, _: &api::Primitive) -> Option<Result<Arc<dyn api::HeldBody>, api::BackendError>> {
                Some(Ok(Arc::new(Self)))
            }
        }
        impl api::HeldBody for MissingBoundary {
            fn backend(&self) -> api::BackendId {
                api::HeldKernel::backend(self)
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn export(&self) -> Result<api::Exported, api::BackendError> {
                Err(api::BackendError::Unsupported("no record".into()))
            }
            fn bounds(&self) -> Option<[[f64; 3]; 2]> {
                Some([[0.; 3], [10.; 3]])
            }
            fn counts(&self) -> Option<(usize, usize)> {
                Some((0, 0))
            }
            fn is_sheet(&self) -> Option<bool> {
                Some(false)
            }
            fn mass(&self) -> Option<Result<api::HeldMass, api::BackendError>> {
                Some(Ok(api::HeldMass { volume: 1000., area: 600., centroid: [5.; 3] }))
            }
            fn tessellate(&self, _: f64, _: Option<f64>) -> Option<Result<api::HeldMesh, api::BackendError>> {
                Some(Err(api::BackendError::Failed("missing boss boundary".into())))
            }
        }

        solidcraft_engine_app::install();
        let file = |ext| Temp(std::env::temp_dir().join(format!("solidcraft-missing-boundary-{}.{ext}", std::process::id())));
        let script = file("json");
        let out = file("png");
        let part = json!([{"command":"solid.box","params":{"length":10,"width":10,"height":10,"body_name":"Plate"}}]);
        std::fs::write(&script.0, part.to_string()).unwrap();
        for command in ["snapshot", "render"] {
            let args = strs(&[command, script.0.to_str().unwrap(), "--out", out.0.to_str().unwrap()]);
            let result = held_kernel::with(Arc::new(MissingBoundary), || super::run_command(&args));
            let error = result.as_ref().unwrap_err();
            assert!(error.contains("Plate") && error.contains("missing boss boundary"), "{command}: {error}");
            assert_eq!(super::exit_code(result), std::process::ExitCode::FAILURE);
            assert!(!out.0.exists(), "{command} wrote an incomplete picture");
        }
    }

    /// `run`, `eval` and `snapshot` open a design saved with its model from that model, as Open
    /// does, instead of evaluating its timeline again; the design is the one saved.
    #[test]
    fn a_design_saved_with_its_model_is_opened_without_evaluating() {
        solidcraft_engine::io::set_evaluation_source(super::EVALUATION_SOURCE);
        // The profiler is process-wide and kernel-case tests switch it on: hold it for this test.
        #[cfg(feature = "solidcore")]
        let _profiler = super::kernel_cases::profiler_lock();
        let path = Temp(std::env::temp_dir().join(format!("solidcraft-read-session-{}.solidcraft", std::process::id())));
        let mut built = solidcraft_engine_app::session();
        built.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        built.execute("solid.fillet", &json!({"edges": [[10, 20, 15]], "radius": 2})).unwrap();
        built.execute("file.save_as", &json!({"path": path.0.to_string_lossy()})).unwrap();
        let bytes = std::fs::read(&path.0).unwrap();
        assert!(solidcraft_engine::io::read_design_geometry(&bytes).is_some(), "the save keeps the model");
        let s = read_session(&path.0.to_string_lossy(), solidcraft_engine::schema::ParamCheck::Off, solidcraft_engine::kernel::Validation::default())
            .unwrap();
        assert_eq!(s.model.last_recomputed, 0, "opened from the model the file keeps");
        let volume =
            |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).sum::<f64>();
        assert_eq!(volume(&s).to_bits(), volume(&built).to_bits());
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        // `doc.info`'s `disk` says what was read from the file on the command line too (#30605).
        let disk = s.disk.expect("the design was opened from a file");
        assert_eq!(disk.len as usize, bytes.len());
        assert!(disk.modified_ns.is_some(), "the file's modified time is kept");
        assert!(disk.sha256().is_some());
        assert_eq!(disk.sha256(), built.disk.unwrap().sha256(), "--in keeps the same file fingerprint as Save");
        // `--profile` records the evaluation, so the timeline is evaluated as before. Asked of
        // the command, not read off the process-wide profiler: the kernel cases these tests run
        // beside switch it on to count their own work, and a design opened meanwhile was
        // evaluated (this test failed only with the whole library running).
        let _asked = super::profiling::asked_for_test();
        let s = read_session(&path.0.to_string_lossy(), solidcraft_engine::schema::ParamCheck::Off, solidcraft_engine::kernel::Validation::default())
            .unwrap();
        assert!(s.model.last_recomputed > 0, "evaluated while profiling");
        assert_eq!(volume(&s).to_bits(), volume(&built).to_bits());
    }

    /// With no model in the file, the first `--in` evaluates it. Later runs and
    /// `doc.open` can take that evaluation without changing the source file (#29965).
    #[test]
    fn a_design_without_a_model_reuses_the_cli_rebuild() {
        solidcraft_engine::io::set_evaluation_source(super::EVALUATION_SOURCE);
        #[cfg(feature = "solidcore")]
        let _profiler = super::kernel_cases::profiler_lock();
        solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-cli-test-imports-{}", std::process::id())));
        let file = Temp(std::env::temp_dir().join(format!("solidcraft-rebuild-{}.sc", std::process::id())));
        let path = file.0.to_string_lossy();
        let open = || read_session(&path, solidcraft_engine::schema::ParamCheck::Strict, solidcraft_engine::kernel::Validation::default()).unwrap();
        let mut built = solidcraft_engine_app::session();
        built.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        built.execute("file.save_as", &json!({"path": path, "cache": false})).unwrap();
        let bytes = std::fs::read(&file.0).unwrap();
        assert!(solidcraft_engine::io::read_design_geometry(&bytes).is_none());
        assert!(open().model.recomputed > 0);
        solidcraft_engine::wait_for_kept_designs();
        let again = open();
        assert_eq!(again.model.recomputed, 0, "the second --in takes the kept model");
        assert_eq!(again.disk.unwrap().len as usize, bytes.len());
        let volume = solidcraft_engine::kernel::measure(&again.model.state().bodies[0].body).unwrap().volume;
        assert!((volume - 6000.0).abs() < 1e-6);
        let mut desktop = solidcraft_engine_app::session();
        desktop.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(desktop.model.recomputed, 0, "Open can reuse the same rebuild");
        assert_eq!(std::fs::read(&file.0).unwrap(), bytes);
        let _asked = super::profiling::asked_for_test();
        assert!(open().model.recomputed > 0, "profiling still measures the rebuild");
    }

    /// A STEP file loads with SMLib's check of its parts ended, so `eval` reports what the check
    /// found every run, not only when the check ended before the report was written (#5727).
    #[test]
    fn a_step_file_loads_with_its_import_check_ended() {
        let path = Temp(std::env::temp_dir().join(format!("solidcraft-load-step-{}.step", std::process::id())));
        // A cached import would come back checked: this read must make its own check.
        solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-cli-test-imports-{}", std::process::id())));
        let mut built = solidcraft_engine_app::session();
        built.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        built.execute("file.export", &json!({"path": path.0.to_string_lossy()})).unwrap();
        // The check is held open while the load runs on another thread.
        let open = solidcraft_engine::kernel::ImportChecks::hold_open_for_tests();
        let (tx, rx) = std::sync::mpsc::channel();
        let file = path.0.to_string_lossy().into_owned();
        let loading = std::thread::spawn(move || {
            let s = super::load(&file).unwrap();
            tx.send(s.model.checking_imports()).unwrap();
        });
        assert!(rx.recv_timeout(std::time::Duration::from_secs(1)).is_err(), "the load waits for the import's check");
        drop(open);
        assert_eq!(rx.recv().ok(), Some(false), "loaded with the check ended");
        loading.join().unwrap();
    }

    /// A packed STEP file is an input as the file inside it is, and a kind of STEP package that is
    /// not read says so, instead of failing as a damaged design or a script that is no JSON.
    #[test]
    fn a_packed_step_file_is_an_input() {
        solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-cli-test-imports-{}", std::process::id())));
        let file = |ending: &str| Temp(std::env::temp_dir().join(format!("solidcraft-packed-input-{}.{ending}", std::process::id())));
        let (plain, packed) = (file("step"), file("stpZ"));
        let mut built = solidcraft_engine_app::session();
        built.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        built.execute("file.export", &json!({"path": plain.0.to_string_lossy()})).unwrap();
        let archive = solidcraft_engine::io::safe_zip::write(&[("part.stp", &std::fs::read(&plain.0).unwrap())]).unwrap();
        std::fs::write(&packed.0, &archive).unwrap();
        let s = super::load(&packed.0.to_string_lossy()).unwrap();
        let volume = solidcraft_engine::kernel::measure(&s.model.state().bodies[0].body).unwrap().volume;
        assert!((volume - 6000.0).abs() < 1e-6, "{volume}");
        for (ending, reason) in [("stpA", "holds several STEP files"), ("stpxZ", "holds STEP data as XML")] {
            let unread = file(ending);
            std::fs::write(&unread.0, &archive).unwrap();
            let said = super::load(&unread.0.to_string_lossy()).err().unwrap();
            assert!(said.contains(reason), "{said}");
        }
    }

    /// `eval` measures a STEP file's bodies while SMLib's check of its parts runs, as 0.52 did
    /// beside the check, instead of on one thread after it: the load still ends with the check
    /// ended, and measures the same as a load that measures after it.
    #[test]
    fn a_step_file_is_measured_while_its_import_check_runs() {
        use std::time::{Duration, Instant};
        let path = Temp(std::env::temp_dir().join(format!("solidcraft-measure-step-{}.step", std::process::id())));
        // A cached import would come back checked: this read must make its own check.
        solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-cli-test-imports-{}", std::process::id())));
        let mut built = solidcraft_engine_app::session();
        built.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        built.execute("file.export", &json!({"path": path.0.to_string_lossy()})).unwrap();
        let file = path.0.to_string_lossy().into_owned();
        // The check is held open while the read and the settle run.
        let open = solidcraft_engine::kernel::ImportChecks::hold_open_for_tests();
        let mut s = super::read_session(&file, solidcraft_engine::schema::ParamCheck::Off, solidcraft_engine::kernel::Validation::default()).unwrap();
        assert!(s.model.checking_imports(), "the check runs on after the read");
        let body = s.world_state().unwrap().bodies.first().expect("the box").body.clone();
        assert_eq!(body.cached_measure_bits().0, None, "not measured by the read");
        let (tx, rx) = std::sync::mpsc::channel();
        let settling = std::thread::spawn(move || {
            super::settle_import_checks_before(&mut s, super::Next::Measure);
            let checking = s.model.checking_imports();
            tx.send((checking, s.execute("inspect.measure", &json!({})).unwrap())).unwrap();
        });
        let start = Instant::now();
        while body.cached_measure_bits().0.is_none() {
            assert!(start.elapsed() < Duration::from_secs(60), "the body is measured while the check runs");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "the settle waits for the import's check");
        drop(open);
        let (checking, measured) = rx.recv().unwrap();
        settling.join().unwrap();
        assert!(!checking, "settled with the check ended");
        let mut waited = super::load(&file).unwrap();
        assert_eq!(measured, waited.execute("inspect.measure", &json!({})).unwrap(), "measured as a load that waits first");
    }

    /// A design saved after a STEP insert keeps its model cache, which `file.save_as` leaves out
    /// while the import's check of its parts still runs (#20133): `run` and `exec` wait for the
    /// check before they save, as `load` waits for the checks of the design it opens (#5727), so
    /// the design they save does not rebuild in full every time it opens.
    #[test]
    fn a_design_saved_after_a_step_insert_waits_for_its_check_and_keeps_its_model() {
        solidcraft_engine::io::set_evaluation_source(super::EVALUATION_SOURCE);
        let step = Temp(std::env::temp_dir().join(format!("solidcraft-save-checked-{}.step", std::process::id())));
        let design = Temp(std::env::temp_dir().join(format!("solidcraft-save-checked-{}.{}", std::process::id(), solidcraft_engine::io::DESIGN_EXT)));
        // A cached import would come back checked: this insert must make its own check.
        solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-cli-test-imports-{}", std::process::id())));
        let mut built = solidcraft_engine_app::session();
        built.execute("solid.box", &json!({"length": 11, "width": 21, "height": 31})).unwrap();
        built.execute("file.export", &json!({"path": step.0.to_string_lossy()})).unwrap();
        // The check is held open while the insert and the save run on another thread.
        let open = solidcraft_engine::kernel::ImportChecks::hold_open_for_tests();
        let (tx, rx) = std::sync::mpsc::channel();
        let (file, out) = (step.0.to_string_lossy().into_owned(), design.0.to_string_lossy().into_owned());
        let saving = std::thread::spawn(move || {
            let mut s = solidcraft_engine_app::session();
            s.execute("file.insert_step", &json!({"path": file})).unwrap();
            super::settle_import_checks(&mut s);
            tx.send(s.execute("file.save_as", &json!({"path": out})).unwrap()).unwrap();
        });
        assert!(rx.recv_timeout(std::time::Duration::from_secs(1)).is_err(), "the save waits for the import's check");
        drop(open);
        let reply = rx.recv().unwrap();
        saving.join().unwrap();
        assert!(!reply.to_string().contains("Model cache not saved"), "{reply}");
        let bytes = std::fs::read(&design.0).unwrap();
        assert!(solidcraft_engine::io::read_design_geometry(&bytes).is_some(), "saved with its model cache");
    }

    /// `--fail-on-import-warnings` reads what an import's check of its parts found once it ended:
    /// a part the check repaired is a warning as one that still needs repair is, and a part it
    /// passes is none.
    #[test]
    fn a_part_the_import_check_repaired_or_fails_is_an_import_warning() {
        use solidcraft_engine::kernel::{ImportIssue, IssueKind};
        let step = Temp(std::env::temp_dir().join(format!("solidcraft-check-warnings-{}.step", std::process::id())));
        solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-cli-test-imports-{}", std::process::id())));
        let mut built = solidcraft_engine_app::session();
        built.execute("solid.box", &json!({"length": 12, "width": 22, "height": 32})).unwrap();
        built.execute("file.export", &json!({"path": step.0.to_string_lossy()})).unwrap();
        let file = step.0.to_string_lossy().into_owned();
        for kind in [None, Some(IssueKind::Repaired), Some(IssueKind::NeedsRepair)] {
            let mut s = solidcraft_engine_app::session();
            let id = s.execute("file.insert_step", &json!({"path": file})).unwrap()["feature"].as_u64().unwrap();
            // A check of the import that ends with what `kind` says of its part.
            let end = s.model.running_import_check_for_tests(id);
            let found = |kind| ImportIssue {
                kind,
                item: None,
                part: "Box".into(),
                paths: Vec::new(),
                faces: 0,
                times: 1,
                detail: "solid 'Box': found".into(),
            };
            end(kind.map(found).into_iter().collect());
            super::settle_import_checks(&mut s);
            assert_eq!(super::print_import_check_warnings(&file, &s, None, &[], true), kind.is_some(), "{kind:?}");
            // Without the option only a part that needs repair is said, and not twice.
            let needs_repair = kind == Some(IssueKind::NeedsRepair);
            assert_eq!(super::print_import_check_warnings(&file, &s, None, &[], false), needs_repair, "{kind:?}");
            assert!(!super::print_import_check_warnings(&file, &s, None, &["solid 'Box': found".to_string()], true), "{kind:?}");
        }
    }

    /// A body left out of an export is named on its own line, with why, and the line is the same
    /// whether or not the file's other notes are shown.
    #[test]
    fn a_body_left_out_of_an_export_is_named_on_stderr() {
        let reply = json!({
            "path": "out.stl",
            "skipped": ["BrokenSliver"],
            "warnings": ["Bolt: face 3 is short of its chord tolerance", "BrokenSliver: skipped: meshing failed (BrokenSliver: tessellation: face 7 (cylinder))"]
        });
        let lines = skipped_body_lines("out.stl", &reply);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("out.stl: warning: body BrokenSliver is NOT in this file"), "{lines:?}");
        assert!(lines[0].contains("face 7"), "{lines:?}");
        assert!(skipped_body_lines("out.stl", &json!({"path": "out.stl", "warnings": ["Bolt: a note"]})).is_empty());
    }

    /// A body the measurement left out of its totals is named with why, and a measurement that left
    /// none out is Ok: `run` and `eval` fail on this as they do on a failed feature (#25680).
    #[test]
    fn a_body_left_out_of_the_measurement_fails_the_run() {
        let m = json!({
            "body_count": 2,
            "total": {"volume_mm3": 1000.0},
            "unmeasured_bodies": [{"body": "BrokenSliver", "reason": "solidcore: mass_properties: solidcore failed (status 1001)"}],
        });
        let e = measure_ok(&m, "so its totals are not the whole part").unwrap_err();
        assert!(e.starts_with("1 body(s) could not be measured, so its totals are not the whole part"), "{e}");
        assert!(e.contains("BrokenSliver: solidcore: mass_properties"), "{e}");
        // A body with no reason given is still named.
        assert!(measure_ok(&json!({"unmeasured_bodies": [{"body": "Sliver"}]}), "so the run fails").unwrap_err().contains("Sliver: no reason given"));
        // Every body measured: the run goes on with status 0, as before.
        assert_eq!(measure_ok(&json!({"body_count": 1, "total": {"volume_mm3": 1000.0}}), "so the run fails"), Ok(()));
        assert_eq!(measure_ok(&json!({"unmeasured_bodies": []}), "so the run fails"), Ok(()));
    }

    /// A design with a failing feature and a body the measurement left out: `eval` names both, so
    /// neither is hidden behind the other (#25833 review). Either problem on its own is one block,
    /// and a whole design is none.
    #[test]
    fn a_failing_feature_and_an_unmeasurable_body_are_both_named() {
        // The box is made while its length is a real size and broken by the parameter after it: a
        // failed feature is a rebuild result, not a rejected command.
        let mut broken = solidcraft_engine_app::session();
        broken.execute("parameters.add", &json!({"name": "Size", "expression": "10 mm"})).unwrap();
        broken.execute("solid.box", &json!({"length": "Size", "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        broken.execute("parameters.change", &json!({"name": "Size", "expression": "0 mm"})).unwrap();
        let left_out = json!({
            "body_count": 2,
            "unmeasured_bodies": [{"body": "BrokenSliver", "reason": "solidcore: mass_properties: solidcore failed (status 1001)"}],
        });
        let both = eval_problems(&broken, &left_out);
        assert_eq!(both.len(), 2, "{both:?}");
        assert!(both[0].starts_with("1 timeline feature(s) failed") && both[0].contains("Box1"), "{both:?}");
        assert!(both[1].starts_with("1 body(s) could not be measured") && both[1].contains("BrokenSliver"), "{both:?}");
        assert_eq!(eval_problems(&broken, &json!({"body_count": 2})), both[..1].to_vec());
        let mut whole = solidcraft_engine_app::session();
        whole.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
        assert!(eval_problems(&whole, &json!({"body_count": 1, "total": {"volume_mm3": 6000.0}})).is_empty());
    }

    /// #45529: only what a step's result says was written counts, each file once and in full: not
    /// the file a step read, a dry run's names, nor an export beside a save that failed.
    #[test]
    fn a_steps_result_gives_the_files_it_wrote() {
        let full = |path: &str| std::path::absolute(path).unwrap().to_string_lossy().into_owned();
        let mut written = Vec::new();
        for (command, r, files) in [
            ("file.insert_step", json!({"path": "in.step", "feature": 1, "bodies": ["Body1"]}), &[][..]),
            (
                "file.save",
                json!({"path": "a.sc", "bytes": 10, "also_exported": [
                    {"format": "stl", "path": "a.stl"},
                    {"format": "step", "path": "a.step", "error": "a folder has that name"},
                ]}),
                &["a.sc", "a.stl"],
            ),
            ("file.save", json!({"path": full("a.sc"), "bytes": 12}), &[]),
            (
                "file.save_all",
                json!({"saved": [{"path": "all.sc", "bytes": 9, "also_exported": [{"format": "3mf", "path": "all.3mf"}]}],
                    "skipped": [{"path": "kept.sc", "reason": "read_only"}]}),
                &["all.sc", "all.3mf"],
            ),
            ("file.package", json!({"path": "pack.sc", "bytes": 10}), &["pack.sc"]),
            ("file.export_obj", json!({"path": "b.obj", "bytes": 10, "files": ["b.mtl", "b.obj"]}), &["b.mtl", "b.obj"]),
            ("file.export_sdf", json!({"path": "robot", "format": "Sdf", "files": ["robot/model.sdf"]}), &["robot/model.sdf"]),
            ("file.export_parts", json!({"folder": "parts", "dry_run": true, "files": [{"name": "P", "path": "parts/dry.step"}]}), &[]),
            (
                "file.export_parts",
                json!({"folder": "parts", "dry_run": false, "files": [{"name": "P", "path": "parts/p.step", "bytes": 9}]}),
                &["parts/p.step"],
            ),
            ("sheet.export_dxf", json!({"files": [{"body": "Lid", "path": "lid.dxf", "bends": 2}]}), &["lid.dxf"]),
            ("sketch.export_dxf", json!({"path": "s.dxf"}), &["s.dxf"]),
            ("parameters.export", json!({"format": "csv", "path": null, "text": ""}), &[]),
            ("assembly.bom", json!({"path": "bom.csv", "format": "csv", "rows": []}), &["bom.csv"]),
            ("component.split_all", json!({"parts": [{"component": 1, "name": "P", "path": "P.scprt"}], "assembly": "asm.scasm"}), &["P.scprt"]),
            ("component.extract", json!({"path": "Lid.sc", "file": "linked/Lid.sc"}), &["linked/Lid.sc"]),
            ("component.save_part", json!({"path": "Lid.scprt", "file": "linked/Lid.scprt"}), &["linked/Lid.scprt"]),
            ("motion.simulate", json!({"steps": 4, "output_path": "run.json"}), &["run.json"]),
            ("edit.undo", json!(null), &[]),
        ] {
            let before = written.len();
            note_written_files(command, &r, &mut written);
            let expected: Vec<String> = files.iter().map(|file| full(file)).collect();
            assert_eq!(written[before..], expected, "{command}: {r}");
        }
        assert_eq!(naming_written("stopped".into(), &[]), "stopped");
        let script = json!({"commands": [{"command": "solid.box"}, {"id": "File.Save"}, {}]});
        assert_eq!([0, 1, 2, 3].map(|step| step_command(&script, step)), ["solid.box", "file.save", "", ""]);
    }

    fn strs(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn http_session_designs_require_blank_headless_http_sessions() {
        for flags in [
            &["--headless"][..],
            &["--http", "127.0.0.1:0"],
            &["--headless", "--http", "127.0.0.1:0", "--in", "a.sc"],
            &["--headless", "--http", "127.0.0.1:0", "--connect", "127.0.0.1:7878"],
        ] {
            let mut args = strs(flags);
            args.push("--http-session-designs".into());
            let Err(error) = parse_mcp_http_args(&args) else { panic!("accepted {flags:?}") };
            assert!(error.contains("--http-session-designs"), "{flags:?}: {error}");
        }
    }

    #[test]
    fn mcp_known_args_rejects_typos_and_accepts_every_documented_flag() {
        let valid = strs(&[
            "--headless",
            "--in",
            "design.sc",
            "--connect",
            "127.0.0.1:7878",
            "--token",
            "secret",
            "--allow-path",
            "/tmp/a",
            "--allow-path",
            "/tmp/b",
            "--allow-any-path",
            "--require-allow-path",
            "--param-check",
            "strict",
            "--render-gpu",
            "--compact",
            "--structured",
            "--all-tools",
            "--step-mode",
            "--step-log",
            "steps.jsonl",
            "--http",
            "127.0.0.1:0",
            "--http-token-file",
            "mcp.token",
            "--http-info-file",
            "mcp-info.json",
            "--http-session-designs",
        ]);
        assert!(known_args("mcp", &valid, MCP_VALUED_FLAGS, MCP_SWITCH_FLAGS, false).is_ok());

        for (bad, expect) in [
            (&["--conect", "127.0.0.1:1234"][..], "mcp doesn't take --conect"),
            (&["--compcat"][..], "mcp doesn't take --compcat"),
            (&["--allow-paths", "/tmp"][..], "mcp doesn't take --allow-paths"),
            (&["stray"][..], "mcp doesn't take stray"),
            (&["--connect"][..], "mcp: --connect needs a value"),
            (&["--allow-path", "--compact"][..], "mcp: --allow-path needs a value"),
        ] {
            let err = known_args("mcp", &strs(bad), MCP_VALUED_FLAGS, MCP_SWITCH_FLAGS, false).unwrap_err();
            assert!(err.contains(expect), "{bad:?}: {err}");
        }
    }

    #[test]
    fn mcp_connect_refuses_another_machine_before_connecting() {
        for addr in ["example.com:7878", "192.168.1.10:7878", "[2001:db8::1]:7878", "0.0.0.0:7878"] {
            let err = crate::cmd_mcp(&strs(&["--connect", addr])).unwrap_err();
            assert!(err.contains("only connects to this machine") && err.contains(addr), "{addr}: {err}");
        }
        // A missing port is named as such first, whatever the host.
        for addr in ["localhost", "127.0.0.1:0", "example.com"] {
            let err = crate::cmd_mcp(&strs(&["--connect", addr])).unwrap_err();
            assert!(err.contains("HOST:PORT"), "{addr}: {err}");
        }
    }

    #[test]
    fn export_chord_validates_bounds_and_duplicates() {
        assert_eq!(export_chord("run", &strs(&[])).unwrap(), None);
        assert_eq!(export_chord("run", &strs(&["--chord", "0.05"])).unwrap(), Some(0.05));
        assert_eq!(export_chord("run", &strs(&["--chord", "0.001"])).unwrap(), Some(0.001));
        assert_eq!(export_chord("run", &strs(&["--chord", "1000"])).unwrap(), Some(1000.0));
        for bad in ["0", "0.0005", "1000.1", "-0.1", "NaN", "inf", "fine"] {
            let err = export_chord("run", &strs(&["--chord", bad])).unwrap_err();
            assert!(err.contains("--chord must be"), "{bad}: {err}");
        }
        let dup = export_chord("run", &strs(&["--chord", "0.1", "--chord", "0.2"])).unwrap_err();
        assert!(dup.contains("more than once"), "{dup}");
    }

    #[test]
    fn export_purpose_takes_its_two_words_and_needs_an_openusd_out() {
        assert_eq!(export_purpose("run", &strs(&["--out", "a.stl"])).unwrap(), None);
        for purpose in ["interchange", "distribution"] {
            assert_eq!(export_purpose("run", &strs(&["--out", "a.stl", "--out", "a.USDZ", "--purpose", purpose])).unwrap(), Some(purpose));
        }
        let bad = export_purpose("run", &strs(&["--out", "a.usdz", "--purpose", "print"])).unwrap_err();
        assert!(bad.contains("--purpose must be interchange or distribution, not `print`"), "{bad}");
        let none = export_purpose("run", &strs(&["--out", "a.stl", "--purpose", "distribution"])).unwrap_err();
        assert!(none.contains("no --out here writes one"), "{none}");
    }

    #[test]
    fn parse_exec_args_handles_optional_in_and_save_flags() {
        assert_eq!(parse_exec_args(&strs(&["file.new"])).unwrap(), (None, None, "file.new", None));
        assert_eq!(parse_exec_args(&strs(&["solid.box", r#"{"length":1}"#])).unwrap(), (None, None, "solid.box", Some(r#"{"length":1}"#)));
        assert_eq!(
            parse_exec_args(&strs(&["--in", "a.sc", "--save", "b.sc", "solid.box", r#"{"length":1}"#])).unwrap(),
            (Some("a.sc"), Some("b.sc"), "solid.box", Some(r#"{"length":1}"#))
        );
        assert_eq!(parse_exec_args(&strs(&["inspect.measure", "--in", "a.sc"])).unwrap(), (Some("a.sc"), None, "inspect.measure", None));
        assert!(parse_exec_args(&strs(&["--bogus", "file.new"])).unwrap_err().contains("exec doesn't take --bogus"));
        assert!(parse_exec_args(&strs(&["--in", "a.sc", "--in", "b.sc", "file.new"])).unwrap_err().contains("only once"));
        assert!(parse_exec_args(&strs(&["file.new", "{}", "extra"])).unwrap_err().contains("unexpected argument"));
    }

    /// The file `run`, `eval` and `snapshot` read: options and their values around it are never a
    /// second file, and a second file or a short option is refused, not left out.
    #[test]
    fn one_positional_finds_the_one_file_and_refuses_a_second() {
        let one = |args: &[&str]| one_positional("run", "one script or design", SCRIPT_ON_A_DESIGN, &strs(args)).map(|p| p.cloned());
        for (args, file) in [
            (&["part.json"][..], Some("part.json")),
            (&["--quiet", "part.json"][..], Some("part.json")),
            (&["part.json", "--in", "base.sc"][..], Some("part.json")),
            (&["--in", "base.sc", "part.json", "--out", "a.step", "--out", "b.stl"][..], Some("part.json")),
            (&["--param", "w=3 mm", "part.json", "--results"][..], Some("part.json")),
            (&["-", "--in", "base.sc"][..], Some("-")),
            (&["--in", "base.sc"][..], None),
        ] {
            assert_eq!(one(args).unwrap().as_deref(), file, "{args:?}");
        }
        for (args, says) in [
            (
                &["edit.json", "part.sc"][..],
                "run takes one script or design, and `part.sc` is a second one; to run a script on a design, give the design with --in",
            ),
            (&["--quiet", "a.json", "--in", "base.sc", "b.json"][..], "`b.json` is a second one"),
            (&["a.json", "-"][..], "`-` is a second one"),
            (&["part.json", "-o", "part.stl"][..], "run doesn't take -o"),
            // Before the file too: `-o` is not taken for the file, nor `part.stl` for a second one.
            (&["-o", "part.stl", "part.json"][..], "run doesn't take -o"),
            (&["--quiet", "-x"][..], "run doesn't take -x"),
        ] {
            let err = one(args).unwrap_err();
            assert!(err.contains(says), "{args:?}: {err}");
        }
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::is_cli_name;
    use std::ffi::OsStr;

    #[test]
    fn the_cli_answers_to_its_own_name() {
        assert!(is_cli_name(OsStr::new("solidcraft-cli")));
        assert!(is_cli_name(OsStr::new("/Applications/SolidCraft.app/Contents/MacOS/solidcraft-cli")));
        assert!(is_cli_name(OsStr::new("solidcraft-cli.exe")));
    }

    #[test]
    fn the_window_is_not_the_cli() {
        assert!(!is_cli_name(OsStr::new("solidcraft")));
        assert!(!is_cli_name(OsStr::new("SolidCraft")));
        assert!(!is_cli_name(OsStr::new("")));
    }

    #[test]
    fn script_may_undo_inspects_array_and_commands_wrapper() {
        use super::script_may_undo;
        use serde_json::json;

        let renames = json!([
            {"command": "body.rename", "params": {"body": "Box1", "name": "A"}},
            {"command": "body.rename", "params": {"body": "Box2", "name": "B"}},
        ]);
        assert!(!script_may_undo(&renames));
        assert!(!script_may_undo(&json!({"commands": renames})));

        let with_undo = json!([
            {"command": "body.rename", "params": {"body": "Box1", "name": "A"}},
            {"command": "edit.undo", "params": {}},
        ]);
        assert!(script_may_undo(&with_undo));
        assert!(script_may_undo(&json!({"commands": with_undo})));

        // Unsupported script forms fall back conservatively to keeping step evaluations.
        assert!(script_may_undo(&json!({"other": []})));
        assert!(script_may_undo(&json!("not-a-script")));
    }

    /// A kernel with a name and nothing else: every operation goes to solidcore.
    #[derive(Debug)]
    struct Named(&'static str);

    impl solidcraft_engine::kernel::api::HeldKernel for Named {
        fn backend(&self) -> solidcraft_engine::kernel::api::BackendId {
            solidcraft_engine::kernel::api::BackendId(self.0)
        }
    }

    /// scx is among the kernels to choose from, once, in a build with its feature, and in no
    /// other build.
    #[test]
    fn scx_is_offered_only_in_a_build_with_its_feature() {
        let scx = super::compiled_kernels().iter().filter(|k| k.backend().0 == "scx").count();
        assert_eq!(scx, usize::from(cfg!(feature = "kernel-scx")));
    }

    /// A kernel registered from outside the tree ([`super::register_kernel`]) joins the kernels
    /// the router can choose from, once. A name the router handles itself, an empty name, a
    /// second kernel of one name, and any kernel registered once the router has started are
    /// refused, naming why; none of them joins.
    #[test]
    fn registered_kernels_join_the_compiled_ones_until_the_router_starts() {
        use std::sync::Arc;

        use super::{compiled_kernels, kernels_to_install, register_kernel};
        let names = || compiled_kernels().iter().map(|k| k.backend().0).collect::<Vec<_>>();
        let before = names();
        assert!(register_kernel(Arc::new(Named("registered-test"))).is_ok());
        assert_eq!(names().iter().filter(|n| **n == "registered-test").count(), 1);
        let again = register_kernel(Arc::new(Named("registered-test"))).unwrap_err();
        assert!(again.contains("already has a kernel named registered-test"), "{again}");
        for reserved in ["solidcore", "loopback", "occt"] {
            let e = register_kernel(Arc::new(Named(reserved))).unwrap_err();
            assert!(e.contains("router handles itself"), "{reserved}: {e}");
        }
        for bad in ["", " padded "] {
            let e = register_kernel(Arc::new(Named(bad))).unwrap_err();
            assert!(e.contains("empty or has spaces"), "{bad:?}: {e}");
        }
        assert_eq!(names().len(), before.len() + 1);
        // The router takes the list: a kernel after that would never be asked.
        assert!(kernels_to_install().iter().any(|k| k.backend().0 == "registered-test"));
        let late = register_kernel(Arc::new(Named("late"))).unwrap_err();
        assert!(late.contains("after the kernel router started"), "{late}");
        assert!(!names().contains(&"late"));
    }
}

fn config_run(args: &[String]) -> Result<(), String> {
    let usage = || command_usage("config", &[]);
    let (id, params) = match args {
        [action, out] if action == "keygen" => ("config.keygen", serde_json::json!({"out": out})),
        [action, flag, key, document] if action == "sign" && flag == "--key" => {
            ("config.sign", serde_json::json!({"key": key, "document": document}))
        }
        [action, flag, public_key, document] if action == "verify" && flag == "--public-key" => {
            ("config.verify", serde_json::json!({"public_key": public_key, "document": document}))
        }
        _ => return Err(usage()),
    };
    let result = Session::default().execute(id, &params).map_err(|e| e.to_string())?;
    println!("{}", pretty(&result));
    Ok(())
}
