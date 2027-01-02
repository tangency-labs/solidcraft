//! What the chat's agent may do to the app. Every request its tools send (whatever the backend)
//! passes here before it runs: a short list of methods (run commands, read the design, move the
//! camera, render), with commands sorted into those that run at once, those that wait for the
//! user's Allow or Deny in the panel (anything that reads or writes files or replaces the design),
//! and those that never run for the agent (crash reports, which hold other designs and paths).
//! Plain data and rules, tested without a window.

use serde_json::Value;

/// Changes the agent may make in one turn (requests that run commands; reads don't count); 0 is
/// no limit, the default. The user can always press Stop.
pub const DEFAULT_TURN_LIMIT: u32 = 0;
/// What the limit field shows when the user turns the limit on.
pub const SEEDED_TURN_LIMIT: u32 = 24;
/// The default before the limit became optional; saved preferences still carry it, so it reads
/// as no limit.
pub const OLD_DEFAULT_TURN_LIMIT: u32 = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Runs now. `change`: it runs a command that may change the design (counted per turn).
    Run { change: bool },
    /// Waits for Allow or Deny; the text says what it would do.
    Ask(String),
    /// Never for the agent; the reason goes back to it.
    Refuse(String),
    /// Names no command: the engine's own error goes back to the agent, and nothing runs.
    Unknown(String),
}

/// What the agent can reach without the app. An agent program on this computer (ACP: Claude
/// Code, Codex and the like, driving the app over MCP) already reads and writes the user's files,
/// runs code and reaches the network itself, so the gate asks it nothing about files, plugins or
/// uploads: asking would protect nothing. It is asked only before undoing the user's own work
/// from before its turn, or throwing away a design's unsaved changes (`document.close` with
/// `discard`, or a command that puts another design in the tab, [`replaces_design`]), which no
/// file of its own brings back. A model behind an endpoint has no tools but
/// the app's: it is asked about every file, plugin run and upload, and about any text that reads
/// as a path, so a prompt in a design or a page can't reach the user's files through the app.
/// Unknown agents are taken to be endpoints. Malformed requests (parameters that are not named
/// fields, a batch without steps) are refused for every agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    /// The app's tools are its only way to files.
    #[default]
    AppOnly,
    /// It reads and writes files, runs code and reaches the network on this computer itself.
    OwnFiles,
}

/// Methods the bridged MCP server uses; nothing else (clicks, preferences, quitting, the chat
/// itself) is the agent's.
const METHODS: &[&str] = &[
    "engine.commands",
    "document.inspect",
    "document.selection",
    // Read only: the design's id and revision, which the agent's tools poll to see changes.
    "document.revision",
    // Read only: the same id and revision, then a line each time the design changes, so the
    // agent's tools need not poll (#29607).
    "control.subscribe",
    "engine.execute",
    "engine.batch",
    "ui.view",
    "ui.render",
    "ui.screenshot",
    "mcp.options",
];

/// Commands the window answers itself, with no engine entry (`control.rs`, `execute`).
const WINDOW_COMMANDS: &[&str] = &["view.pick"];

/// The registered id `id` names, as the engine resolves it ([`solidcraft_engine::find_command`]:
/// surrounding whitespace ignored, any case, ASCII only), or a command the window answers itself.
/// The gate decides on this id and never on the id as sent, so a request cannot reach a command
/// the gate took for another (`FILE.SAVE` is `file.save`); `None` names nothing that runs.
pub fn resolve(id: &str) -> Option<&'static str> {
    solidcraft_engine::find_command(id)
        .map(|spec| spec.id)
        .or_else(|| solidcraft_engine::normalize_command_id(id).and_then(|id| WINDOW_COMMANDS.iter().find(|w| **w == id).copied()))
}

/// A request's command id, as the control channel reads it: `command`, else `id`.
fn command_of(v: &Value) -> Option<&str> {
    v.get("command").or_else(|| v.get("id")).and_then(Value::as_str)
}

/// Rewrite the commands a request runs to their registered ids ([`resolve`]), in `command`, so
/// what runs after the gate is exactly what the gate decided on. Ids that name nothing are left
/// as they are; the gate refuses them.
pub fn canonicalize(method: &str, params: &mut Value) {
    fn one(step: &mut Value) {
        let Some(id) = command_of(step).and_then(resolve) else { return };
        if let Some(o) = step.as_object_mut() {
            o.remove("id");
            o.insert("command".into(), Value::String(id.into()));
        }
    }
    match method {
        "engine.execute" => one(params),
        "engine.batch" => {
            if let Some(steps) = params.get_mut("commands").and_then(Value::as_array_mut) {
                steps.iter_mut().take(10_000).for_each(one);
            }
        }
        _ => {}
    }
}

/// Whether a request runs a plugin's code anywhere in it: `plugin.run` in any spelling, alone or
/// as any step of a batch. Such a request always waits for the user, whatever the permission mode
/// or an "Always allow" says. (A plugin's own entry, `package.entry`, reaches the gate as
/// `plugin.run` once its package is known (`plugins::normalize_request`); before that it names
/// no command and is refused, so a batch can't inspect a package and run it unasked.)
pub fn runs_plugin(method: &str, params: &Value) -> bool {
    let is_run = |step: &Value| command_of(step).and_then(resolve) == Some("plugin.run");
    match method {
        "engine.execute" => is_run(params),
        "engine.batch" => params.get("commands").and_then(Value::as_array).is_some_and(|steps| steps.iter().take(10_000).any(is_run)),
        _ => false,
    }
}

/// The error for an id that names no command, as the engine words it.
fn unknown(id: &str) -> Verdict {
    let shown: String = id.chars().filter(|c| !c.is_control()).take(120).collect();
    Verdict::Unknown(solidcraft_engine::EngineError::UnknownCommand(shown).to_string())
}

/// Parameter names that hold a file or folder and nothing else.
const FILE_KEYS: &[&str] = &["file", "files", "dir", "folder", "out", "output", "overlay", "filename", "target_path", "output_path"];

/// What "Always allow" remembers for a real `assembly.propagate` (`dry_run` false): not the key
/// of the dry run, so an answer given for a dry run never covers a run that saves designs.
const PROPAGATE_WRITE_KEY: &str = "assembly.propagate (real run)";

/// Whether `assembly.propagate` with `params` saves designs: anything but a dry run (which is
/// the default). A `dry_run` of another type is not a dry run either (the engine refuses it).
fn propagate_writes(params: &Value) -> bool {
    !matches!(params.get("dry_run"), None | Some(Value::Null) | Some(Value::Bool(true)))
}

/// What "Always allow" remembers for `document.close` that throws away unsaved changes: not the
/// key of a plain close, so an answer given for closing a saved design never covers it.
const CLOSE_DISCARD_KEY: &str = "document.close (discard)";

/// Whether `document.close` with `params` may throw away unsaved changes: any `discard` but
/// none, null or false (one of another type is refused by the engine).
fn close_discards(params: &Value) -> bool {
    !matches!(params.get("discard"), None | Some(Value::Null) | Some(Value::Bool(false)))
}

/// Whether an export with `params` also reads a second file: `preset`, a slicer project whose print
/// settings it copies into the file it writes (`file.export_3mf`, `file.save_mesh`,
/// `file.send_to_slicer`). "Always allow" remembers it under a key of its own, so an answer given for
/// writing an export never covers reading another file into it (#36103 review). Those commands only:
/// another one does not read a `preset` it is given, and its question names what it does use.
fn reads_preset(id: &str, params: &Value) -> bool {
    matches!(id, "file.export_3mf" | "file.save_mesh" | "file.send_to_slicer") && params.get("preset").is_some_and(|preset| !preset.is_null())
}

/// The key "Always allow" remembers for the command `id` (registered) run with `params`.
fn approval_key(id: &str, params: &Value) -> String {
    if id == "assembly.propagate" && propagate_writes(params) {
        PROPAGATE_WRITE_KEY.into()
    } else if id == "document.close" && close_discards(params) {
        CLOSE_DISCARD_KEY.into()
    } else if reads_preset(id, params) {
        format!("{id} (reads a preset)")
    } else {
        id.into()
    }
}

/// Whether `id` (registered) puts another design in the place of the one in its tab, so that
/// unsaved changes there are lost. `doc.open`, `file.new` and `doc.recover` are none: over unsaved
/// changes the window gives them a tab of their own.
fn replaces_design(id: &str) -> bool {
    id == "file.revert_saved"
}

/// [`approval_key`] on a design that has unsaved changes (`unsaved`) or has none: replacing the
/// first has a key of its own, so "Always allow" for the second never covers it.
fn key_on(id: &str, params: &Value, unsaved: bool) -> String {
    if unsaved && replaces_design(id) { format!("{id} (discard)") } else { approval_key(id, params) }
}

/// Parameter names that are a file in some commands and geometry in others (`path`: a sweep's or
/// pattern's curve ids, an occurrence's ids; `source`: a feature or body; `root`: a folder, or a
/// butt weld's root). They name a file only
/// when the value reads like one, or the command is by its nature about files.
const AMBIGUOUS_KEYS: &[&str] = &["path", "paths", "source", "root"];

/// File extensions that make a bare word a file name.
const FILE_EXTENSIONS: &[&str] = &[
    "sc",
    "scprt",
    "scasm",
    "solidcraft",
    "json",
    "csv",
    "step",
    "stp",
    "stpz",
    "stepz",
    "gz",
    "stpx",
    "iges",
    "igs",
    "stl",
    "3mf",
    "obj",
    "dxf",
    "svg",
    "png",
    "jpg",
    "jpeg",
    "urdf",
    "sdf",
    "mjcf",
    "xml",
    "txt",
    "py",
    "toml",
    "scdwg",
    "scdwgt",
    "hdr",
    "exr",
    "tif",
    "tiff",
    "webp",
    "bmp",
    "pdf",
    "zip",
    "blend",
    "glb",
    "gltf",
    "ply",
];

/// Commands that read or write the file their `path` names although their id has no file verb.
const FILE_PATH_COMMANDS: &[&str] = &[
    "file.list",
    "assembly.bom",
    "assembly.propagate",
    "inspect.where_used",
    "motion.study",
    "inspect.compare_picture",
    "render.settings.capture_hdr",
    "render.hdr.inspect",
    "render.preflight",
];

/// Commands that only read (not counted as changes). Section Analysis changes only the view, but
/// each change is an undo step.
fn reads_only(id: &str) -> bool {
    // The engine finds a command ignoring case, so the plugin readers are matched the same way.
    id.eq_ignore_ascii_case("plugin.inspect")
        || id.eq_ignore_ascii_case("plugin.check")
        || (id.starts_with("inspect.") && !id.starts_with("inspect.section"))
        || id.starts_with("model.")
        || id.ends_with(".inspect")
        || id.ends_with(".list")
        || matches!(
            id,
            "edit.checkpoint"
                | "selection.get"
                | "render.status"
                | "render.backends"
                | "render.settings.get"
                | "file.slicers"
                | "file.apps"
                | "engine.describe"
                | "plugin.check"
                | "plugin.tools"
                | "doc.info"
                | "inspect.section.curves"
                | "drawing.dimension.compare"
                | "library.entry.status"
                | "library.entry.picks"
                | "mesh.check"
                | "motion.load_case"
                | "motion.motor_check"
                | "canvas.check_dimensions"
                | "scan.mesh_source"
                | "view.camera"
                | "tolerance.study.evaluate"
                | "tolerance.study.simulate"
        )
}

/// Commands that change the app and not the design, which no undo brings back: settings profiles,
/// saved panel and window layouts, the defaults of new windows and the toolbar's buttons.
/// `panel.action` presses a button of a panel's header, the Assistant's own New Chat among them.
/// Whole families are named, so a command added to one is refused until it is listed as reading.
/// So are the commands that set one of the user's preferences ([`sets_a_preference`]).
/// What only changes what the window shows (the grid, an open panel) is not here: the same
/// command puts it back, though the app starts the next time as the window was left. The test
/// `every_command_that_changes_the_app_is_refused_or_reviewed` holds those.
fn changes_the_app(id: &str) -> bool {
    let family = ["app.", "prefs.", "settings.", "layout.", "tab.layout.", "window."].iter().any(|f| id.starts_with(f));
    // An export reads the profile; one written to a file asks as any file does.
    let reads = matches!(id, "settings.profile.list" | "settings.profile.export" | "layout.get" | "tab.layout.list");
    (family && !reads) || matches!(id, "panel.action" | "ui.appBarReset" | "view.toolbar_reset_all") || sets_a_preference(id)
}

/// Commands named after the view, a click or a sketch that set a preference: the window writes
/// their value to a setting on a page of Preferences, for every design from then on.
fn sets_a_preference(id: &str) -> bool {
    matches!(
        id,
        "select.dimensions_on_click"
            | "sketch.auto_project"
            | "view.ambient_occlusion"
            | "view.angle_readout"
            | "view.graphics_preset"
            | "view.history_layout"
            | "view.isolate_others"
            | "view.layout"
            | "view.navigator"
            | "view.origin_axes_across_view"
            | "view.quick_measure"
            | "view.ribbon_tabs_only"
            | "view.scale_bar"
    )
}

/// Whether `view.ground_shadow` with `params` chooses the shadow's style, which is a preference
/// too. Showing or hiding the shadow (`on`, or the mode `off`) is not.
fn sets_the_shadow_style(id: &str, params: &Value) -> bool {
    id == "view.ground_shadow" && params.get("mode").is_some_and(|mode| mode.as_str() != Some("off"))
}

/// Commands that read or write a file by their nature: any string they are given in a path
/// parameter is a file, whatever it looks like.
fn is_file_verb(id: &str) -> bool {
    // Ignoring case, as the engine finds the command: `PLUGIN.CHECK` reads the package too.
    if id.eq_ignore_ascii_case("plugin.inspect") || id.eq_ignore_ascii_case("plugin.check") {
        return true;
    }
    FILE_PATH_COMMANDS.contains(&id)
        || id.starts_with("library.")
        || ["export", "import", "save", "open", "insert", "load", "write", "recover"].iter().any(|v| id.contains(v))
}

/// Whether `s` reads like a file or folder name: a path separator, `~`, a leading dot, or a known
/// extension. Curve ids (`c1`), edge names (`edge-3`) and the like do not.
fn looks_like_file(s: &str) -> bool {
    if s.is_empty() || s.len() > 4096 {
        return false;
    }
    if s.contains('/') || s.contains('\\') || s.starts_with('~') || s.starts_with('.') {
        return true;
    }
    s.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && FILE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// Whether `s`, under a key that is not about files or inside a list, still reads as a file or
/// folder (asked for an agent whose only way to files is the app, [`Reach::AppOnly`]): absolute (`/`, `\\`, `C:\\`), in the home folder (`~/`), relative from here (`./`,
/// `../`), or a name with a file extension. A `/` inside is not enough there (`w/2` is an
/// expression), nor a leading `~` (`~ 10 mm` is a note).
fn reads_as_path(s: &str) -> bool {
    if s.is_empty() || s.len() > 4096 {
        return false;
    }
    let drive = matches!(s.as_bytes(), [d, b':', b'/' | b'\\', ..] if d.is_ascii_alphabetic());
    let anchored = ["/", "\\", "~/", "~\\", "./", ".\\", "../", "..\\"].iter().any(|p| s.starts_with(p)) || s == "~";
    drive
        || anchored
        || s.rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.trim().is_empty() && !ext.is_empty() && FILE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// Deepest nesting of parameters the gate reads; anything deeper is taken to name a file.
const MAX_PARAM_DEPTH: usize = 32;
/// Most values the gate reads in one request's parameters; past that it takes them to name a file.
const MAX_PARAM_VALUES: usize = 100_000;

/// The files or folders a request's parameters name (at most three, for the question and the
/// decision), at any depth: a file key's value, an ambiguous key's value that reads like a file
/// (any value, for a command that is about files by its nature), in nested objects and arrays as
/// well. Parameters too deep or too large to read through count as naming a file. `id`: the
/// command (empty for methods that are not commands).
fn names_a_file(id: &str, params: &Value) -> Option<String> {
    struct Walk {
        by_nature: bool,
        names: Vec<String>,
        seen: usize,
        too_big: bool,
    }
    impl Walk {
        fn full(&self) -> bool {
            self.names.len() >= 3 || self.too_big
        }
        fn step(&mut self, v: &Value, depth: usize) -> bool {
            // Numbers, true or false and null name no file: a long list of coordinates (a scan's
            // points) is not too large to check.
            if !(v.is_string() || v.is_object() || v.is_array()) {
                return false;
            }
            self.seen += 1;
            if depth > MAX_PARAM_DEPTH || self.seen > MAX_PARAM_VALUES {
                self.too_big = true;
            }
            !self.full()
        }
        /// A value that holds a file: its strings (`any`: every non-empty one, else those that
        /// read like a file), at any depth.
        fn file_value(&mut self, v: &Value, any: bool, depth: usize) {
            if !self.step(v, depth) {
                return;
            }
            match v {
                Value::String(s) if (any && !s.is_empty()) || looks_like_file(s) => self.names.push(s.chars().take(200).collect()),
                Value::Array(a) => a.iter().for_each(|x| self.file_value(x, any, depth + 1)),
                Value::Object(_) => self.any_value(v, depth + 1),
                _ => {}
            }
        }
        /// Any other value: the file keys of the objects in it, and any text in it that reads as
        /// a path ([`reads_as_path`]: a key the gate does not list, or a nested struct the engine
        /// reads from a list of its fields in order), at any depth.
        fn any_value(&mut self, v: &Value, depth: usize) {
            if !self.step(v, depth) {
                return;
            }
            match v {
                Value::String(s) if reads_as_path(s) => self.names.push(s.chars().take(200).collect()),
                Value::Object(o) => {
                    for k in FILE_KEYS {
                        if let Some(x) = o.get(*k) {
                            self.file_value(x, true, depth + 1);
                        }
                    }
                    for k in AMBIGUOUS_KEYS {
                        if let Some(x) = o.get(*k) {
                            self.file_value(x, self.by_nature, depth + 1);
                        }
                    }
                    for (k, x) in o {
                        if !FILE_KEYS.contains(&k.as_str()) && !AMBIGUOUS_KEYS.contains(&k.as_str()) {
                            self.any_value(x, depth + 1);
                        }
                    }
                }
                Value::Array(a) => a.iter().for_each(|x| self.any_value(x, depth + 1)),
                _ => {}
            }
        }
    }
    let mut walk = Walk { by_nature: is_file_verb(id), names: Vec::new(), seen: 0, too_big: false };
    walk.any_value(params, 0);
    if walk.too_big {
        return Some("(parameters too large to check)".into());
    }
    (!walk.names.is_empty()).then(|| walk.names.join(", "))
}

/// What a request's or a command's parameters are when they are not named fields, or `None`
/// when they are (an object, or none at all). The engine also reads a list as a command's fields
/// in their declared order, and a bare value can reach a command too; the gate reads files by
/// field name, so any other shape is refused before it runs, for every command.
fn not_named_fields(params: &Value) -> Option<&'static str> {
    match params {
        Value::Object(_) | Value::Null => None,
        Value::Array(_) => Some("a list"),
        Value::String(_) => Some("text"),
        Value::Number(_) => Some("a number"),
        Value::Bool(_) => Some("true or false"),
    }
}

fn refuse_shape(what: &str, kind: &str) -> Verdict {
    let what: String = what.chars().filter(|c| !c.is_control()).take(120).collect();
    Verdict::Refuse(format!("`{what}`: parameters must be an object of named fields, not {kind}"))
}

/// One command as the agent would run it. `undo_left`: steps this turn may still undo without
/// reaching changes made before it.
pub fn command(id: &str, params: &Value, undo_left: usize) -> Verdict {
    command_as(id, params, undo_left, Reach::AppOnly)
}

/// [`command`] for an agent that reaches files as `reach` says.
pub fn command_as(id: &str, params: &Value, undo_left: usize, reach: Reach) -> Verdict {
    command_on(id, params, undo_left, reach, false)
}

/// [`command_as`] on a design that has unsaved changes (`unsaved`) or has none.
fn command_on(id: &str, params: &Value, undo_left: usize, reach: Reach, unsaved: bool) -> Verdict {
    // Every rule below compares registered ids: decide on the command the engine will run.
    let Some(id) = resolve(id) else { return unknown(id) };
    if id.starts_with("diagnostics.") || id.contains("crash") {
        return Verdict::Refuse(format!("`{id}` is not available in the agent chat: crash reports stay with the user"));
    }
    if changes_the_app(id) || sets_the_shadow_style(id, params) {
        return Verdict::Refuse(format!(
            "`{id}` is not available in the agent chat: the app's settings, saved layouts and buttons stay with the user"
        ));
    }
    // Files are found by field name: parameters sent any other way (a list, which the engine
    // reads as the fields in order, or a bare value) never run unchecked.
    if let Some(kind) = not_named_fields(params) {
        return refuse_shape(id, kind);
    }
    // Undo past this turn's first change takes back the user's own work.
    if id == "edit.undo" && undo_left == 0 {
        return Verdict::Ask(format!("{id} (a step from before this message)"));
    }
    // So does closing a design and throwing away its unsaved changes, whoever the agent is.
    if id == "document.close" && close_discards(params) {
        return Verdict::Ask(format!("{id}: close the design and throw away its unsaved changes"));
    }
    // And so does putting another design in its tab. The question still names a file it is given.
    if unsaved && replaces_design(id) {
        let what = names_a_file(id, params).map_or_else(|| id.to_string(), |file| format!("{id}: {file}"));
        return Verdict::Ask(tr!("ui.agent_chat_replace_unsaved", command = &what));
    }
    // An agent program has the machine already: files, plugins and uploads are no question.
    if reach == Reach::OwnFiles {
        return Verdict::Run { change: !reads_only(id) };
    }
    // External executable code always needs a user decision; the digest is not consent by itself.
    if id == "plugin.run" {
        let shown =
            |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default().chars().filter(|c| !c.is_control()).take(200).collect::<String>();
        let path = shown("path");
        let entry = shown("entry");
        return Verdict::Ask(tr!("ui.plugin_run_consent", entry = &entry, path = &path));
    }
    // Files, and commands that replace, reload, or close the active design.
    // A library write changes files though it names none (only an id).
    let file_command = id.starts_with("file.")
        || id.starts_with("doc.")
        || matches!(id, "render.export" | "render.start" | "document.close")
        || matches!(id, "weld.library.set" | "weld.library.delete" | "weld.library.import")
        || crate::library_places::writes(id);
    let with_slicer = |question: String| with_program(id, params, question);
    // The model leaves the machine: the user is asked, whatever the agent says about consent.
    if id == "file.open_in_easyprint" {
        return Verdict::Ask(format!("{id}, upload the model to Printables' servers (EasyPrint)"));
    }
    // A library write says which library and entry it changes, as a file command names its file.
    if let Some(what) = crate::library_places::write_names(id, params) {
        return Verdict::Ask(format!("{id}: {what}"));
    }
    // A real propagation saves every design above `path` under `root`: always a question, whatever
    // the paths look like (a relative `root` is still a folder on disk). A dry run writes nothing
    // and goes the way of any command that names a folder (`root` is one of the file keys).
    if id == "assembly.propagate" && propagate_writes(params) {
        let shown =
            |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default().chars().filter(|c| !c.is_control()).take(200).collect::<String>();
        return Verdict::Ask(format!("{id}: update and save the designs under {} that link {}", shown("root"), shown("path")));
    }
    // An export into a slicer project reads one file and writes another: the question says which, each
    // name whole. Two files in one deep folder differ only at the end of their names, so a name cut
    // short would not say which of them is meant, and one that can't be shown whole is refused.
    if reads_preset(id, params) {
        return unshown_preset_file(id, params).map_or_else(|| Verdict::Ask(preset_question(id, params)), Verdict::Refuse);
    }
    if id == "inspect.parameter_variants"
        && let Some(export) = params.get("export").filter(|v| !v.is_null())
    {
        let files = names_a_file("file.export", export).unwrap_or_else(|| "export the selected variant".into());
        return Verdict::Ask(format!("{id}: {files}"));
    }
    if let Some(p) = names_a_file(id, params) {
        return Verdict::Ask(with_slicer(format!("{id}: {p}")));
    }
    if file_command && !reads_only(id) {
        return Verdict::Ask(with_slicer(id.to_string()));
    }
    Verdict::Run { change: !reads_only(id) }
}

/// `question` about the command `id`, saying which program a send to a slicer or an app would start.
/// An app is named by its `target`: the user added it, and the question says which one starts.
fn with_program(id: &str, params: &Value, question: String) -> String {
    let program = if id.ends_with("send_to_app") {
        params.get("target")
    } else if id.ends_with("save_mesh") || id.ends_with("send_to_slicer") {
        params.get("slicer")
    } else {
        None
    };
    match program.and_then(Value::as_str) {
        // An app: the command it would start, as its template says, so the user can see what runs.
        Some(program) if id.ends_with("send_to_app") => match solidcraft_engine::apps::describe(program) {
            Some(command) => format!(
                "{question}, send to {} (starts: {})",
                program.chars().take(200).collect::<String>(),
                command.chars().take(400).collect::<String>()
            ),
            None => format!("{question}, send to {}", program.chars().take(200).collect::<String>()),
        },
        Some(program) => format!("{question}, send to {}", program.chars().take(200).collect::<String>()),
        None => question,
    }
}

/// The parameter that says where the command `id`, given a preset ([`reads_preset`]), writes: the file,
/// or the folder a sent file is kept in.
fn written_key(id: &str) -> &'static str {
    if id == "file.send_to_slicer" { "copy_to" } else { "path" }
}

/// Why the user can't be asked about the command `id`, given a preset ([`reads_preset`]): the name of
/// one of its two files can't be shown whole.
fn unshown_preset_file(id: &str, params: &Value) -> Option<String> {
    let whole = |name: &str| !name.chars().any(char::is_control) && name.chars().count() <= LONGEST_SHOWN_PATH;
    let key = [written_key(id), "preset"].into_iter().find(|key| !params.get(key).and_then(Value::as_str).is_none_or(whole))?;
    Some(format!(
        "{id}: `{key}` can't be shown whole to the user who is asked: it has a control character or is longer than {LONGEST_SHOWN_PATH} characters. Use another name or a shorter folder"
    ))
}

/// [`unshown_preset_file`] for a request, also in a step of a batch. An agent program exports without
/// a question, so [`request_on`] lets it use any name; where the user approves its changes by hand,
/// a question is asked after all, and this says that it can't be (#36103 review).
pub fn unshown_preset(method: &str, params: &Value) -> Option<String> {
    let of = |step: &Value| {
        let (id, params) = (resolve(command_of(step)?)?, step.get("params")?);
        reads_preset(id, params).then(|| unshown_preset_file(id, params))?
    };
    match method {
        "engine.execute" => of(params),
        "engine.batch" => params.get("commands")?.as_array()?.iter().find_map(of),
        _ => None,
    }
}

/// What the command `id`, given a preset ([`reads_preset`]), does with its two files, for the user
/// who is asked: the file it writes (or the folder a sent one is kept in; without `copy_to` it goes to
/// the slicer folder, which needs no naming) and the one it reads the print settings from. A question with a
/// name that can't be shown as it is does not reach the user ([`unshown_preset`]); it has its control
/// characters replaced, and of a longer one the end, which tells files apart. The slicer a send starts
/// is named after them, whoever asks: the gate, or the user's approval of each change (#36103 review).
fn preset_question(id: &str, params: &Value) -> String {
    let shown = |key: &str| {
        let name = params.get(key).and_then(Value::as_str).unwrap_or("?");
        let before = name.chars().count().saturating_sub(LONGEST_SHOWN_PATH);
        let end = name.chars().skip(before).map(|c| if c.is_control() { char::REPLACEMENT_CHARACTER } else { c });
        (before > 0).then_some('\u{2026}').into_iter().chain(end).collect::<String>()
    };
    let written = written_key(id);
    let question = if id == "file.send_to_slicer" && params.get(written).is_none_or(Value::is_null) {
        tr!("ui.agent_chat_preset_send_question", command = id, preset = &shown("preset"))
    } else {
        tr!("ui.agent_chat_preset_question", command = id, path = &shown(written), preset = &shown("preset"))
    };
    with_program(id, params, question)
}

/// The longest path a question shows whole, in characters: several times what Windows takes without
/// its long paths (260), and still a text a card can hold.
const LONGEST_SHOWN_PATH: usize = 1024;

/// How many of a batch's asking steps the question names ([`batch_question`]).
const SHOWN_STEPS: usize = 6;

/// The question a batch asks, from what each of its steps would ask, in their order, and whether the
/// step reads a second file ([`reads_preset`]). One answer lets the whole batch run, so after the
/// first [`SHOWN_STEPS`] every step that reads a file is still named, and the rest are counted
/// (#36103 review).
fn batch_question(asks: &[(String, bool)]) -> String {
    let shown: Vec<&str> = asks.iter().enumerate().filter(|(i, (_, reads))| *i < SHOWN_STEPS || *reads).map(|(_, (ask, _))| ask.as_str()).collect();
    let more = asks.len() - shown.len();
    let shown = shown.join("; ");
    format!("batch: {}", if more == 0 { shown } else { tr!("ui.agent_chat_batch_more", steps = &shown, count = &more.to_string()) })
}

/// One request from the agent's tools: `method` and its `params` as the control channel has them.
pub fn request(method: &str, params: &Value, undo_left: usize) -> Verdict {
    request_as(method, params, undo_left, Reach::AppOnly)
}

/// [`request`] for an agent that reaches files as `reach` says.
pub fn request_as(method: &str, params: &Value, undo_left: usize, reach: Reach) -> Verdict {
    request_on(method, params, undo_left, reach, false)
}

/// [`request_as`] on a design that has unsaved changes (`unsaved`) or has none.
pub fn request_on(method: &str, params: &Value, undo_left: usize, reach: Reach, unsaved: bool) -> Verdict {
    // A method's params are read as named fields too (a list fills them in order): any other
    // shape would get past every check below that reads a field by name.
    if let Some(kind) = not_named_fields(params) {
        return refuse_shape(method, kind);
    }
    if !METHODS.contains(&method) && !(method == "ui.help" && params.get("item").is_none_or(Value::is_null)) {
        return Verdict::Refuse(format!("`{method}` is not available in the agent chat"));
    }
    match method {
        "engine.execute" => {
            let id = command_of(params).unwrap_or("");
            command_on(id, params.get("params").unwrap_or(&Value::Null), undo_left, reach, unsaved)
        }
        "engine.batch" => {
            let Some(steps) = params.get("commands").and_then(Value::as_array) else {
                return Verdict::Refuse("`engine.batch`: `commands` must be a list of steps".into());
            };
            let mut asks = Vec::new();
            let mut change = false;
            // A batch can undo as many steps as it has: count down as it goes.
            let mut undo_left = undo_left;
            for s in steps.iter().take(10_000) {
                let id = command_of(s).unwrap_or("");
                match command_on(id, s.get("params").unwrap_or(&Value::Null), undo_left, reach, unsaved) {
                    Verdict::Refuse(e) => return Verdict::Refuse(e),
                    Verdict::Unknown(e) => return Verdict::Unknown(e),
                    Verdict::Ask(a) => asks.push((a, reads_preset(resolve(id).unwrap_or(id), s.get("params").unwrap_or(&Value::Null)))),
                    Verdict::Run { change: c } => {
                        change |= c;
                        if resolve(id) == Some("edit.undo") {
                            undo_left = undo_left.saturating_sub(1);
                        } else if c {
                            undo_left += 1;
                        }
                    }
                }
            }
            if asks.is_empty() { Verdict::Run { change } } else { Verdict::Ask(batch_question(&asks)) }
        }
        // A picture saved to a file names it.
        // The folders the request may use (`allow_paths`, `design_folders`) are the chat's own
        // limits, added to every request, not files the picture is written to.
        "ui.screenshot" | "ui.render" if reach == Reach::OwnFiles => Verdict::Run { change: false },
        "ui.screenshot" | "ui.render" => match names_a_file("ui.render.export", &without_limits(params)) {
            Some(_) if is_scratch(params) => Verdict::Run { change: false },
            Some(p) => Verdict::Ask(format!("{method}: {p}")),
            None => Verdict::Run { change: false },
        },
        _ => Verdict::Run { change: false },
    }
}

/// A request's params without the folders it is limited to ([`REQUEST_LIMITS`]).
fn without_limits(params: &Value) -> Value {
    let mut p = params.clone();
    if let Some(o) = p.as_object_mut() {
        for k in REQUEST_LIMITS {
            o.remove(*k);
        }
    }
    p
}

/// Whether a request is `edit.checkpoint` alone.
pub fn takes_checkpoint(method: &str, params: &Value) -> bool {
    method == "engine.execute" && command_of(params).and_then(resolve) == Some("edit.checkpoint")
}

/// The checkpoint a request takes the design back to, or forgets, when that is all it does: how a
/// stopped script or batch undoes its steps.
pub fn goes_back(method: &str, params: &Value) -> Option<u64> {
    if method != "engine.execute" || command_of(params).and_then(resolve) != Some("edit.restore_checkpoint") {
        return None;
    }
    let p = params.get("params")?.as_object()?;
    p.keys().all(|k| matches!(k.as_str(), "checkpoint" | "forget" | "expected_revision")).then(|| p.get("checkpoint")?.as_u64())?
}

/// Keys of a request (not of a command's params) that limit the folders it may use.
const REQUEST_LIMITS: &[&str] = &["allow_paths", "design_folders", "allow_open_design"];

/// What "Always allow" remembers for a request: the command it runs (`batch` for a batch).
pub fn tool_key(method: &str, params: &Value) -> String {
    match method {
        "engine.execute" => {
            let id = command_of(params).unwrap_or("");
            resolve(id).map_or_else(|| id.chars().take(120).collect(), |id| approval_key(id, params.get("params").unwrap_or(&Value::Null)))
        }
        "engine.batch" => "batch".into(),
        m => m.into(),
    }
}

/// What "Always allow" must cover for a request the gate asks about: each command in a batch that
/// asks (by its registered id), or the request's [`tool_key`]. An answer given for one batch never
/// covers another batch's file, design, upload or slicer steps.
pub fn asking_keys(method: &str, params: &Value, undo_left: usize) -> Vec<String> {
    asking_keys_as(method, params, undo_left, Reach::AppOnly)
}

/// [`asking_keys`] for an agent that reaches files as `reach` says.
pub fn asking_keys_as(method: &str, params: &Value, undo_left: usize, reach: Reach) -> Vec<String> {
    asking_keys_on(method, params, undo_left, reach, false)
}

/// [`asking_keys_as`] on a design that has unsaved changes (`unsaved`) or has none.
pub fn asking_keys_on(method: &str, params: &Value, undo_left: usize, reach: Reach, unsaved: bool) -> Vec<String> {
    if method == "engine.execute"
        && let Some(id) = command_of(params).and_then(resolve)
    {
        return vec![key_on(id, params.get("params").unwrap_or(&Value::Null), unsaved)];
    }
    if method != "engine.batch" {
        return vec![tool_key(method, params)];
    }
    let steps = params.get("commands").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let mut keys: Vec<String> = Vec::new();
    let mut undo_left = undo_left;
    for s in steps.iter().take(10_000) {
        let id = command_of(s).unwrap_or("");
        match command_on(id, s.get("params").unwrap_or(&Value::Null), undo_left, reach, unsaved) {
            Verdict::Ask(_) => {
                let params = s.get("params").unwrap_or(&Value::Null);
                let key = resolve(id).map_or_else(|| id.chars().take(120).collect(), |id| key_on(id, params, unsaved));
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            Verdict::Run { change } => {
                if resolve(id) == Some("edit.undo") {
                    undo_left = undo_left.saturating_sub(1);
                } else if change {
                    undo_left += 1;
                }
            }
            Verdict::Refuse(_) | Verdict::Unknown(_) => {}
        }
    }
    if keys.is_empty() { vec![tool_key(method, params)] } else { keys }
}

/// A request as an approval card says it: the command, or a batch's commands.
///
/// An export that reads a preset names both its files here too ([`preset_question`]), alone and as
/// a step of a batch: the user who approves each change by hand is asked with these words
/// (#36103 review).
pub fn describe(method: &str, params: &Value) -> String {
    let with_preset = |step: &Value| {
        let (id, params) = (resolve(command_of(step)?)?, step.get("params")?);
        reads_preset(id, params).then(|| preset_question(id, params))
    };
    match method {
        "engine.execute" => with_preset(params).unwrap_or_else(|| tool_key(method, params)),
        "engine.batch" => {
            let steps = params.get("commands").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
            if steps.iter().any(|step| with_preset(step).is_some()) {
                let named = |step: &Value| {
                    let id = command_of(step).unwrap_or("?");
                    with_preset(step).map_or_else(|| (resolve(id).unwrap_or(id).to_string(), false), |question| (question, true))
                };
                return batch_question(&steps.iter().map(named).collect::<Vec<_>>());
            }
            let ids: Vec<&str> = steps.iter().filter_map(command_of).map(|id| resolve(id).unwrap_or(id)).take(6).collect();
            let more = if steps.len() > ids.len() { format!(" (+{})", steps.len() - ids.len()) } else { String::new() };
            format!("batch: {}{more}", ids.join(", "))
        }
        _ => tool_key(method, params),
    }
}

/// `question`, which a request asks ([`request_on`]), for a user who approves each change by hand: a
/// batch's names only the steps that ask it, and the answer lets the others run too, so those that
/// change the design are named after them (#36103 review). `reach` and `unsaved` as it was asked.
pub fn by_hand(question: String, method: &str, params: &Value, reach: Reach, unsaved: bool) -> String {
    if method != "engine.batch" {
        return question;
    }
    let steps = params.get("commands").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let nothing = Value::Null;
    // Whether a step asks does not hang on the undo steps left, except for an undo, which is named.
    let change = |step: &Value| {
        let (id, params) = (command_of(step)?, step.get("params").unwrap_or(&nothing));
        let quiet = matches!(command_on(id, params, usize::MAX, reach, unsaved), Verdict::Run { change: true });
        let id = resolve(id)?;
        let reads = reads_preset(id, params);
        quiet.then(|| (if reads { preset_question(id, params) } else { id.to_string() }, reads))
    };
    let changes: Vec<(String, bool)> = steps.iter().filter_map(change).collect();
    if changes.is_empty() {
        return question;
    }
    // As in [`batch_question`]: a step that reads a file is named wherever it is.
    let named: Vec<&str> =
        changes.iter().enumerate().filter(|(i, (_, reads))| *i < SHOWN_STEPS || *reads).map(|(_, (change, _))| change.as_str()).collect();
    let more = changes.len() - named.len();
    let rest = if more == 0 { String::new() } else { format!(" (+{more})") };
    tr!("ui.agent_chat_batch_changes", question = &question, changes = &format!("{}{rest}", named.join(", ")))
}

/// The MCP server saves the pictures it hands back in its own scratch folder, inside its
/// `allow_paths`; those need no question.
fn is_scratch(params: &Value) -> bool {
    let Some(path) = params.get("path").and_then(Value::as_str) else { return false };
    let path = std::path::Path::new(path);
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return false;
    }
    let ok = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png"));
    ok && params.get("allow_paths").and_then(Value::as_array).is_some_and(|roots| {
        roots
            .iter()
            .filter_map(Value::as_str)
            .map(std::path::Path::new)
            .any(|r| r.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("solidcraft-mcp-")) && path.starts_with(r))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn exec(id: &str, params: Value) -> Verdict {
        solidcraft_engine_app::install();
        request("engine.execute", &json!({"command": id, "params": params}), 5)
    }

    #[test]
    fn modelling_runs_and_counts_reads_dont() {
        assert_eq!(exec("solid.box", json!({"x": 10})), Verdict::Run { change: true });
        assert_eq!(exec("sketch.inspect", json!({"sketch": 1})), Verdict::Run { change: false });
        assert_eq!(exec("inspect.measure", json!({})), Verdict::Run { change: false });
        assert_eq!(exec("selection.get", json!({})), Verdict::Run { change: false });
        assert_eq!(request("document.inspect", &json!({}), 0), Verdict::Run { change: false });
        assert_eq!(request("document.revision", &json!({}), 0), Verdict::Run { change: false });
        assert_eq!(exec("engine.describe", json!({"command": "solid.box"})), Verdict::Run { change: false });
        assert_eq!(exec("doc.info", json!({})), Verdict::Run { change: false });
    }

    #[test]
    fn files_and_replacing_the_design_ask_first() {
        assert!(matches!(exec("file.save", json!({"path": "/tmp/a.solidcraft"})), Verdict::Ask(a) if a.contains("/tmp/a.solidcraft")));
        assert!(matches!(exec("file.new", json!({})), Verdict::Ask(_)));
        assert!(matches!(exec("doc.open", json!({"path": "x.step"})), Verdict::Ask(_)));
        assert!(matches!(exec("file.export", json!({"path": "x.stl"})), Verdict::Ask(_)));
        assert!(matches!(exec("document.close", json!({})), Verdict::Ask(a) if a == "document.close"));
        assert!(matches!(exec("document.close", json!({"document_id": "abc"})), Verdict::Ask(a) if a == "document.close"));
        assert_eq!(tool_key("engine.execute", &json!({"command": "document.close", "params": {}})), "document.close");
        let close_batch = json!({"commands": [{"command": "solid.box", "params": {}}, {"command": "document.close", "params": {}}]});
        assert!(matches!(request("engine.batch", &close_batch, 0), Verdict::Ask(a) if a.contains("document.close")));
        assert!(matches!(
            exec("inspect.parameter_variants", json!({"export": {"variant": "Wide", "paths": ["wide.stl", "wide.3mf"]}})),
            Verdict::Ask(a) if a.contains("wide.stl") && a.contains("wide.3mf")
        ));
        assert_eq!(exec("inspect.parameter_variants", json!({"variants": []})), Verdict::Run { change: false });
        // Any command given a file, whatever its area.
        assert!(matches!(exec("sketch.create", json!({"file": "a.dxf"})), Verdict::Ask(_)));
        let batch = json!({"commands": [{"command": "solid.box", "params": {}}, {"command": "file.save", "params": {"path": "/etc/x"}}]});
        assert!(matches!(request("engine.batch", &batch, 0), Verdict::Ask(a) if a.contains("/etc/x")));
    }

    /// Saving a mesh or opening it in a slicer asks, and the question names the slicer.
    #[test]
    fn starting_a_slicer_asks_and_names_it() {
        assert!(
            matches!(exec("file.save_mesh", json!({"path": "a.stl", "slicer": "orca"})), Verdict::Ask(a) if a.contains("a.stl") && a.contains("send to orca"))
        );
        assert!(
            matches!(exec("file.send_to_slicer", json!({"slicer": "prusa", "bodies": ["Part"]})), Verdict::Ask(a) if a.ends_with("send to prusa"))
        );
        assert!(
            matches!(exec("file.open_in_easyprint", json!({"bodies": ["Part"], "consent": true})), Verdict::Ask(a) if a.contains("upload the model"))
        );
        assert!(matches!(exec("file.send_to_slicer", json!({})), Verdict::Ask(_)));
        // An app the user added is named in the question, and listing the apps asks nothing.
        assert!(matches!(exec("file.send_to_app", json!({"target": "Viewer", "format": "sc"})), Verdict::Ask(a) if a.ends_with("send to Viewer")));
        assert!(matches!(exec("file.send_to_app", json!({})), Verdict::Ask(_)));
        // With the app known, the question shows the command it would start.
        let known = solidcraft_engine::apps::AppTarget {
            id: "gatetest".into(),
            name: "Gate Test".into(),
            program: "/opt/gatetest".into(),
            args: vec!["--title={name}".into(), "{file}".into()],
            ..Default::default()
        };
        // The app list is process-wide and every command run sets it, so another test may reset it
        // between the two lines: try again until the question is seen with it set.
        let asked = (0..500).any(|_| {
            solidcraft_engine::apps::set_targets(std::slice::from_ref(&known));
            matches!(exec("file.send_to_app", json!({"target": "gatetest"})), Verdict::Ask(a) if a.contains("starts: /opt/gatetest --title={name} {file}"))
        });
        solidcraft_engine::apps::set_targets(&[]);
        assert!(asked, "the question shows the command the app would start");
        assert!(runs(&exec("file.apps", json!({}))));
    }

    /// `path`, `source` and friends are also geometry (curve ids, edges, occurrence ids): those
    /// are not files and must not stop a sweep or a pattern with a question.
    #[test]
    fn geometry_named_path_is_not_a_file() {
        assert_eq!(exec("solid.sweep", json!({"profile": "S1", "path_sketch": "S2", "path": ["c1", "c2"]})), Verdict::Run { change: true });
        assert_eq!(
            exec("solid.pattern.path", json!({"features": ["F1"], "path_sketch": "S2", "path": ["c1"], "count": 4})),
            Verdict::Run { change: true }
        );
        assert_eq!(exec("construct.plane.along_path", json!({"path": "edge-3", "t": 0.5})), Verdict::Run { change: true });
        assert_eq!(exec("component.move_bodies", json!({"component": 2, "path": [4, 7], "translate": [1, 0, 0]})), Verdict::Run { change: true });
        assert_eq!(exec("occurrence.move", json!({"occurrence": 3, "path": [1, 2]})), Verdict::Run { change: true });
        let batch = json!({"commands": [
            {"command": "solid.box", "params": {}},
            {"command": "solid.sweep", "params": {"path": ["c1", "c2"], "path_sketch": "S"}},
        ]});
        assert_eq!(request("engine.batch", &batch, 0), Verdict::Run { change: true });
    }

    /// What does name a file still asks, with or without a separator or an extension, and in
    /// the commands that export, import or save by their nature.
    #[test]
    fn real_file_names_still_ask() {
        for (id, p) in [
            ("sketch.export_dxf", json!({"path": "/tmp/s.dxf"})),
            ("sketch.export_dxf", json!({"path": "s"})),
            ("parameters.export", json!({"path": "params"})),
            ("parameters.import", json!({"path": "p.csv"})),
            ("motion.export", json!({"study": "a", "path": "out.csv"})),
            ("canvas.insert", json!({"file": "pic"})),
            ("library.apply", json!({"path": "lib"})),
            ("solid.box", json!({"filename": "x"})),
            ("solid.box", json!({"path": "../x.step"})),
            ("solid.box", json!({"paths": ["a/b.step"]})),
            ("solid.box", json!({"dir": "out"})),
            ("motion.simulate", json!({"duration": 1, "output_path": "run.json"})),
        ] {
            assert!(matches!(exec(id, p.clone()), Verdict::Ask(_)), "{id} {p}");
        }
        // A simulation that writes no file runs without a question.
        for p in [json!({"duration": 1}), json!({"duration": 1, "output_path": null})] {
            assert!(!matches!(exec("motion.simulate", p.clone()), Verdict::Ask(_)), "{p}");
        }
    }

    /// Params sent as anything but named fields never run: the engine reads a list as a
    /// command's fields in order, so `library.export` with `[path, id, …]` would write the file
    /// with no question in the default mode. Every shape, alone and as a batch step, for file
    /// commands and modelling ones alike.
    #[test]
    fn params_that_are_not_named_fields_are_refused() {
        let file = "/home/u/Documents/victim.json";
        let shapes = [json!([file, "lib", "Lib", {"license": "X"}, true]), json!([]), json!(file), json!(3), json!(true)];
        for p in &shapes {
            for id in ["library.export", "file.save", "solid.box", "inspect.measure", "sketch.export_dxf", "FILE.SAVE"] {
                assert!(matches!(exec(id, p.clone()), Verdict::Refuse(e) if e.contains("parameters must be an object")), "{id} {p}");
                let batch = json!({"commands": [{"command": "solid.box", "params": {}}, {"command": id, "params": p}]});
                assert!(matches!(request("engine.batch", &batch, 0), Verdict::Refuse(_)), "batch {id} {p}");
            }
        }
        // The object form of the same call asks and names the file; no params at all still run.
        let object = json!({"path": file, "id": "lib", "name": "Lib", "provenance": {"license": "X"}, "overwrite": true});
        assert!(matches!(exec("library.export", object), Verdict::Ask(a) if a.contains(file)));
        assert_eq!(exec("solid.box", Value::Null), Verdict::Run { change: true });
        assert_eq!(request("engine.execute", &json!({"command": "solid.box"}), 0), Verdict::Run { change: true });
        let no_params = json!({"commands": [{"command": "solid.box"}, {"command": "inspect.measure", "params": null}]});
        assert_eq!(request("engine.batch", &no_params, 0), Verdict::Run { change: true });
    }

    /// The methods' own params are read as named fields too (`engine.batch` from `[[steps]]`,
    /// `ui.screenshot` from `[path]`): a list or a bare value is refused, whatever the method.
    #[test]
    fn method_params_that_are_not_named_fields_are_refused() {
        let steps = json!([{"command": "file.save", "params": {"path": "/home/u/x.sc"}}]);
        for (method, p) in [
            ("engine.batch", json!([steps])),
            ("engine.execute", json!(["file.save", {"path": "/home/u/x.sc"}])),
            ("ui.screenshot", json!(["/home/u/x.png"])),
            ("ui.render", json!(["/home/u/x.png", 100, 100])),
            ("ui.help", json!(["File > Save"])),
            ("ui.view", json!("top")),
            ("document.inspect", json!(1)),
            ("engine.commands", json!(false)),
        ] {
            assert!(matches!(request(method, &p, 0), Verdict::Refuse(_)), "{method} {p}");
        }
        // A batch without a list of steps is refused, not let through as a read.
        for p in [json!({}), json!({"commands": {"0": steps[0].clone()}}), json!({"commands": "file.save"})] {
            assert!(matches!(request("engine.batch", &p, 0), Verdict::Refuse(_)), "{p}");
        }
        assert_eq!(request("document.inspect", &Value::Null, 0), Verdict::Run { change: false });
        assert_eq!(request("engine.commands", &json!({}), 0), Verdict::Run { change: false });
    }

    /// A file named anywhere in the params asks, not only at the top: in a nested object, in a
    /// list of objects, in a list of lists under a file key.
    #[test]
    fn files_nested_in_params_still_ask() {
        for p in [
            json!({"options": {"file": "notes"}}),
            json!({"items": [{"id": 1}, {"output_path": "/home/u/out.csv"}]}),
            json!({"a": {"b": {"c": {"path": "/home/u/x.step"}}}}),
            json!({"files": [["a", ["/home/u/deep.json"]]]}),
            json!({"output": {"dir": "exports"}}),
            json!({"steps": [[{"filename": "x"}]]}),
        ] {
            assert!(matches!(exec("solid.box", p.clone()), Verdict::Ask(_)), "{p}");
        }
        assert!(matches!(exec("solid.box", json!({"a": [{"b": {"folder": "/srv/share"}}]})), Verdict::Ask(q) if q.contains("/srv/share")));
        // Nested geometry ids are not files.
        assert_eq!(exec("solid.sweep", json!({"profile": "S1", "rails": [{"path": ["c1", "c2"], "source": "F1"}]})), Verdict::Run { change: true });
        // Too deep to read through: asks rather than running unchecked.
        let mut deep = json!({"path": "/home/u/x.step"});
        for _ in 0..(MAX_PARAM_DEPTH + 4) {
            deep = json!({"n": deep});
        }
        assert!(matches!(exec("solid.box", deep), Verdict::Ask(_)));
    }

    /// A file under a key the gate does not list, or inside a list (a nested struct the engine
    /// reads from its fields in order), still asks.
    #[test]
    fn files_under_other_keys_and_in_lists_ask() {
        solidcraft_engine_app::install();
        let exec_as = |id: &str, p: &Value, reach| request_as("engine.execute", &json!({"command": id, "params": p}), 5, reach);
        // File parameters and the commands that are about files ask an endpoint's model; an agent
        // program has the files already.
        for (id, p) in [
            // Writes the overlay PNG.
            ("inspect.compare_picture", json!({"reference": "a", "overlay": "/home/u/Documents/victim.png"})),
            // Write a file named by a plain word.
            ("assembly.bom", json!({"path": "victim", "format": "csv"})),
            ("motion.study", json!({"study": "a", "path": "victim"})),
            // Copies an HDR file into the design.
            ("render.settings.capture_hdr", json!({"name": "r", "path": "sky.hdr"})),
            // Reads the HDR its environment names to check the render.
            ("render.preflight", json!({"environment": {"kind": "hdr", "path": "sky"}})),
        ] {
            assert!(matches!(exec_as(id, &p, Reach::AppOnly), Verdict::Ask(_)), "{id} {p}");
            assert!(matches!(exec_as(id, &p, Reach::OwnFiles), Verdict::Run { .. }), "{id} {p}");
        }
        // Text that reads as a path under any other key, or in a list (a nested struct the engine
        // reads from its fields in order), asks a model whose only way to files is the app. An
        // agent program reads files itself: for it, these are no question.
        for (id, p) in [
            ("solid.box", json!({"options": {"image": ["/home/u/Documents/secret.png", null]}})),
            ("solid.box", json!({"items": [["a", "C:\\Users\\u\\x"]]})),
            // Reads a DXF profile file.
            ("sheet.export_dxf", json!({"profile": "/home/u/Documents/profile.json"})),
            ("inspect.compare_picture", json!({"reference": "/home/u/Documents/a.png"})),
        ] {
            assert!(matches!(exec_as(id, &p, Reach::AppOnly), Verdict::Ask(_)), "{id} {p}");
            assert!(matches!(exec_as(id, &p, Reach::OwnFiles), Verdict::Run { .. }), "{id} {p}");
        }
        // The default is the careful one.
        assert!(matches!(exec("solid.box", json!({"options": {"image": ["/home/u/x.png"]}})), Verdict::Ask(_)));
        // A screenshot with the chat's folder limits and no file of its own takes no question.
        let shot = json!({"allow_paths": ["/home/u/chat", "C:\\Users\\u\\designs"], "design_folders": ["/home/u/designs"]});
        for reach in [Reach::AppOnly, Reach::OwnFiles] {
            assert_eq!(request_as("ui.screenshot", &shot, 0, reach), Verdict::Run { change: false });
            assert_eq!(request_as("ui.render", &shot, 0, reach), Verdict::Run { change: false });
        }
        // Expressions, notes, names and ids are not paths, in lists or under any key.
        for (id, p) in [
            ("sketch.line", json!({"points": [["w/2", 0], ["-w/2", "h/2"]], "closed": true})),
            ("parameters.change", json!({"name": "d1", "expression": "width/2 + 1.5"})),
            ("parameters.change", json!({"name": "d1.5", "expression": "1.2.3 + 4 mm"})),
            ("drawing.note.add", json!({"text": "~ 10 mm, M6/M8", "at": [1, 2]})),
            ("solid.fillet", json!({"body": "Body1", "edges": ["edge-3", "e.12"], "radius": "r/4"})),
            ("solid.extrude", json!({"profile": "S1", "distance": "10 mm"})),
            ("construct.plane.along_path", json!({"path": "edge-3", "t": 0.5})),
        ] {
            for reach in [Reach::AppOnly, Reach::OwnFiles] {
                assert_eq!(exec_as(id, &p, reach), Verdict::Run { change: true }, "{id} {p}");
            }
        }
        // A long list of coordinates (a scan's plane points) is not too large to check: numbers
        // name no file. A path among them still asks.
        let points: Vec<Value> = (0..60_000).map(|i| json!([i, 0.5, -1.0])).collect();
        assert_eq!(exec("solid.box", json!({"plane": {"points": points.clone()}})), Verdict::Run { change: true });
        let mut with_file = points;
        with_file.push(json!(["/home/u/Documents/victim.png"]));
        assert!(matches!(exec("solid.box", json!({"plane": {"points": with_file}})), Verdict::Ask(q) if q.contains("victim")));
    }

    /// An agent program (ACP, over MCP) has the machine: saving, exporting, opening, plugin runs,
    /// uploads, screenshots to a file and file parameters run without a question. An endpoint's
    /// model, or an agent not known, is asked about each. Undoing the user's own work from before
    /// the turn asks both, and malformed requests are refused for both.
    #[test]
    fn an_agent_program_is_asked_nothing_about_files_an_endpoint_is() {
        solidcraft_engine_app::install();
        let exec_as = |id: &str, p: Value, undo_left, reach| request_as("engine.execute", &json!({"command": id, "params": p}), undo_left, reach);
        let cases = [
            ("file.save", json!({})),
            ("file.save_as", json!({"path": "/home/u/Documents/part.sc"})),
            ("file.export", json!({"path": "/home/u/Documents/part.step"})),
            ("doc.open", json!({"path": "/home/u/Documents/other.sc"})),
            ("plugin.run", json!({"path": "/home/u/plugins/tool.zip", "entry": "make"})),
            ("file.open_in_easyprint", json!({"consent": true})),
            ("solid.box", json!({"options": {"image": ["/home/u/Documents/secret.png"]}})),
            ("assembly.bom", json!({"path": "victim", "format": "csv"})),
        ];
        for (id, p) in cases.clone() {
            assert!(matches!(exec_as(id, p.clone(), 5, Reach::AppOnly), Verdict::Ask(_)), "endpoint: {id} {p}");
            assert!(matches!(exec(id, p.clone()), Verdict::Ask(_)), "unknown: {id} {p}");
            assert!(matches!(exec_as(id, p.clone(), 5, Reach::OwnFiles), Verdict::Run { change: true }), "agent program: {id} {p}");
        }
        // The same steps as one batch.
        let steps: Vec<Value> = cases.iter().filter(|(id, _)| *id != "plugin.run").map(|(id, p)| json!({"command": id, "params": p})).collect();
        let batch = json!({"commands": steps});
        assert!(matches!(request_as("engine.batch", &batch, 5, Reach::AppOnly), Verdict::Ask(_)));
        assert_eq!(request_as("engine.batch", &batch, 5, Reach::OwnFiles), Verdict::Run { change: true });
        // A screenshot written to a file.
        let shot = json!({"path": "/home/u/Documents/shot.png"});
        assert!(matches!(request_as("ui.screenshot", &shot, 0, Reach::AppOnly), Verdict::Ask(_)));
        assert_eq!(request_as("ui.screenshot", &shot, 0, Reach::OwnFiles), Verdict::Run { change: false });
        assert_eq!(request_as("ui.render", &shot, 0, Reach::OwnFiles), Verdict::Run { change: false });
        for reach in [Reach::AppOnly, Reach::OwnFiles] {
            // Undo past this turn's first change takes back the user's own work.
            assert!(matches!(exec_as("edit.undo", json!({}), 0, reach), Verdict::Ask(_)), "{reach:?}");
            assert_eq!(exec_as("edit.undo", json!({}), 1, reach), Verdict::Run { change: true });
            // Malformed requests are refused.
            assert!(matches!(request_as("engine.execute", &json!({"command": "file.save", "params": ["/x.sc"]}), 5, reach), Verdict::Refuse(_)));
            assert!(matches!(request_as("engine.batch", &json!({"steps": []}), 5, reach), Verdict::Refuse(_)));
            assert!(matches!(request_as("engine.execute", &json!(["file.save"]), 5, reach), Verdict::Refuse(_)));
        }
    }

    /// Reading the design, the selection and the view never asks or is refused, whatever the agent.
    #[test]
    fn reading_never_asks_any_agent() {
        solidcraft_engine_app::install();
        for reach in [Reach::AppOnly, Reach::OwnFiles] {
            for (method, p) in [
                ("engine.commands", json!({})),
                ("document.inspect", json!({"measure": false, "timeline": "summary", "bodies": true, "allow_paths": ["/home/u/chat"]})),
                ("document.selection", json!({})),
                ("ui.view", json!({"preset": "iso"})),
                ("mcp.options", json!({})),
            ] {
                assert_eq!(request_as(method, &p, 0, reach), Verdict::Run { change: false }, "{method} {reach:?}");
            }
            for (id, p) in [("inspect.measure", json!({"a": "Body1"})), ("selection.get", json!({})), ("sketch.inspect", json!({"sketch": "S1"}))] {
                assert_eq!(request_as("engine.execute", &json!({"command": id, "params": p}), 0, reach), Verdict::Run { change: false }, "{id}");
            }
        }
    }

    /// `root` holds a folder, and `.sc` is a design file: both name a file in the question.
    #[test]
    fn root_and_design_files_name_a_file() {
        assert!(matches!(exec("library.export", json!({"root": "designs"})), Verdict::Ask(q) if q.contains("designs")));
        assert!(matches!(exec("solid.box", json!({"root": "C:\\designs"})), Verdict::Ask(q) if q.contains("designs")));
        // A butt weld's root is no folder.
        assert_eq!(exec("weld.create", json!({"weld_type": "butt", "root": "as_welded"})), Verdict::Run { change: true });
        assert!(matches!(exec("solid.box", json!({"root": "/abs/designs", "path": "part"})), Verdict::Ask(q) if q.contains("/abs/designs")));
        assert!(matches!(exec("inspect.measure", json!({"path": "part.sc"})), Verdict::Ask(q) if q.contains("part.sc")));
        assert!(matches!(exec("solid.box", json!({"path": "PART.SC"})), Verdict::Ask(_)));
        // An edge or curve named like one is still geometry.
        assert_eq!(exec("solid.sweep", json!({"path": ["sc", "c.1"], "path_sketch": "S"})), Verdict::Run { change: true });
    }

    /// A part load case that writes its result to a file asks like any other file writer; one that
    /// writes nothing runs without a question (#24244).
    #[test]
    fn a_load_case_with_an_output_path_asks() {
        let case = |extra: serde_json::Value| {
            let mut p = json!({"occurrence": "Arm", "simulation": {"duration": 1}});
            if let (Some(map), Some(more)) = (p.as_object_mut(), extra.as_object()) {
                map.extend(more.clone());
            }
            p
        };
        for path in ["case.json", "out/case.csv", "/tmp/case.csv"] {
            let p = case(json!({"output_path": path}));
            assert!(matches!(exec("motion.load_case", p.clone()), Verdict::Ask(_)), "{p}");
        }
        for extra in [json!({}), json!({"output_path": null})] {
            let p = case(extra);
            assert!(!matches!(exec("motion.load_case", p.clone()), Verdict::Ask(_)), "{p}");
        }
    }

    /// A load case only reads (the design does not move, `.noundo()`): without an output path it is
    /// no change to take back, and with one it still asks (#24244).
    #[test]
    fn a_load_case_is_not_a_change() {
        let p = json!({"occurrence": "Arm", "simulation": {"duration": 1}});
        assert_eq!(exec("motion.load_case", p.clone()), Verdict::Run { change: false });
        let own = request_as("engine.execute", &json!({"command": "motion.load_case", "params": p}), 5, Reach::OwnFiles);
        assert_eq!(own, Verdict::Run { change: false });
        // The same goes for a motor check (#44185).
        assert_eq!(exec("motion.motor_check", json!({"simulation": {"duration": 1}})), Verdict::Run { change: false });
        assert!(matches!(exec("motion.motor_check", json!({"output_path": "check.csv"})), Verdict::Ask(_)));
    }

    /// A change to a library place names its folder, so it asks first; listing only reads, and
    /// rescanning every place runs.
    #[test]
    fn library_place_changes_ask() {
        for (id, p) in [
            ("library.places.add", json!({"path": "/srv/lib", "kind": "library"})),
            ("library.places.remove", json!({"path": "/srv/lib"})),
            ("library.places.set", json!({"path": "/srv/lib", "read_only": true})),
            ("library.places.refresh", json!({"path": "/srv/lib"})),
        ] {
            assert!(matches!(exec(id, p.clone()), Verdict::Ask(a) if a.contains("/srv/lib")), "{id} {p}");
        }
        assert_eq!(exec("library.places.list", json!({})), Verdict::Run { change: false });
        assert_eq!(exec("library.places.refresh", json!({})), Verdict::Run { change: true });
    }

    /// A library write changes files though it names only ids, so each asks first, and its
    /// question says what it changes; listing a library's entries only reads.
    #[test]
    fn library_writes_ask() {
        let steel = json!({"kind": "material", "value": {"name": "Steel"}});
        let long = format!("Steel\u{7}{}", "x".repeat(300));
        for (id, p, question) in [
            ("library.create", json!({"place": "/srv/lib", "name": "Shop"}), "library.create: /srv/lib, Shop"),
            ("library.entry.add", json!({"library": "user.shop", "definition": steel}), "library.entry.add: user.shop, Steel"),
            ("library.entry.add", json!({"library": "user.shop", "definition": {}}), "library.entry.add: user.shop"),
            (
                "library.entry.edit",
                json!({"entry": "user.shop/material-steel", "revision": "0", "definition": steel}),
                "library.entry.edit: user.shop/material-steel, Steel",
            ),
            ("library.entry.remove", json!({"entry": "user.shop/material-steel", "revision": "0"}), "library.entry.remove: user.shop/material-steel"),
            (
                "library.entry.copy",
                json!({"entry": "solidcraft.builtin/material-steel", "to": "user.shop"}),
                "library.entry.copy: solidcraft.builtin/material-steel, user.shop",
            ),
        ] {
            assert_eq!(exec(id, p.clone()), Verdict::Ask(question.into()), "{id} {p}");
        }
        // A hostile name is shown without its control characters and cut at 200 characters.
        let Verdict::Ask(question) = exec("library.create", json!({"place": "/srv/lib", "name": long})) else { panic!("a write asks") };
        assert_eq!(question, format!("library.create: /srv/lib, Steel{}", "x".repeat(195)));
        // The user's weld library: no undo brings an entry back.
        for (id, p) in [
            ("weld.library.set", json!({"procedure": {"number": "WPS-017"}})),
            ("weld.library.delete", json!({"procedure": "WPS-017"})),
            ("weld.library.import", json!({"text": "{}"})),
        ] {
            assert_eq!(exec(id, p), Verdict::Ask(id.into()));
        }
        assert_eq!(exec("weld.library.list", json!({})), Verdict::Run { change: false });
        // Nothing named: the command alone, as before.
        assert_eq!(exec("library.entry.remove", json!({})), Verdict::Ask("library.entry.remove".into()));
        assert_eq!(exec("library.entry.list", json!({"library": "user.shop"})), Verdict::Run { change: false });
        // Comparing the design's copies with their entries, and updating them, write no library.
        assert_eq!(exec("library.entry.status", json!({})), Verdict::Run { change: false });
        assert_eq!(exec("library.entry.picks", json!({})), Verdict::Run { change: false });
        assert_eq!(exec("library.entry.update", json!({"all": true})), Verdict::Run { change: true });
    }

    /// Every registered `file.*` and `doc.*` command asks, so a new one cannot slip through by
    /// name (the read-only ones, `reads_only`, are the listed exceptions).
    #[test]
    fn every_registered_file_and_doc_command_asks() {
        let mut n = 0;
        for spec in solidcraft_engine_app::command_specs() {
            if (spec.id.starts_with("file.") || spec.id.starts_with("doc.")) && !reads_only(spec.id) {
                n += 1;
                assert!(matches!(exec(spec.id, json!({})), Verdict::Ask(_)), "{}", spec.id);
            }
        }
        assert!(n >= 8, "found {n}");
    }

    /// `file.locks` lists a folder's lock files and, with `prune_stale`, deletes the stale ones
    /// (#24214): the user is asked either way, and the question names the folder.
    #[test]
    fn file_locks_asks_with_or_without_pruning() {
        for params in [
            json!({}),
            json!({"folder": "C:/work"}),
            json!({"folder": "C:/work", "prune_stale": false}),
            json!({"folder": "C:/work", "prune_stale": true}),
        ] {
            assert!(matches!(exec("file.locks", params.clone()), Verdict::Ask(_)), "{params}");
        }
        assert!(matches!(exec("file.locks", json!({"folder": "C:/work"})), Verdict::Ask(q) if q.contains("C:/work")));
    }

    #[test]
    fn crash_reports_and_app_methods_are_never_the_agents() {
        assert!(matches!(exec("diagnostics.crash_reports", json!({})), Verdict::Refuse(_)));
        assert!(matches!(exec("diagnostics.crash_report", json!({"id": "x"})), Verdict::Refuse(_)));
        let batch = json!({"commands": [{"command": "solid.box"}, {"command": "diagnostics.crash_reports"}]});
        assert!(matches!(request("engine.batch", &batch, 0), Verdict::Refuse(_)));
        for m in ["app.quit", "ui.click", "ui.prefs", "ui.agent_chat", "engine.script", "ui.key", "ui.file"] {
            assert!(matches!(request(m, &json!({}), 0), Verdict::Refuse(_)), "{m}");
        }
        // How a host page keeps the design (#8517) is not the agent's.
        for m in ["document.export", "document.import", "document.saved"] {
            assert!(matches!(request(m, &json!({}), 0), Verdict::Refuse(_)), "{m}");
        }
    }

    /// #39375: settings profiles, saved layouts, the toolbar and the defaults of new windows are
    /// the user's. No agent changes them, alone or in a batch; reading them stays free.
    #[test]
    fn settings_and_saved_layouts_are_never_the_agents() {
        solidcraft_engine_app::install();
        for reach in [Reach::AppOnly, Reach::OwnFiles] {
            let run = |id: &str, p: Value| request_as("engine.execute", &json!({"command": id, "params": p}), 5, reach);
            for (id, p) in [
                ("settings.profile.save", json!({"name": "Test"})),
                ("settings.profile.apply", json!({"name": "Test"})),
                ("settings.profile.rename", json!({"name": "Test", "to": "Other"})),
                ("settings.profile.delete", json!({"name": "Test"})),
                ("settings.profile.import", json!({"profile": {"format": "solidcraft-profile/1"}})),
                ("settings.profile.import", json!({"path": "/tmp/p.json"})),
                ("layout.apply", json!({"name": "Wide"})),
                ("layout.save", json!({"name": "Wide", "replace": true})),
                ("layout.delete", json!({"name": "Wide"})),
                ("layout.reset", json!({})),
                ("tab.layout.apply", json!({"name": "Review"})),
                ("tab.layout.save", json!({"name": "Review"})),
                ("tab.layout.rename", json!({"name": "Review", "new_name": "Other"})),
                ("tab.layout.remove", json!({"name": "Review"})),
                ("window.options.use_as_default", json!({})),
                ("view.toolbar_reset_all", json!({})),
                ("ui.appBarReset", json!({})),
                ("panel.action", json!({"target": {"type": "instance", "id": "assistant"}, "action": "new-chat"})),
            ] {
                assert!(matches!(run(id, p.clone()), Verdict::Refuse(e) if e.contains(id)), "{id} {p} {reach:?}");
                let batch = json!({"commands": [{"command": "solid.box", "params": {}}, {"command": id, "params": p}]});
                assert!(matches!(request_as("engine.batch", &batch, 5, reach), Verdict::Refuse(_)), "batch: {id} {reach:?}");
            }
            assert_eq!(run("settings.profile.list", json!({})), Verdict::Run { change: false }, "{reach:?}");
            assert_eq!(run("tab.layout.list", json!({})), Verdict::Run { change: false }, "{reach:?}");
            for (id, p) in [("settings.profile.export", json!({"name": "Test"})), ("layout.get", json!({}))] {
                assert!(runs(&run(id, p)), "{id} {reach:?}");
            }
        }
        // An export to a file asks like any other file.
        assert!(
            matches!(exec("settings.profile.export", json!({"name": "Test", "path": "/tmp/p.json"})), Verdict::Ask(q) if q.contains("/tmp/p.json"))
        );
    }

    /// #39375: a command that sets one of the user's preferences is refused, whatever it is named
    /// after. Each is run in the window here to show that it does. Isolating a part, the shadow
    /// itself and the other ways to change the view set none, and stay the agent's.
    #[test]
    fn a_command_that_sets_a_preference_is_never_the_agents() {
        solidcraft_engine_app::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for (name, x) in [("Plate", 0), ("Post", 40)] {
            let size = json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new_body", "body_name": name});
            h.app.run("solid.box", size).unwrap();
        }
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Plate"}]})).unwrap();
        // The preferences as the app would save them now.
        let saved = |h: &crate::scenario::Harness| {
            let all: Value = serde_json::from_str(&h.app.prefs()).unwrap();
            (all["preferences"].clone(), all["auto_project"].clone())
        };
        let verdicts = |id: &str, p: &Value| {
            [Reach::AppOnly, Reach::OwnFiles].map(|reach| request_as("engine.execute", &json!({"command": id, "params": p}), 5, reach))
        };
        for (id, p) in [
            ("view.grid", json!({})),
            ("view.wireframe", json!({})),
            ("view.perspective", json!({"enabled": true})),
            ("view.ground_shadow", json!({"on": true})),
            ("view.ground_shadow", json!({"mode": "off"})),
            ("view.navigation_bar", json!({})),
            ("browser.isolate", json!({})),
        ] {
            let before = saved(&h);
            h.app.run(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
            assert!(saved(&h) == before, "{id} {p} sets a preference");
            assert!(verdicts(id, &p).iter().all(runs), "{id} {p}");
        }
        assert!(h.app.session.body_visible("Plate") && !h.app.session.body_visible("Post"), "isolated");
        for (id, p) in [
            ("select.dimensions_on_click", json!({})),
            ("sketch.auto_project", json!({})),
            ("view.ambient_occlusion", json!({"enabled": false})),
            ("view.angle_readout", json!({"enabled": true})),
            ("view.graphics_preset", json!({"preset": "quality"})),
            ("view.ground_shadow", json!({"mode": "projected"})),
            ("view.history_layout", json!({"dock": "browser"})),
            ("view.isolate_others", json!({"show": "transparent"})),
            ("view.layout", json!({"mode": "compact"})),
            ("view.navigator", json!({"style": "custom"})),
            ("view.origin_axes_across_view", json!({"enabled": true})),
            ("view.quick_measure", json!({})),
            ("view.ribbon_tabs_only", json!({})),
            ("view.scale_bar", json!({"enabled": true})),
        ] {
            let before = saved(&h);
            h.app.run(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
            assert!(saved(&h) != before, "{id} {p} sets no preference");
            assert!(verdicts(id, &p).iter().all(|v| matches!(v, Verdict::Refuse(e) if e.contains(id))), "{id} {p}");
            let batch = json!({"commands": [{"command": "solid.box", "params": {}}, {"command": id, "params": p}]});
            assert!(matches!(request("engine.batch", &batch, 5), Verdict::Refuse(_)), "batch: {id}");
        }
    }

    /// #39375: goes through every registered command that is no undo step and does not only read.
    /// One outside the areas of the design must be refused, or be listed here as changing only
    /// what the window shows, so a new command that changes the app can't be missed.
    #[test]
    fn every_command_that_changes_the_app_is_refused_or_reviewed() {
        /// Areas about the design, its files, its libraries and plugins, which the gate's other
        /// rules decide. A new area fails until it is put here or its commands are reviewed.
        const OTHER_AREAS: &[&str] = &[
            "annotation",
            "appearance",
            "assemble",
            "assembly",
            "bend_note",
            "body",
            "browser",
            "component",
            "config",
            "contact",
            "design_notes",
            "doc",
            "document",
            "drawing",
            "edit",
            "engine",
            "explode",
            "expr",
            "file",
            "form",
            "frame",
            "generator",
            "inspect",
            "joint",
            "library",
            "markup",
            "material",
            "model",
            "motion",
            "named_selection",
            "note",
            "occurrence",
            "parameters",
            "parts",
            "plastic",
            "plugin",
            "pointcloud",
            "render",
            "route",
            "selection",
            "sheet",
            "sketch",
            "solid",
            "storage",
            "surface",
            "timeline",
            "weld",
        ];
        /// What the window shows, or what a click selects: the same command puts it back. None sets
        /// a preference: `a_command_that_sets_a_preference_is_never_the_agents`.
        const WINDOW_ONLY: &[&str] = &[
            "panel.activate",
            "panel.close",
            "panel.collapse",
            "panel.dismiss",
            "panel.float",
            "panel.focus",
            "panel.focus.next",
            "panel.focus.previous",
            "panel.move",
            "panel.move.next_zone",
            "panel.native_close",
            "panel.open",
            "panel.peek",
            "panel.popout",
            "panel.reset_pair",
            "panel.resize",
            "panel.resize_pair",
            "panel.sash.down",
            "panel.sash.left",
            "panel.sash.reset",
            "panel.sash.right",
            "panel.sash.up",
            "panel.toggle",
            "select.all",
            "select.boundary",
            "select.clear",
            "select.components",
            "select.edge_loop",
            "select.filter",
            "select.invert",
            "select.mode",
            "select.parallel_edges",
            "select.region",
            "select.same_look",
            "select.same_surface",
            "select.set",
            "select.sharp_edges",
            "select.tangent_faces",
            "tab.view.activate",
            "tab.view.beside",
            "tab.view.close",
            "tab.view.close_others",
            "tab.view.close_right",
            "tab.view.collapse",
            "tab.view.duplicate",
            "tab.view.equal_sizes",
            "tab.view.layout",
            "tab.view.link",
            "tab.view.move",
            "tab.view.move_to_window",
            "tab.view.open",
            "tab.view.pop_out",
            "tab.view.preview_selection",
            "tab.view.rename",
            "tab.view.reopen",
            "tab.view.reset_cameras",
            "tab.window.clean",
            "tab.window.close",
            "tab.window.focus",
            "tab.window.move_to_display",
            "tab.window.options",
            "tab.window.rename",
            "tab.window.set_options",
            "ui.appBarCustomize",
            "ui.assistant",
            "ui.dialog_apply",
            "ui.dialog_ok",
            "ui.palette",
            "ui.toggle_visibility",
            "view.apply",
            "view.back",
            "view.body_styles",
            "view.bottom",
            "view.browser",
            "view.fit",
            "view.front",
            "view.grid",
            "view.ground_shadow",
            "view.home",
            "view.isometric",
            "view.left",
            "view.level",
            "view.navigate",
            "view.navigation_bar",
            "view.next_tab",
            "view.normal_to",
            "view.orbit_mode",
            "view.pan_mode",
            "view.parts_library",
            "view.perspective",
            "view.pick",
            "view.previous_tab",
            "view.render_browser",
            "view.render_dock",
            "view.render_focus",
            "view.render_frame",
            "view.render_inspector",
            "view.render_live",
            "view.render_select",
            "view.render_stage",
            "view.review",
            "view.right",
            "view.roll_left",
            "view.roll_right",
            "view.set_compass",
            "view.shots_strip",
            "view.spin",
            "view.status_details",
            "view.status_items",
            "view.timeline",
            "view.tool",
            "view.tool.zoom",
            "view.top",
            "view.visual_style",
            "view.wireframe",
            "view.zoom_mode",
        ];
        let mut reviewed = 0;
        for spec in solidcraft_engine_app::command_specs() {
            let id = spec.id;
            let area = id.split('.').next().unwrap_or(id);
            if spec.undoable || reads_only(id) || OTHER_AREAS.contains(&area) {
                continue;
            }
            for reach in [Reach::AppOnly, Reach::OwnFiles] {
                let verdict = request_as("engine.execute", &json!({"command": id, "params": {}}), 5, reach);
                let expected = if WINDOW_ONLY.contains(&id) || matches!(id, "settings.profile.export" | "layout.get") {
                    runs(&verdict)
                } else {
                    matches!(verdict, Verdict::Refuse(_))
                };
                assert!(
                    expected,
                    "{id} ({reach:?}): {verdict:?}. Does it change the app's settings? Then refuse it in `changes_the_app`, else list it here"
                );
            }
            reviewed += 1;
        }
        assert!(reviewed > WINDOW_ONLY.len(), "found {reviewed}");
    }

    /// #29607: the agent's tools watch the design over `control.subscribe`; it reads only, with
    /// either reach, and its params are named fields like every other request's.
    #[test]
    fn the_agents_tools_may_subscribe_to_design_changes() {
        for reach in [Reach::AppOnly, Reach::OwnFiles] {
            for params in [json!({}), json!({"changes": true}), Value::Null] {
                assert_eq!(request_as("control.subscribe", &params, 0, reach), Verdict::Run { change: false }, "{params}");
            }
            assert!(matches!(request_as("control.subscribe", &json!([true]), 0, reach), Verdict::Refuse(_)));
        }
    }

    /// The Assistant bridge (#23624) is for an external harness only: the chat's own agent can
    /// never list, read, send to or stop an Assistant, its own or another tab's, so it cannot
    /// prompt itself or another conversation. None is in `METHODS`, and none of the approval
    /// spellings exists either.
    #[test]
    fn the_assistant_bridge_is_never_the_agents() {
        for m in ["assistant.list", "assistant.read", "assistant.send", "assistant.stop", "assistant.reset", "assistant.wait"] {
            assert!(!METHODS.contains(&m), "{m}");
            for params in [json!({}), json!({"document": "x"}), json!({"prompt": "hello", "document": "x"})] {
                assert!(matches!(request(m, &params, 0), Verdict::Refuse(e) if e.contains(m)), "{m} {params}");
            }
        }
        for m in ["assistant.approve", "assistant.permission", "assistant.answer"] {
            assert!(matches!(request(m, &json!({}), 0), Verdict::Refuse(_)), "{m}");
        }
        // Nor as a step of an engine call: a batch or `engine.execute` runs commands only.
        for m in ["assistant.send", "assistant.stop", "assistant.reset", "assistant.wait"] {
            assert!(!matches!(exec(m, json!({"prompt": "x"})), Verdict::Run { .. }), "{m} as a command");
            let batch = json!({"commands": [{"command": "solid.box"}, {"command": m, "params": {"prompt": "x"}}]});
            assert!(!matches!(request("engine.batch", &batch, 0), Verdict::Run { .. }), "{m} in a batch");
        }
    }

    /// The spellings of `id` a client may send: other cases, surrounding whitespace (ASCII and
    /// Unicode), and both together. The engine runs each as `id`.
    fn spellings(id: &str) -> Vec<String> {
        let mixed: String = id.chars().enumerate().map(|(i, c)| if i % 2 == 0 { c.to_ascii_uppercase() } else { c }).collect();
        let upper = id.to_ascii_uppercase();
        vec![
            upper.clone(),
            mixed.clone(),
            format!(" {id} "),
            format!("\t{id}\n"),
            format!("\u{a0}{id}\u{2003}"),
            format!("  {upper}"),
            format!("{mixed}\r\n"),
            format!("\u{3000}{mixed}"),
        ]
    }

    /// Ids that look like `id` but are another string: a Cyrillic or fullwidth letter, a
    /// zero-width or a non-breaking character inside. The engine runs none of them, and the
    /// gate must not let them run either.
    fn look_alikes(id: &str) -> Vec<String> {
        let swap = |from: char, to: char| id.replacen(from, &to.to_string(), 1);
        let mut v = vec![
            swap('e', '\u{0435}'),
            swap('o', '\u{043e}'),
            swap('a', '\u{0430}'),
            swap('i', '\u{0456}'),
            swap('.', '\u{ff0e}'),
            format!("\u{200b}{id}"),
            format!("{id}\u{200b}"),
            id.replacen('.', ".\u{200d}", 1),
            id.replacen('.', "\u{a0}.", 1),
            id.chars().map(|c| if c.is_ascii_lowercase() { char::from_u32(c as u32 - 'a' as u32 + 0xff41).unwrap_or(c) } else { c }).collect(),
            id.to_uppercase().replacen('I', "\u{130}", 1),
            id.replacen('k', "\u{212a}", 1),
        ];
        v.retain(|s| !s.is_ascii());
        v
    }

    fn runs(v: &Verdict) -> bool {
        matches!(v, Verdict::Run { .. })
    }

    /// A protected command spelled in another case, or with whitespace
    /// around it, gets the same verdict as its registered id: it never runs without the question,
    /// and what never runs for the agent still never does. Through `engine.execute` (by `command`
    /// or `id`) and inside a batch.
    #[test]
    fn protected_commands_in_any_spelling_get_the_same_verdict() {
        let protected = [
            ("file.open_in_easyprint", json!({"bodies": ["Body"], "consent": true})),
            ("diagnostics.crash_reports", json!({})),
            ("diagnostics.crash_report", json!({"id": "x"})),
            ("diagnostics.crash_reports.clear", json!({})),
            ("file.new", json!({})),
            ("file.save", json!({"path": "part.sc"})),
            ("file.save", json!({})),
            ("file.save_as", json!({"path": "part.sc"})),
            ("doc.open", json!({"path": "other.sc"})),
            ("file.export", json!({"path": "x.stl"})),
            ("file.send_to_slicer", json!({"slicer": "prusa"})),
            ("file.send_to_app", json!({"target": "viewer"})),
            ("render.export", json!({})),
            ("settings.profile.delete", json!({"name": "Test"})),
        ];
        let same = |a: &Verdict, b: &Verdict| std::mem::discriminant(a) == std::mem::discriminant(b);
        for (id, params) in &protected {
            let canonical = exec(id, params.clone());
            assert!(!runs(&canonical), "{id} must not run unasked: {canonical:?}");
            for spelled in spellings(id) {
                let by_command = exec(&spelled, params.clone());
                assert!(same(&by_command, &canonical), "{spelled:?}: {by_command:?}, but {id}: {canonical:?}");
                let by_id = request("engine.execute", &json!({"id": spelled, "params": params}), 5);
                assert!(same(&by_id, &canonical), "id {spelled:?}: {by_id:?}");
                let batch = json!({"commands": [{"command": "solid.box", "params": {}}, {"command": spelled, "params": params}]});
                let in_batch = request("engine.batch", &batch, 0);
                assert!(same(&in_batch, &canonical), "batch {spelled:?}: {in_batch:?}");
                let batch = json!({"commands": [{"id": spelled, "params": params}]});
                assert!(!runs(&request("engine.batch", &batch, 0)), "batch id {spelled:?}");
            }
        }
        // Undo past the turn's own changes asks however it is spelled, and an undo in another
        // case counts down the batch's own steps like `edit.undo`.
        for spelled in spellings("edit.undo") {
            assert!(matches!(request("engine.execute", &json!({"command": spelled}), 0), Verdict::Ask(_)), "{spelled:?}");
            let batch = json!({"commands": [{"command": "solid.box"}, {"command": spelled}, {"command": spelled}]});
            assert!(matches!(request("engine.batch", &batch, 0), Verdict::Ask(_)), "{spelled:?}");
        }
        // A read stays a read, and a change stays a change (the Ask mode asks for changes).
        for spelled in spellings("selection.get") {
            assert_eq!(exec(&spelled, json!({})), Verdict::Run { change: false }, "{spelled:?}");
        }
        for spelled in spellings("solid.box") {
            assert_eq!(exec(&spelled, json!({})), Verdict::Run { change: true }, "{spelled:?}");
        }
    }

    /// Look-alike ids name no command: the engine would not run them, and the gate does not let
    /// them run either (they used to pass as unknown modelling commands).
    #[test]
    fn look_alike_ids_never_run() {
        for id in
            ["file.open_in_easyprint", "diagnostics.crash_reports", "file.new", "file.save", "file.save_as", "doc.open", "solid.box", "edit.undo"]
        {
            for alike in look_alikes(id) {
                assert!(solidcraft_engine_app::find_command(&alike).is_none(), "{alike:?} resolves");
                let v = exec(&alike, json!({"path": "part.sc"}));
                assert!(matches!(v, Verdict::Unknown(_)), "{alike:?}: {v:?}");
                let batch = json!({"commands": [{"command": "solid.box"}, {"command": alike}]});
                assert!(matches!(request("engine.batch", &batch, 0), Verdict::Unknown(_)), "batch {alike:?}");
            }
        }
        assert!(matches!(exec("", json!({})), Verdict::Unknown(_)));
        assert!(matches!(request("engine.execute", &json!({"params": {}}), 0), Verdict::Unknown(_)));
        assert!(matches!(exec("solid.extrud", json!({})), Verdict::Unknown(e) if e.contains("solid.extrude")));
    }

    /// What runs after the gate is the id the gate decided on: `canonicalize` rewrites every
    /// command a request runs to its registered id (and the keys "Always allow" remembers match).
    #[test]
    fn requests_run_the_id_the_gate_decided_on() {
        solidcraft_engine_app::install();
        let mut one = json!({"id": " FILE.Open_In_EasyPrint\u{a0}", "params": {"consent": true}});
        canonicalize("engine.execute", &mut one);
        assert_eq!(one, json!({"command": "file.open_in_easyprint", "params": {"consent": true}}));
        assert_eq!(tool_key("engine.execute", &json!({"command": "FILE.SAVE"})), "file.save");
        let mut batch = json!({"commands": [{"command": "SOLID.BOX"}, {"id": "\tdiagnostics.CRASH_REPORTS"}, {"command": "fil\u{0435}.save"}, {"command": "view.pick"}]});
        canonicalize("engine.batch", &mut batch);
        assert_eq!(
            batch,
            json!({"commands": [{"command": "solid.box"}, {"command": "diagnostics.crash_reports"}, {"command": "fil\u{0435}.save"}, {"command": "view.pick"}]})
        );
        assert_eq!(describe("engine.batch", &json!({"commands": [{"command": "FILE.NEW"}]})), "batch: file.new");
        // The window's own pick has no engine entry and still runs.
        assert_eq!(exec("view.pick", json!({"x": 1, "y": 1})), Verdict::Run { change: true });
    }

    /// "Always allow" for a batch that asks must cover each command that asked, by its own id.
    #[test]
    fn a_batch_that_asks_is_keyed_by_the_commands_that_ask() {
        solidcraft_engine_app::install();
        let batch = json!({"commands": [
            {"command": "solid.box"},
            {"command": "FILE.SAVE", "params": {"path": "a.sc"}},
            {"id": "file.export", "params": {"path": "a.stl"}},
            {"command": "file.save", "params": {"path": "b.sc"}},
        ]});
        assert_eq!(asking_keys("engine.batch", &batch, 0), ["file.save", "file.export"]);
        assert_eq!(asking_keys("engine.batch", &json!({"commands": [{"command": "solid.box"}]}), 0), ["batch"]);
        assert_eq!(asking_keys("engine.execute", &json!({"command": "File.Save"}), 0), ["file.save"]);
    }

    #[test]
    fn file_list_is_read_only_and_asks_for_path_in_app_only_mode() {
        solidcraft_engine_app::install();
        assert!(reads_only("file.list") && is_file_verb("file.list"));
        assert!(matches!(command("file.list", &json!({"path": "/tmp/lib"}), 0), Verdict::Ask(_)));
        assert_eq!(command_as("file.list", &json!({"path": "/tmp/lib"}), 0, Reach::OwnFiles), Verdict::Run { change: false });
    }

    #[test]
    fn external_plugin_code_always_requires_consent() {
        crate::i18n::install();
        for id in ["plugin.run", "PLUGIN.RUN", "Plugin.Run"] {
            let verdict = exec(id, json!({"path":"sample","approval":"from-inspect","entry":"make"}));
            let Verdict::Ask(question) = verdict else { panic!("external plugin needs consent") };
            assert!(question.contains("sample") && question.contains("make"), "{question}");
        }
        assert!(matches!(exec("plugin.inspect", json!({"path":"sample"})), Verdict::Ask(_)));
        for id in ["plugin.check", "PLUGIN.CHECK", "Plugin.Check", "Plugin.Inspect"] {
            assert!(matches!(exec(id, json!({"path":"sample"})), Verdict::Ask(_)), "{id}: checking a package reads its files");
            assert!(reads_only(id) && is_file_verb(id), "{id} reads, and only reads, a file");
        }
    }

    /// A plugin's code runs only after the user's Allow: `plugin.run` in any spelling, alone or
    /// in a batch, is a request that runs a plugin (which no permission mode or "Always allow"
    /// answers for the user); and a plugin entry the gate can't place (a package a batch's own
    /// `plugin.inspect` would register first) never runs.
    #[test]
    fn plugin_code_never_runs_unasked_from_a_batch() {
        solidcraft_engine_app::install();
        crate::i18n::install();
        let run = json!({"path": "sample", "approval": "from-inspect", "entry": "make"});
        for spelled in std::iter::once("plugin.run".to_string()).chain(spellings("plugin.run")) {
            assert!(runs_plugin("engine.execute", &json!({"command": spelled, "params": run})), "{spelled:?}");
            assert!(runs_plugin("engine.execute", &json!({"id": spelled, "params": run})), "{spelled:?}");
            let batch = json!({"commands": [{"command": "solid.box"}, {"command": spelled, "params": run}]});
            assert!(runs_plugin("engine.batch", &batch), "{spelled:?}");
            assert!(matches!(request("engine.batch", &batch, 0), Verdict::Ask(_)), "{spelled:?}");
        }
        assert!(!runs_plugin("engine.batch", &json!({"commands": [{"command": "solid.box"}, {"command": "plugin.inspect"}]})));
        assert!(!runs_plugin("engine.execute", &json!({"command": "solid.box"})));
        // Inspect, then the package's entry in the same batch: the entry is not yet a command the
        // gate can place, so the batch is refused before anything runs.
        let inspect_then_run = json!({"commands": [
            {"command": "plugin.inspect", "params": {"path": "sample"}},
            {"command": "sample.make", "params": {"approval": "from-inspect", "params": {}}},
        ]});
        assert!(matches!(request("engine.batch", &inspect_then_run, 0), Verdict::Unknown(_)));
        assert!(matches!(exec("sample.make", json!({"approval": "x"})), Verdict::Unknown(_)));
    }

    #[test]
    fn undo_asks_only_past_the_turns_own_changes() {
        solidcraft_engine_app::install();
        assert_eq!(request("engine.execute", &json!({"command": "edit.undo"}), 1), Verdict::Run { change: true });
        assert!(matches!(request("engine.execute", &json!({"command": "edit.undo"}), 0), Verdict::Ask(_)));
        let batch = json!({"commands": [{"command": "solid.box"}, {"command": "edit.undo"}, {"command": "edit.undo"}]});
        assert!(matches!(request("engine.batch", &batch, 0), Verdict::Ask(_)));
        assert_eq!(exec("inspect.section", json!({"plane": "XY"})), Verdict::Run { change: true });
        let sectioned = json!({"commands": [{"command": "inspect.section", "params": {"plane": "XY"}}, {"command": "edit.undo"}]});
        assert_eq!(request("engine.batch", &sectioned, 0), Verdict::Run { change: true });
    }

    #[test]
    fn the_mcp_server_may_read_its_output_options() {
        assert_eq!(request("mcp.options", &json!({}), 0), Verdict::Run { change: false });
    }

    #[test]
    fn the_mcp_server_may_observe_the_design_revision_without_changing_it() {
        assert_eq!(request("document.revision", &json!({}), 0), Verdict::Run { change: false });
        for method in ["document.activate", "document.close", "document.list", "assistant.send", "prefs.get"] {
            assert!(matches!(request(method, &json!({}), 0), Verdict::Refuse(_)), "{method}");
        }
    }

    #[test]
    fn the_mcp_server_may_read_build_information_without_running_help_actions() {
        for params in [json!({}), json!({"item": null})] {
            assert_eq!(request("ui.help", &params, 0), Verdict::Run { change: false }, "{params}");
        }
        for item in ["about", "updates", "shortcuts", "report", "crashes", "docs", "messages", "install_cli", ""] {
            assert!(matches!(request("ui.help", &json!({"item": item}), 0), Verdict::Refuse(_)), "{item}");
        }
        for item in [json!(false), json!(0), json!([]), json!({})] {
            assert!(matches!(request("ui.help", &json!({"item": item}), 0), Verdict::Refuse(_)), "{item}");
        }
    }

    #[test]
    fn the_mcp_servers_own_pictures_need_no_question() {
        let scratch = json!({"path": "/tmp/solidcraft-mcp-41-a3/shot-1.png", "allow_paths": ["/tmp/solidcraft-mcp-41-a3"]});
        assert_eq!(request("ui.screenshot", &scratch, 0), Verdict::Run { change: false });
        let elsewhere = json!({"path": "/home/u/Desktop/shot.png", "allow_paths": ["/tmp/solidcraft-mcp-41-a3", "/home/u/Desktop"]});
        assert!(matches!(request("ui.screenshot", &elsewhere, 0), Verdict::Ask(_)));
        assert_eq!(request("ui.render", &json!({"width": 400}), 0), Verdict::Run { change: false });
    }

    /// A real `assembly.propagate` saves designs: it asks whatever the paths look like (a relative
    /// `root` included), in a batch and spelled in another case.
    #[test]
    fn a_real_propagation_always_asks() {
        for p in [
            json!({"path": "part.sc", "root": "designs", "dry_run": false}),
            json!({"path": "part.sc", "root": "/abs/designs", "dry_run": false}),
            json!({"path": "part", "root": ".", "dry_run": false}),
            json!({"path": "part.sc", "root": "designs", "dry_run": "false"}),
            json!({"path": "part.sc", "root": "designs", "dry_run": 0}),
            json!({"path": "part.sc", "dry_run": false}),
        ] {
            assert!(matches!(exec("assembly.propagate", p.clone()), Verdict::Ask(a) if a.contains("save")), "{p}");
            assert!(matches!(exec("ASSEMBLY.Propagate", p.clone()), Verdict::Ask(_)), "{p}");
            let batch = json!({"commands": [{"command": "solid.box"}, {"command": "assembly.propagate", "params": p}]});
            assert!(matches!(request("engine.batch", &batch, 0), Verdict::Ask(_)), "{p}");
        }
        let Verdict::Ask(question) = exec("assembly.propagate", json!({"path": "part.sc", "root": "designs", "dry_run": false})) else {
            panic!("a real propagation asks")
        };
        assert!(question.contains("part.sc") && question.contains("designs"), "{question}");
    }

    /// `root` and `.sc` name files: a dry run (explicit or by default) and the link commands ask
    /// naming the folder, and the other commands that carry a `root` keyword are not stopped.
    #[test]
    fn the_link_commands_name_the_folder_they_read() {
        for p in [
            json!({"path": "part.sc", "root": "designs", "dry_run": true}),
            json!({"path": "part.sc", "root": "/abs/designs"}),
            json!({"path": "part.sc", "root": "designs", "dry_run": null}),
        ] {
            assert!(matches!(exec("assembly.propagate", p.clone()), Verdict::Ask(a) if a.contains("designs") && !a.contains("save")), "{p}");
        }
        assert!(matches!(exec("inspect.where_used", json!({"path": "part.sc", "root": "designs"})), Verdict::Ask(a) if a.contains("designs")));
        assert!(
            matches!(exec("inspect.where_used", json!({"path": "part.sc", "root": "/abs/designs"})), Verdict::Ask(a) if a.contains("/abs/designs"))
        );
        // A `.sc` path names a file in a command whose `path` is ambiguous.
        assert!(matches!(exec("solid.box", json!({"path": "part.sc"})), Verdict::Ask(a) if a.contains("part.sc")));
        // A weld's `root` is a keyword, not a folder.
        assert_eq!(exec("weld.create", json!({"root": "melt_through"})), Verdict::Run { change: true });
    }

    /// "Always allow" for a dry run is not an answer for a real run: the two have their own keys,
    /// alone and in a batch, and the real run keeps asking.
    #[test]
    fn always_allow_for_a_dry_run_does_not_cover_a_real_run() {
        solidcraft_engine_app::install();
        let dry = json!({"command": "assembly.propagate", "params": {"path": "part.sc", "root": "designs", "dry_run": true}});
        let default = json!({"command": "assembly.propagate", "params": {"path": "part.sc", "root": "designs"}});
        let real = json!({"command": "assembly.propagate", "params": {"path": "part.sc", "root": "designs", "dry_run": false}});
        let spelled = json!({"id": " ASSEMBLY.PROPAGATE ", "params": {"path": "part.sc", "root": "designs", "dry_run": false}});
        assert_eq!(tool_key("engine.execute", &dry), "assembly.propagate");
        assert_eq!(tool_key("engine.execute", &default), "assembly.propagate");
        assert_ne!(tool_key("engine.execute", &real), "assembly.propagate");
        assert_eq!(tool_key("engine.execute", &real), tool_key("engine.execute", &spelled));
        assert_eq!(asking_keys("engine.execute", &dry, 0), ["assembly.propagate"]);
        assert_eq!(asking_keys("engine.execute", &real, 0), [PROPAGATE_WRITE_KEY]);
        let batch = |step: &Value| json!({"commands": [{"command": "solid.box"}, step.clone()]});
        assert_eq!(asking_keys("engine.batch", &batch(&dry), 0), ["assembly.propagate"]);
        assert_eq!(asking_keys("engine.batch", &batch(&real), 0), [PROPAGATE_WRITE_KEY]);
        // What a remembered dry run covers: the keys of the requests that ask. The real run's
        // key is not among them, so it is still asked about.
        let remembered = asking_keys("engine.execute", &dry, 0);
        for step in [&real, &spelled] {
            let needed = asking_keys("engine.execute", step, 0);
            assert!(!needed.iter().all(|k| remembered.contains(k)), "{step}");
            let needed = asking_keys("engine.batch", &batch(step), 0);
            assert!(!needed.iter().all(|k| remembered.contains(k)), "{step}");
        }
        // The command itself is judged the same way whatever was remembered.
        assert!(matches!(request("engine.execute", &real, 0), Verdict::Ask(_)));
    }

    /// #36103 review: "Always allow" for an export is not an answer for one that also reads a
    /// slicer project and copies its print settings into the file: the two have their own keys,
    /// alone and in a batch, and the question names the file read and the file written, whatever
    /// the preset's name looks like.
    #[test]
    fn always_allow_for_an_export_does_not_cover_one_that_reads_a_preset() {
        crate::i18n::install();
        solidcraft_engine_app::install();
        for id in ["file.export_3mf", "file.save_mesh"] {
            let step = |params: Value| json!({"command": id, "params": params});
            let with_preset = format!("{id} (reads a preset)");
            for plain in [json!({"path": "out.3mf"}), json!({"path": "out.3mf", "preset": null})] {
                assert_eq!(asking_keys("engine.execute", &step(plain.clone()), 0), [id], "{plain}");
            }
            for preset in ["mine.3mf", "/home/u/projects/mine.3mf", "mine"] {
                let params = json!({"path": "out.3mf", "preset": preset});
                assert_eq!(asking_keys("engine.execute", &step(params.clone()), 0), [with_preset.as_str()], "{params}");
                let batch = json!({"commands": [step(json!({"path": "plain.3mf"})), step(params.clone())]});
                assert_eq!(asking_keys("engine.batch", &batch, 0), [id, with_preset.as_str()], "{params}");
                assert!(
                    matches!(exec(id, params.clone()), Verdict::Ask(q) if q.contains("write out.3mf") && q.contains(&format!("read from {preset}"))),
                    "{params}"
                );
            }
            let spelled = json!({"id": format!(" {} ", id.to_uppercase()), "params": {"path": "out.3mf", "preset": "mine.3mf"}});
            assert_eq!(tool_key("engine.execute", &spelled), with_preset);
        }
    }

    /// #36103 review: the question about a preset shows both names whole, so two files of one deep
    /// folder are told apart. They were cut at 200 characters, before the files' own names. A name that
    /// can't be shown whole is refused, alone and as a step of a batch, instead of shown without a part.
    #[test]
    fn the_question_about_a_preset_shows_both_names_whole_or_refuses() {
        crate::i18n::install();
        solidcraft_engine_app::install();
        let folder = format!("/home/u/{}", "deep folder/".repeat(20));
        for id in ["file.export_3mf", "file.save_mesh"] {
            let export = |path: &str, preset: &str| exec(id, json!({"path": path, "preset": preset}));
            for (out, preset) in [("a.3mf", "mine.3mf"), ("a.3mf", "theirs.3mf"), ("b.3mf", "mine.3mf")] {
                let (out, preset) = (format!("{folder}{out}"), format!("{folder}{preset}"));
                let Verdict::Ask(question) = export(&out, &preset) else { panic!("a write asks") };
                assert!(question.contains(&format!("write {out}, with the print settings read from {preset}")), "{question}");
            }
            let edge = "x".repeat(LONGEST_SHOWN_PATH);
            assert!(matches!(export("a.3mf", &edge), Verdict::Ask(question) if question.contains(&edge)));
            for unshown in [format!("{edge}x"), "mi\u{8}ne.3mf".to_string()] {
                for (path, preset, key) in [(unshown.as_str(), "mine.3mf", "path"), ("a.3mf", unshown.as_str(), "preset")] {
                    assert!(matches!(export(path, preset), Verdict::Refuse(why) if why.contains(&format!("`{key}`"))), "{id} {key}");
                    let step = json!({"command": id, "params": {"path": path, "preset": preset}});
                    let batch = request("engine.batch", &json!({"commands": [step]}), 0);
                    assert!(matches!(batch, Verdict::Refuse(_)), "{batch:?}");
                }
            }
        }
    }

    /// (#34951) A send reads the print settings of a project too, so its question names the project, the
    /// slicer, and the folder the file is kept in when it is given one, and "Always allow" for a plain
    /// send does not cover it. A name that can't be shown whole is refused, the folder's as well.
    #[test]
    fn a_send_that_reads_a_preset_names_the_project_and_the_slicer() {
        crate::i18n::install();
        solidcraft_engine_app::install();
        let id = "file.send_to_slicer";
        let key = |params: &Value| asking_keys("engine.execute", &json!({"command": id, "params": params}), 0);
        let plain = json!({"slicer": "orca"});
        assert_eq!(key(&plain), [id]);
        for (folder, says) in [
            (None, "write a file with the print settings read from mine.3mf"),
            (Some("prints"), "write prints, with the print settings read from mine.3mf"),
        ] {
            let mut params = json!({"slicer": "orca", "preset": "mine.3mf"});
            if let Some(folder) = folder {
                params["copy_to"] = json!(folder);
            }
            assert_eq!(key(&params), ["file.send_to_slicer (reads a preset)"]);
            let Verdict::Ask(question) = exec(id, params) else { panic!("a send asks") };
            assert!(question.contains(says) && question.ends_with("send to orca"), "{question}");
        }
        let unshown = "x".repeat(LONGEST_SHOWN_PATH + 1);
        for (params, named) in [
            (json!({"slicer": "orca", "preset": unshown}), "`preset`"),
            (json!({"slicer": "orca", "preset": "mine.3mf", "copy_to": unshown}), "`copy_to`"),
        ] {
            assert!(matches!(exec(id, params), Verdict::Refuse(why) if why.contains(named)), "{named}");
        }
    }

    /// #36103 review: a user who approves each change by hand was asked about a send's files without
    /// the slicer it starts, for a send alone and for one among the steps of a batch.
    #[test]
    fn a_send_approved_by_hand_names_the_slicer_it_starts() {
        crate::i18n::install();
        solidcraft_engine_app::install();
        for (command, params, files) in [
            ("file.send_to_slicer", json!({"slicer": "orca", "preset": "mine.3mf", "copy_to": "prints"}), "write prints"),
            ("file.send_to_slicer", json!({"slicer": "orca", "preset": "mine.3mf"}), "write a file"),
            ("file.save_mesh", json!({"slicer": "orca", "preset": "mine.3mf", "path": "out.3mf"}), "write out.3mf"),
        ] {
            let send = json!({"command": command, "params": params});
            let said = describe("engine.execute", &send);
            assert!(said.starts_with(&format!("{command}: {files}")) && said.contains("mine.3mf"), "{said}");
            assert!(said.ends_with(", send to orca"), "{said}");
            assert!(matches!(request("engine.execute", &send, 0), Verdict::Ask(asked) if asked == said), "{said}");
            let batch = json!({"commands": [{"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}, send]});
            assert_eq!(describe("engine.batch", &batch), format!("batch: solid.box; {said}"));
            let by_hand = by_hand("batch: edit.undo".into(), "engine.batch", &batch, Reach::OwnFiles, false);
            assert_eq!(by_hand, format!("batch: edit.undo; and the changes solid.box, {said}"));
        }
    }

    /// #36103 review: only the commands that read a `preset` get the question about it. Another
    /// file command given one by mistake is still asked about by what it does use, its folder.
    #[test]
    fn a_preset_given_to_another_command_leaves_its_question_alone() {
        crate::i18n::install();
        solidcraft_engine_app::install();
        let ask = |params: Value| match exec("file.locks", params) {
            Verdict::Ask(question) => question,
            other => panic!("{other:?}"),
        };
        let plain = ask(json!({"folder": "/allowed/designs"}));
        assert!(plain.contains("/allowed/designs"), "{plain}");
        let params = json!({"folder": "/allowed/designs", "preset": "mine.3mf"});
        let given = ask(params.clone());
        assert!(given.starts_with(&plain) && !given.contains("print settings"), "{given}");
        assert_eq!(asking_keys("engine.execute", &json!({"command": "file.locks", "params": params}), 0), ["file.locks"]);
    }

    /// #36103 review: the card shows the whole question of a batch that reads presets. It took the
    /// text after `batch: ` for a list of command names, cut it at the commas and kept three
    /// pieces, so of four presets the last two were not shown to the user who was asked.
    #[test]
    fn the_card_of_a_batch_shows_every_preset_it_reads() {
        solidcraft_engine_app::install();
        crate::i18n::install();
        let step = |i: usize| json!({"command": "file.export_3mf", "params": {"path": format!("out{i}.3mf"), "preset": format!("mine{i}.3mf")}});
        let Verdict::Ask(question) = request("engine.batch", &json!({"commands": (0..4).map(step).collect::<Vec<_>>()}), 0) else {
            panic!("a batch that writes files asks");
        };
        let shown = crate::agent_label::card_title(solidcraft_ui_text::Locale::for_language("en"), &question);
        for i in 0..4 {
            assert!(shown.contains(&format!("write out{i}.3mf, with the print settings read from mine{i}.3mf")), "{shown}");
        }
    }

    /// #36103 review: one answer lets a whole batch run, so its question names every file a step
    /// reads settings from, wherever the step is, and says how many steps it leaves out. Before, it
    /// named the first six and left the rest out without a word.
    #[test]
    fn a_batch_names_every_preset_it_reads_and_counts_what_it_leaves_out() {
        crate::i18n::install();
        solidcraft_engine_app::install();
        let plain = |i: usize| json!({"command": "file.export_3mf", "params": {"path": format!("out{i}.3mf")}});
        let into = |i: usize| json!({"command": "File.Export_3MF", "params": {"path": format!("into{i}.3mf"), "preset": format!("mine{i}.3mf")}});
        let ask = |steps: Vec<Value>| match request("engine.batch", &json!({"commands": steps}), 0) {
            Verdict::Ask(question) => question,
            other => panic!("{other:?}"),
        };
        let mut steps: Vec<Value> = (0..8).map(plain).collect();
        steps.insert(7, into(1));
        steps.push(into(2));
        let question = ask(steps);
        for i in [1, 2] {
            assert!(question.contains(&format!("write into{i}.3mf, with the print settings read from mine{i}.3mf")), "{question}");
        }
        assert!(question.contains("out5.3mf") && !question.contains("out6.3mf") && question.ends_with("; and 2 more"), "{question}");
        let six = ask((0..6).map(plain).collect());
        assert!(six.contains("out5.3mf") && !six.contains("more"), "{six}");
    }

    /// Closing a design and throwing away its unsaved changes asks every agent, an agent program
    /// too, alone or as a batch step, under a key of its own: "Always allow" for a plain close
    /// never covers it. A plain close is judged as before.
    #[test]
    fn closing_with_discard_asks_every_agent_under_its_own_key() {
        solidcraft_engine_app::install();
        let close = |p: Value| json!({"command": "document.close", "params": p});
        for reach in [Reach::AppOnly, Reach::OwnFiles] {
            for p in [json!({"discard": true}), json!({"document_id": "a", "discard": true}), json!({"discard": "yes"})] {
                let verdict = request_as("engine.execute", &close(p.clone()), 5, reach);
                assert!(matches!(verdict, Verdict::Ask(ref a) if a.contains("throw away")), "{reach:?} {p}: {verdict:?}");
                assert_eq!(asking_keys_as("engine.execute", &close(p.clone()), 5, reach), [CLOSE_DISCARD_KEY], "{reach:?} {p}");
            }
            let batch = json!({"commands": [{"command": "solid.box"}, close(json!({"discard": true}))]});
            assert!(matches!(request_as("engine.batch", &batch, 5, reach), Verdict::Ask(_)), "{reach:?}");
            assert_eq!(asking_keys_as("engine.batch", &batch, 5, reach), [CLOSE_DISCARD_KEY], "{reach:?}");
        }
        for p in [json!({}), json!({"discard": false}), json!({"discard": null})] {
            assert_eq!(tool_key("engine.execute", &close(p.clone())), "document.close", "{p}");
            assert!(matches!(request("engine.execute", &close(p.clone()), 5), Verdict::Ask(_)), "{p}");
            assert_eq!(request_as("engine.execute", &close(p.clone()), 5, Reach::OwnFiles), Verdict::Run { change: true }, "{p}");
        }
        let spelled = json!({"id": " DOCUMENT.CLOSE ", "params": {"discard": true}});
        assert_eq!(tool_key("engine.execute", &spelled), CLOSE_DISCARD_KEY);
    }

    /// A command that puts another design in the tab asks every agent while the design there has
    /// unsaved changes (#37034), under a key of its own; without changes, or where it opens a tab
    /// instead (#42238), it is judged as before.
    #[test]
    fn replacing_unsaved_changes_asks_every_agent_under_its_own_key() {
        solidcraft_engine_app::install();
        crate::i18n::install();
        let exec = |id: &str, p: &Value| json!({"command": id, "params": p});
        for reach in [Reach::AppOnly, Reach::OwnFiles] {
            let (id, p) = ("file.revert_saved", json!({}));
            let verdict = request_on("engine.execute", &exec(id, &p), 5, reach, true);
            assert!(matches!(verdict, Verdict::Ask(ref a) if a.contains(id) && a.contains("throw away")), "{reach:?} {id} {p}: {verdict:?}");
            assert_eq!(asking_keys_on("engine.execute", &exec(id, &p), 5, reach, true), [format!("{id} (discard)")], "{reach:?} {p}");
            let batch = json!({"commands": [{"command": "solid.box"}, exec(id, &p)]});
            assert!(matches!(request_on("engine.batch", &batch, 5, reach, true), Verdict::Ask(_)), "{reach:?} {id} {p}");
            assert_eq!(asking_keys_on("engine.batch", &batch, 5, reach, true), [format!("{id} (discard)")], "{reach:?} {p}");
            // Nothing to lose, or nothing replaced: as before.
            for (id, p, unsaved) in [
                ("file.new", json!({}), false),
                ("file.new", json!({"new_tab": true}), true),
                ("file.new", json!({}), true),
                ("file.new", json!({"name": "Next", "new_tab": false}), true),
                ("doc.recover", json!({"id": "1"}), true),
            ] {
                let verdict = request_on("engine.execute", &exec(id, &p), 5, reach, unsaved);
                assert_eq!(verdict, request_as("engine.execute", &exec(id, &p), 5, reach), "{reach:?} {id} {p}");
                assert!(!matches!(verdict, Verdict::Ask(ref a) if a.contains("throw away")), "{reach:?} {p}: {verdict:?}");
                assert_eq!(asking_keys_on("engine.execute", &exec(id, &p), 5, reach, unsaved), [id], "{reach:?} {p}");
            }
        }
        assert_eq!(request_on("engine.execute", &exec("file.new", &json!({})), 5, Reach::OwnFiles, false), Verdict::Run { change: true });
    }
}
