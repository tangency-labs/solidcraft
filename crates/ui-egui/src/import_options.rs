//! A file's import options, asked before it is opened or inserted from the window.
//!
//! The format table (`solidcraft_engine::io::formats`) lists each format's import options, every
//! one a parameter of `doc.open` and of the matching `file.insert_*` command. When a person opens,
//! inserts or drops a file whose format has options shown here, a small dialog lists them, one row
//! each, at the values the import would use anyway (the table's default, or what Preferences
//! chose, such as a FreeCAD file's history). Open (or Insert) imports with the values changed in
//! the dialog; Cancel, Esc or the close button imports nothing. A file whose format has none goes
//! straight in, as before. Preferences > General > Dialogs "Ask for a file's import options"
//! turns the dialog off, which keeps the import as it was before the dialog existed.
//!
//! The up axis (`up`) is asked here only for a format with no stand-up offer after the import
//! (glTF and inserted point clouds). After a STEP, IGES, FreeCAD or Rhino file is in, the
//! stand-up offer ([`crate::stand_up::offered_for`]) sees how its bodies lie, gives the exporter's
//! reason, remembers an answer per file and turns the whole component in one undoable step, while
//! an `up` sent with the import would skip that offer: asking it before the file is read, without
//! seeing it, would ask the same question twice in two ways.
//!
//! Insert Point Cloud also asks for the reader's limit, unit and up axis. These are specific
//! to insertion and shared with Reload, so they live outside the general open options.
//!
//! A KiCad board is asked here too: the components, copper, solder mask, silkscreen, board colour
//! and thickness (starting at the board's own, read from its file) and whether the board is a solid
//! or a mesh. A board always asks, whatever the preference says: it had its own window before the
//! preference existed, and turning the preference off must not take its choices away. A board
//! opened, or dropped into a design, opens as a design of its own, as it always has (`doc.open`
//! reads boards); a board chosen with Insert PCB goes into the design being worked in instead,
//! beside the window, which is the same board component linked to the same file.
//!
//! Only interactive entry points ask ([`crate::file_load::begin`]): a script, the control channel
//! or MCP calls the commands with their own options and never meets this dialog.

use serde_json::{Map, Value, json};
use solidcraft_engine::io::formats::{self, ImportTarget, OptionKind, OptionSpec};

use crate::{SolveApp, file_load, ui_kit};

pub(crate) mod cloud;

/// Whether the dialog leaves `param` out for `path` because something else asks it: the up axis
/// of a file the stand-up offer turns after the import (see the module docs).
fn asked_elsewhere(path: &str, param: &str) -> bool {
    param == "up" && crate::stand_up::offered_for(path)
}

/// One option's value, as its row edits it.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Bool(bool),
    /// An index into the option's choices.
    Choice(usize),
    Text(String),
    Number(f64),
    /// sRGB.
    Color([u8; 3]),
}

/// One option of the format, its value now and the value the import would use without the dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub param: &'static str,
    pub value: Choice,
    pub initial: Choice,
}

/// The values of a format's options shown in a window.
#[derive(Clone, Debug, PartialEq)]
pub struct Values {
    /// The format table's row id.
    pub format: &'static str,
    pub fields: Vec<Field>,
}

impl Values {
    /// The options of the format of `path` shown here, leaving out `skip` and the options asked
    /// elsewhere, each at the value the import would use: what `preferred` names for it, else the
    /// file's own value (a KiCad board's thickness), else the table's default. `None` when the
    /// format has no import row.
    pub fn for_path(path: &str, skip: &[&str], preferred: &Map<String, Value>) -> Option<Values> {
        let spec = formats::import_for_path(path)?;
        let import = spec.import.as_ref()?;
        let fields = import
            .options
            .iter()
            .filter(|o| !asked_elsewhere(path, o.param) && !skip.contains(&o.param))
            .map(|o| {
                let initial = start(o, path, preferred);
                Field { param: o.param, value: initial.clone(), initial }
            })
            .collect();
        Some(Values { format: spec.id, fields })
    }

    /// The command parameters of the options changed from the value the import would use anyway:
    /// an untouched dialog imports exactly as the file did before it existed.
    pub fn params(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for f in self.fields.iter().filter(|f| self.applies(f.param)) {
            if f.value != f.initial
                && let Some(spec) = self.spec(f.param)
                && let Some(v) = to_json(spec, &f.value)
            {
                out.insert(f.param.into(), v);
            }
        }
        out
    }

    /// [`Self::params`], plus each shown value the import of `path` would no longer use by itself
    /// now that `preferred` (the preferences when the answer comes) names another: a preference
    /// changed while the question waited (a FreeCAD file's history) does not override what was
    /// shown. A value read from the file (a board's thickness) is the import's own, so an
    /// untouched board still sends nothing.
    pub fn params_now(&self, path: &str, preferred: &Map<String, Value>) -> Map<String, Value> {
        let mut out = self.params();
        for f in self.fields.iter().filter(|f| self.applies(f.param)) {
            if let Some(spec) = self.spec(f.param)
                && start(spec, path, preferred) != f.value
                && let Some(v) = to_json(spec, &f.value)
            {
                out.insert(f.param.into(), v);
            }
        }
        out
    }

    /// Whether the option is ticked.
    fn on(&self, param: &str) -> bool {
        self.fields.iter().any(|f| f.param == param && f.value == Choice::Bool(true))
    }

    /// Whether the row for `param` can be changed: GD&T goes onto the bodies of the design the file
    /// is read into, and a file saved as separate files has none there.
    fn applies(&self, param: &str) -> bool {
        param != "pmi" || !self.on("split_to_files")
    }

    fn spec(&self, param: &str) -> Option<&'static OptionSpec> {
        formats::find(self.format)?.import.as_ref()?.options.iter().find(|o| o.param == param)
    }
}

/// The value the import of `path` uses for an option by itself: what `preferred` names, else the
/// file's own value (a KiCad board's thickness), else the table's default.
fn start(o: &OptionSpec, path: &str, preferred: &Map<String, Value>) -> Choice {
    preferred.get(o.param).and_then(|v| parse(o, v)).or_else(|| from_file(o, path)).unwrap_or_else(|| default(o))
}

/// The table's default for an option.
fn default(o: &OptionSpec) -> Choice {
    match &o.kind {
        OptionKind::Bool { default } => Choice::Bool(*default),
        OptionKind::Choice { choices, default } => Choice::Choice((*default).min(choices.len().saturating_sub(1))),
        OptionKind::Text { default, .. } => Choice::Text((*default).to_string()),
        OptionKind::Number { default, .. } => Choice::Number(*default),
        OptionKind::Color { default } => Choice::Color(*default),
    }
}

/// The option's value in the file at `path`, for an option the command reads from the file when
/// it is not given one; `None` when the file names none (or cannot be read).
fn from_file(o: &OptionSpec, path: &str) -> Option<Choice> {
    match &o.kind {
        OptionKind::Number { min, max, from_file: Some(read), .. } => {
            read(path).filter(|n| n.is_finite() && (*min..=*max).contains(n)).map(Choice::Number)
        }
        _ => None,
    }
}

/// `#rrggbb` (or `rrggbb`) as sRGB bytes.
fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let byte = |i: usize| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok());
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// A command parameter's value as the option's row holds it; `None` when it is not one of its values.
fn parse(o: &OptionSpec, v: &Value) -> Option<Choice> {
    match &o.kind {
        OptionKind::Bool { .. } => v.as_bool().map(Choice::Bool),
        OptionKind::Choice { choices, .. } => {
            let s = v.as_str()?;
            choices.iter().position(|(value, _)| *value == s).map(Choice::Choice)
        }
        OptionKind::Text { .. } => v.as_str().map(|s| Choice::Text(s.to_string())),
        OptionKind::Number { min, max, .. } => v.as_f64().filter(|n| n.is_finite() && (*min..=*max).contains(n)).map(Choice::Number),
        OptionKind::Color { .. } => v.as_str().and_then(parse_hex).map(Choice::Color),
    }
}

/// Hover text for a row: what the option does. Text fields already hover their hint.
fn option_hover_help(param: &str) -> Option<&'static str> {
    Some(match param {
        "names" => tr!("import_options.names_help"),
        "pmi" => tr!("import_options.pmi_help"),
        "split_to_files" => tr!("import_options.split_to_files_help"),
        "structure" => tr!("import_options.structure_help"),
        _ => return None,
    })
}

/// The command parameter for a row's value.
fn to_json(o: &OptionSpec, v: &Choice) -> Option<Value> {
    match (&o.kind, v) {
        (OptionKind::Bool { .. }, Choice::Bool(b)) => Some(json!(b)),
        (OptionKind::Choice { choices, .. }, Choice::Choice(i)) => choices.get(*i).map(|(value, _)| json!(value)),
        (OptionKind::Text { .. }, Choice::Text(s)) => Some(json!(s)),
        (OptionKind::Number { min, max, .. }, Choice::Number(n)) if n.is_finite() => Some(json!(n.clamp(*min, *max))),
        (OptionKind::Color { .. }, Choice::Color([r, g, b])) => Some(json!(format!("#{r:02x}{g:02x}{b:02x}"))),
        _ => None,
    }
}

/// The rows of `values`, one per option, the control by the option's kind. Labels and choices are
/// the table's English, translated here. Each row publishes `import_options:<param>`; a choice's
/// items are the dropdown's `dialog:<label>:<choice>`.
pub fn option_rows(ui: &mut egui::Ui, values: &mut Values) {
    let format = values.format;
    let pmi_applies = values.applies("pmi");
    for field in &mut values.fields {
        let Some(spec) = formats::find(format).and_then(|f| f.import.as_ref()).and_then(|i| i.options.iter().find(|o| o.param == field.param)) else {
            continue;
        };
        let handle = format!("import_options:{}", field.param);
        let help = option_hover_help(field.param);
        let mut response = match (&spec.kind, &mut field.value) {
            (OptionKind::Bool { .. }, Choice::Bool(_)) if field.param == "pmi" && !pmi_applies => {
                use ui_kit::BackingTooltipExt as _;
                let mut off = false;
                ui.add_enabled_ui(false, |ui| ui_kit::checkbox(ui, solidcraft_ui_text::tr_label(spec.label), &mut off))
                    .inner
                    .backing_on_disabled_hover_text(tr!("import_options.pmi_split"))
            }
            (OptionKind::Bool { .. }, Choice::Bool(on)) => ui_kit::checkbox(ui, solidcraft_ui_text::tr_label(spec.label), on),
            (OptionKind::Choice { choices, .. }, Choice::Choice(index)) => {
                let labels: Vec<&str> = choices.iter().map(|(_, label)| *label).collect();
                let mut add = |ui: &mut egui::Ui| ui_kit::choice_row(ui, spec.label, &handle, index, &labels);
                match help {
                    Some(help) => ui_kit::with_row_label_tooltip(ui, help, add),
                    None => add(ui),
                }
            }
            (OptionKind::Text { hint, .. }, Choice::Text(text)) => {
                ui_kit::row(ui, spec.label, |ui| ui_kit::text_field_reserving(ui, text, hint, 0.0).1)
            }
            (OptionKind::Number { min, max, unit, .. }, Choice::Number(n)) => {
                let suffix = if unit.is_empty() { String::new() } else { format!(" {unit}") };
                ui_kit::row(ui, spec.label, |ui| ui_kit::number_field(ui, n, *min..=*max, 0.1, &suffix))
            }
            // The kit's colour button and its picker, as the Appearance dialog's.
            (OptionKind::Color { .. }, Choice::Color(rgb)) => ui_kit::row(ui, spec.label, |ui| ui_kit::color_field(ui, rgb)),
            _ => continue,
        };
        if let Some(help) = help {
            use ui_kit::BackingTooltipExt as _;
            response = response.backing_on_hover_text(help);
        }
        crate::scenario::publish_handle(&handle, response.rect.center());
    }
}

/// A file waiting for its import options.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub path: String,
    /// Insert it into the design (else open it as a new design).
    pub insert: bool,
    pub values: Values,
    pub(crate) cloud: Option<cloud::CloudOptions>,
    /// The tab shown when the question was asked: an insert lands in that design, not in one
    /// shown by the time the answer comes. `None` for an open.
    pub tab: Option<u64>,
    /// The file's place in a pick of several files, which opens them in order.
    pub picked: Option<Picked>,
}

/// Which files of a pick of several ([`Pick`]) an answer is for.
#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    pick: u64,
    files: Vec<usize>,
}

/// One file of a [`Pick`].
enum PickedFile {
    /// Waiting for its answer.
    Asked,
    Ready(Box<file_load::Request>),
    /// Its question was given up: it does not open.
    Cancelled,
    /// An importer plugin's form took it, and opens it itself.
    Elsewhere,
}

/// Several files picked in one File > Open. Each asks what it asks when picked alone; a file opens
/// once every file before it is answered, so they open in the order picked: the first as a single
/// pick does (taking the empty start tab, else in a tab after the one shown) and each later one in
/// a tab of its own after it.
pub(crate) struct Pick {
    id: u64,
    files: Vec<PickedFile>,
    /// How many of `files`, from the first, have been opened or given up.
    done: usize,
    /// The place of the next file's tab, once one has opened.
    next_at: Option<usize>,
}

/// Open the files picked together in File > Open ([`Pick`]). STL and OBJ files state no unit and
/// share one question, as in Insert Mesh. An importer plugin's form is shown for the first file
/// only: a second one for the same form would replace it, so later files it takes go straight in.
pub(crate) fn open_several(app: &mut SolveApp, paths: Vec<String>) {
    let id = app.open_picks.last().map_or(0, |p| p.id.wrapping_add(1));
    let mut files = Vec::with_capacity(paths.len());
    let mut meshes = Vec::new();
    let mut prompts = Vec::new();
    for (i, path) in paths.into_iter().enumerate() {
        if i == 0 && crate::plugin_menu::offer_import(app, &path) {
            files.push(PickedFile::Elsewhere);
            continue;
        }
        let plugin = solidcraft_engine::cmd::runs_plugin_importer(&app.session, "doc.open", &json!({"path": path}));
        if !plugin && crate::mesh_units::needs_unit(&path) {
            if meshes.is_empty() {
                // Asked where the first of them stands among the questions.
                prompts.push(None);
            }
            meshes.push((i, path));
            files.push(PickedFile::Asked);
        } else if !plugin && let Some(mut ask) = question(app, &path, false, false) {
            ask.picked = Some(Picked { pick: id, files: vec![i] });
            prompts.push(Some(Prompt::Options(ask)));
            files.push(PickedFile::Asked);
        } else {
            files.push(PickedFile::Ready(Box::new(file_load::open_request(app, &path))));
        }
    }
    let (at, meshes): (Vec<usize>, Vec<String>) = meshes.into_iter().unzip();
    let mut units = crate::mesh_units::question(meshes, Picked { pick: id, files: at });
    app.open_picks.push(Pick { id, files, done: 0, next_at: None });
    for prompt in prompts {
        if let Some(prompt) = prompt.or_else(|| units.take().map(Prompt::Mesh)) {
            enqueue(app, prompt);
        }
    }
    open_ready(app, id);
}

/// The answer to a question about files of a pick: the requests that open them, in the order of
/// `picked`, or none when it was given up.
pub(crate) fn answered(app: &mut SolveApp, picked: &Picked, requests: Vec<file_load::Request>) {
    if let Some(pick) = app.open_picks.iter_mut().find(|p| p.id == picked.pick) {
        let mut requests = requests.into_iter();
        for i in &picked.files {
            if let Some(file) = pick.files.get_mut(*i) {
                *file = requests.next().map_or(PickedFile::Cancelled, |r| PickedFile::Ready(Box::new(r)));
            }
        }
    }
    open_ready(app, picked.pick);
}

/// Open the files of pick `id` that no unanswered file stands before.
fn open_ready(app: &mut SolveApp, id: u64) {
    let Some(i) = app.open_picks.iter().position(|p| p.id == id) else { return };
    let mut pick = app.open_picks.remove(i);
    while let Some(file) = pick.files.get_mut(pick.done) {
        let request = match std::mem::replace(file, PickedFile::Cancelled) {
            PickedFile::Asked => {
                *file = PickedFile::Asked;
                app.open_picks.insert(i, pick);
                return;
            }
            PickedFile::Cancelled => None,
            PickedFile::Elsewhere => Some(None),
            PickedFile::Ready(request) => Some(Some(request)),
        };
        pick.done += 1;
        let Some(request) = request else { continue };
        let first_at = app.docs.active + usize::from(!crate::documents::can_replace_blank_on_adopt(app));
        let at = pick.next_at.replace(pick.next_at.unwrap_or(first_at).saturating_add(1));
        if let Some(mut request) = request {
            request.new_tab_at = at;
            if let Err(error) = file_load::begin_request(app, *request) {
                app.set_localized_status(error, true);
            }
        }
    }
}

/// Both kinds of import dialog share the same queue so a mixed drop asks in file order.
pub(crate) enum Prompt {
    Mesh(crate::mesh_units::Ask),
    Options(Ask),
}

pub(crate) fn enqueue(app: &mut SolveApp, prompt: Prompt) {
    app.import_options_waiting.push_back(prompt);
    next_prompt(app);
}

/// Show the next file only when neither dialog is active.
fn next_prompt(app: &mut SolveApp) {
    if app.import_options.is_some() || app.mesh_units.is_some() {
        return;
    }
    match app.import_options_waiting.pop_front() {
        Some(Prompt::Mesh(ask)) => app.mesh_units = Some(ask),
        Some(Prompt::Options(ask)) => app.import_options = Some(ask),
        None => {}
    }
}

/// Ask for the import options of `path` before it is opened or inserted. Returns whether the file
/// was held for the answer (the caller then stops: the dialog starts the import itself). A file
/// whose format shows no options here goes on at once, and so does every file but a KiCad board
/// while the preference is off (see the module docs). A file asked while another waits (several
/// dropped at once) waits its turn, and is asked once that one is answered.
pub fn ask(app: &mut SolveApp, path: &str, insert: bool) -> bool {
    ask_about(app, path, insert, false)
}

/// Ask a KiCad board's import options before Insert PCB inserts it into the design being worked
/// in: the same rows File → Open shows for the board, and the board goes in beside the window with
/// the values chosen, linked to its file as an opened one is. Returns whether the board was held
/// for the answer.
pub fn ask_board_insert(app: &mut SolveApp, path: &str) -> bool {
    ask_about(app, path, true, true)
}

/// Ask for `path`'s import options: an insert, or an open; `board_inserts`: a KiCad board is
/// inserted into the design being worked in rather than opened as a design of its own.
fn ask_about(app: &mut SolveApp, path: &str, insert: bool, board_inserts: bool) -> bool {
    let Some(ask) = question(app, path, insert, board_inserts) else { return false };
    enqueue(app, Prompt::Options(ask));
    true
}

/// The question [`ask_about`] asks, or `None` when `path` goes in without one.
fn question(app: &mut SolveApp, path: &str, insert: bool, board_inserts: bool) -> Option<Ask> {
    let target = formats::import_for_path(path).and_then(|f| f.import.as_ref()).map(|i| i.target)?;
    let board = target == ImportTarget::Kicad;
    if !app.preferences.ask_import_options && !board {
        return None;
    }
    let preferred = file_load::preferred_options(app, path);
    let values = Values::for_path(path, &[], &preferred)?;
    let cloud = (insert && target == ImportTarget::PointCloud).then(|| cloud::CloudOptions::insert(path));
    if values.fields.is_empty() && cloud.is_none() {
        return None;
    }
    // A board opened, or dropped into a design, opens as a design of its own (see the module
    // docs): only Insert PCB puts it into the design being worked in.
    let insert = insert && (board_inserts || !board);
    let tab = insert.then(|| app.docs.active_tab());
    Some(Ask { path: path.into(), insert, values, cloud, tab, picked: None })
}

/// The import the dialog's answer starts: the file with the options changed in it, and each shown
/// value the preferences would now change ([`Values::params_now`]); an insert into the design that
/// asked.
fn request(app: &SolveApp, ask: &Ask) -> file_load::Request {
    let kind = if ask.insert { file_load::Kind::Insert } else { file_load::Kind::Open };
    let mut request = file_load::Request::new(&ask.path, kind);
    request.options = ask.values.params_now(&ask.path, &file_load::preferred_options(app, &ask.path));
    if let Some(cloud) = &ask.cloud
        && let Some(mut params) = cloud.params()
        && let Some(defaults) = cloud::CloudOptions::insert(&ask.path).params()
    {
        params.retain(|name, value| defaults.get(name) != Some(value));
        request.options.extend(params);
    }
    // Only SolidCraft's own reader reads the GD&T, whichever reader the preferences name.
    if request.options.get("pmi") == Some(&json!(true)) {
        request.options.insert("reader".into(), json!("solidcraft"));
    }
    request.tab = ask.tab;
    // Insert PCB takes a board as it takes a board's fabrication files: one command, with the
    // picked file as its `set`.
    request.pcb = ask.insert && ask.values.format == "kicad";
    request
}

/// The dialog, while a file waits for its options. Enter imports, Esc cancels.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    // Advance at the start of a frame so the next dialog cannot see this one's answer.
    next_prompt(app);
    let Some(mut ask) = app.import_options.take() else { return };
    let file = std::path::Path::new(&ask.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| ask.path.clone());
    let format = formats::find(ask.values.format).map_or("", |f| solidcraft_ui_text::tr_label(f.label));
    let (title_id, ok) = if ask.insert { ("import_options.title_insert", "ui.insert") } else { ("import_options.title_open", "ui.open") };
    let title = solidcraft_ui_text::format(title_id, &[("format", format)]);
    let ok = solidcraft_ui_text::tr_by_id(ok);
    let cancel = tr!("ui.cancel");
    // The window widens so its longest label (a KiCad board's copper) is not cut short: the rows'
    // form publishes the width its label column needs beyond the design's (#10620), within the
    // screen.
    let t = solidcraft_theme::Tokens::get();
    let grow = egui::Id::unique("sc_import_options_label_grow");
    let extra = ctx.data(|d| d.get_temp::<f32>(grow)).unwrap_or(0.0);
    let width = (t.form_card_width * 1.5 + extra).min((ctx.content_rect().width() - t.space_24 * 2.0).max(t.form_card_width));
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_import_options"), "import", &title)
        .actions(ok, cancel, None)
        .cards(width / t.form_card_width)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, ask.cloud.as_ref().is_none_or(cloud::CloudOptions::valid), |ui| {
            ui_kit::scope_grow(ui, grow, t.form_card_width * 1.5 - t.space_24, |ui| {
                ui_kit::text(ui, &file, ui_kit::Text::Report("file", false));
                option_rows(ui, &mut ask.values);
                if let Some(cloud) = &mut ask.cloud {
                    cloud.rows(ui);
                }
            });
        });
    for (handle, key) in [("import_options:ok", "dialog:ok"), ("import_options:cancel", "dialog:cancel")] {
        if let Some(at) = crate::scenario::handle_at(key) {
            crate::scenario::publish_handle(handle, at);
        }
    }
    match action {
        ui_kit::Action::Ok if ask.cloud.as_ref().is_some_and(|c| !c.valid()) => {
            app.import_options = Some(ask);
            return;
        }
        ui_kit::Action::Ok => {
            let r = request(app, &ask);
            // A refused insert says why: the browser refuses a board whose design is gone, and the
            // request has no reply channel to carry it (#26309).
            if let Some(picked) = &ask.picked {
                answered(app, picked, vec![r]);
            } else if let Err(error) = file_load::begin_request(app, r) {
                app.set_localized_status(error, true);
            }
        }
        ui_kit::Action::None if !closed => {
            app.import_options = Some(ask);
            return;
        }
        // Esc gives this question up only: Home, drawn after this, must not close on it too.
        _ => {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if let Some(picked) = &ask.picked {
                answered(app, picked, Vec::new());
            }
        }
    }
    if !app.import_options_waiting.is_empty() {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_options_follow_the_reader_defaults_and_validate_before_reading() {
        let mut h = crate::scenario::Harness::new();
        for path in ["scan.xyz", "scan.pts", "scan.asc", "scan.ply", "scan.pcd", "scan.E57"] {
            let mut ask = question(&mut h.app, path, true, false).unwrap();
            assert!(request(&h.app, &ask).options.is_empty());
            let form = ask.cloud.as_mut().unwrap();
            let units = if path.ends_with(".E57") { "m" } else { "mm" };
            assert_eq!(Value::Object(form.params().unwrap()), json!({"units":units,"up":"z","max_points":solidcraft_engine::io::DEFAULT_MAX_POINTS}));
            for invalid in ["", "-1", "0", "1.5", "20000001"] {
                form.limit = invalid.into();
                assert!(!form.valid() && form.params().is_none());
            }
            form.limit = "4".into();
            assert_eq!(Value::Object(request(&h.app, &ask).options), json!({"max_points":4}));
        }
        assert!(question(&mut h.app, "scan.xyz", false, false).is_none());
        h.app.preferences.ask_import_options = false;
        assert!(question(&mut h.app, "scan.xyz", true, false).is_none());
        assert_eq!(cloud::summary(4, 0), "4 points retained");
        assert!(cloud::warning(&json!({"points":4,"source_points":4})).is_none());
    }

    #[test]
    fn cloud_options_can_be_cancelled_and_revised_from_the_browser() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1280,"height":720}));
        let set_limit = |h: &mut crate::scenario::Harness, n: &str| {
            h.step(&json!({"click":{"handle":"dialog:Point limit"}})).unwrap();
            h.step(&json!({"key":"A","cmd":true})).unwrap();
            h.step(&json!({"text":n})).unwrap();
            h.frames(2);
        };
        let path = h.dir.join("scan.xyz");
        let rows = (0..12).map(|x| format!("{x} {} {}\n", x % 3, 2 * x)).collect::<Vec<_>>().join("");
        std::fs::write(&path, rows).unwrap();
        h.step(&json!({"choose_file":"scan.xyz"})).unwrap();
        h.step(&json!({"start":"pointcloud.insert"})).unwrap();
        h.frames(4);
        assert!(h.app.file_load.idle() && h.app.import_options.is_some());
        h.step(&json!({"click":{"handle":"import_options:cancel"}})).unwrap();
        assert!(h.app.session.doc.point_clouds.is_empty() && h.app.file_load.idle());
        h.app.insert_path_async(&path.to_string_lossy());
        h.frames(4);
        set_limit(&mut h, "0");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.import_options.is_some() && h.app.file_load.idle());
        set_limit(&mut h, "4");
        h.step(&json!({"click":{"handle":"import_options:ok"}})).unwrap();
        h.settle();
        let cloud = &h.app.session.doc.point_clouds[0];
        assert_eq!((cloud.len(), cloud.source_points, cloud.max_points), (4, 12, Some(4)));
        assert!(h.app.status.as_ref().is_some_and(|s| s.0.contains("4 of 12")));
        let id = cloud.id;
        h.call("ui.resize", json!({"width":900,"height":600}));
        h.app.tree.cloud_panel = Some(crate::browser::CloudPanel::new(&h.app, id));
        h.frames(4);
        assert!(h.widget("4 of 12 points retained").is_some());
        assert!(h.widget(tr!("cloud_import.bounds")).is_some());
        let before = h.app.session.doc.clone();
        for accept in [false, true] {
            h.step(&json!({"widget":"Change import settings…"})).unwrap();
            h.frames(4);
            set_limit(&mut h, "12");
            for handle in ["import_options:units", "dialog:File Units:cm", "import_options:up", "dialog:File Up Axis:Y"] {
                h.step(&json!({"click":{"handle":handle}})).unwrap();
                h.frames(2);
            }
            let action = if accept { "dialog:ok" } else { "dialog:cancel" };
            h.step(&json!({"click":{"handle":action}})).unwrap();
            h.settle();
            if !accept {
                assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc));
            }
        }
        let cloud = &h.app.session.doc.point_clouds[0];
        assert_eq!((cloud.id, cloud.len(), cloud.source_points, cloud.max_points), (id, 12, 12, Some(12)));
        assert_eq!((cloud.units.as_str(), cloud.up.name()), ("cm", "y"));
        assert!(h.widget(tr!("cloud_import.bounds")).is_none());
    }

    #[test]
    fn values_start_at_the_defaults_or_the_preferred_value_and_send_only_changes() {
        let none = Map::new();
        let step = Values::for_path("part.STEP", &[], &none).expect("STEP imports");
        let params: Vec<&str> = step.fields.iter().map(|f| f.param).collect();
        assert_eq!(params, ["names", "pmi", "split_to_files", "split_folder", "structure"], "the up axis stays with the stand-up offer");
        assert!(step.params().is_empty(), "untouched, the import is as before");

        let mut solids = Map::new();
        solids.insert("history".into(), json!("solids"));
        let mut fc = Values::for_path("model.FCStd", &[], &solids).expect("FreeCAD imports");
        let history = fc.fields.iter_mut().find(|f| f.param == "history").expect("history is asked");
        assert_eq!(history.initial, Choice::Choice(1), "the preference's solids-only import is the starting value");
        history.value = Choice::Choice(0);
        assert_eq!(Value::Object(fc.params()), json!({"history": "features"}));

        for path in ["mesh.stl", "design.solidcraft", "cloud.ply", "notes.txt"] {
            assert!(Values::for_path(path, &[], &none).is_none_or(|v| v.fields.is_empty()), "{path} has nothing to ask");
        }
        // No stand-up offer follows a glTF import: its up axis is asked here, Y up first.
        for path in ["scene.glb", "scene.GLTF"] {
            let gltf = Values::for_path(path, &[], &none).expect("glTF imports");
            assert_eq!(gltf.fields, [Field { param: "up", value: Choice::Choice(0), initial: Choice::Choice(0) }], "{path}");
        }
        for path in ["part.igs", "model.FCStd", "shape.3dm"] {
            let v = Values::for_path(path, &[], &none).expect("imports");
            assert!(v.fields.iter().all(|f| f.param != "up"), "{path}: its up axis is the stand-up offer's");
            assert!(v.fields.iter().all(|f| f.param != "split_to_files"), "{path}: split is STEP only");
            assert!(v.fields.iter().all(|f| f.param != "structure"), "{path}: structure is STEP split only");
        }
        let board =
            Values::for_path("b.kicad_pcb", &["components", "copper", "silkscreen", "stackup", "holes", "color", "solder_mask"], &none).unwrap();
        assert_eq!(
            board.fields.iter().map(|f| f.param).collect::<Vec<_>>(),
            ["thickness", "component_bodies", "representation"],
            "`skip` leaves options out"
        );
    }

    /// Every label and choice the dialog shows is in the catalogs, so it is translated.
    #[test]
    fn every_shown_label_is_in_the_catalogs() {
        crate::i18n::install();
        let mut english = std::collections::HashSet::new();
        solidcraft_ui_text::each_english_message(|_, text| {
            english.insert(text.to_string());
        });
        for f in formats::importable(true) {
            let Some(values) = Values::for_path(&format!("x.{}", f.extensions[0]), &[], &Map::new()) else { continue };
            for field in &values.fields {
                let spec = values.spec(field.param).unwrap();
                let mut texts = vec![spec.label];
                if let OptionKind::Choice { choices, .. } = &spec.kind {
                    texts.extend(choices.iter().map(|(_, label)| *label));
                }
                for text in texts {
                    assert!(english.contains(text), "`{text}` ({} import) is not in the catalogs", f.id);
                }
            }
        }
    }

    /// Hover help on STEP split rows is in the catalogs, so the tooltip is translated.
    #[test]
    fn step_import_options_have_translated_hover_help() {
        crate::i18n::install();
        let mut english = std::collections::HashSet::new();
        solidcraft_ui_text::each_english_message(|_, text| {
            english.insert(text.to_string());
        });
        for param in ["names", "pmi", "split_to_files", "structure"] {
            let help = super::option_hover_help(param);
            assert!(help.is_some_and(|h| english.contains(h)), "{param} hover help missing from catalogs: {help:?}");
        }
        assert!(super::option_hover_help("split_folder").is_none(), "the folder row already hovers its hint");
    }

    /// The GD&T tick is off, reads with SolidCraft's own reader whichever the preferences name, and
    /// is not sent for a file saved as separate files.
    #[test]
    fn the_gdt_tick_is_sent_with_the_reader_that_reads_it() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.preferences.cadmpeg_import = true;
        assert!(ask(&mut app, "part.step", false));
        let mut held = app.import_options.take().expect("asked");
        assert!(request(&app, &held).options.is_empty(), "off by default");
        let tick = |held: &mut Ask, param: &str| {
            held.values.fields.iter_mut().find(|f| f.param == param).expect("asked").value = Choice::Bool(true);
        };
        tick(&mut held, "pmi");
        assert_eq!(Value::Object(request(&app, &held).options), json!({"pmi": true, "reader": "solidcraft"}));
        tick(&mut held, "split_to_files");
        assert_eq!(Value::Object(request(&app, &held).options), json!({"split_to_files": true}));
    }

    #[test]
    fn a_step_file_waits_for_its_options_and_the_preference_skips_them() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        assert!(app.preferences.ask_import_options, "asked by default");
        file_load::begin(&mut app, "part.step", false);
        let held = app.import_options.clone().expect("asked");
        assert_eq!((held.path.as_str(), held.insert), ("part.step", false));
        assert!(app.file_load.idle(), "nothing is imported until Open");

        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.preferences.ask_import_options = false;
        file_load::begin(&mut app, "part.step", true);
        assert!(app.import_options.is_none(), "the preference turns the dialog off");
    }

    /// The FreeCAD history shown is the one imported, even when the preference changes while the
    /// question waits: the preference no longer adds its own value over the shown one.
    #[test]
    fn a_preference_changed_while_the_question_waits_does_not_change_the_import() {
        for (before, shown, sent) in [(false, "solids", "solids"), (true, "features", "features")] {
            let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
            app.preferences.freecad_history = before;
            assert!(ask(&mut app, "model.FCStd", false), "a FreeCAD file asks");
            let held = app.import_options.clone().expect("asked");
            let history = held.values.fields.iter().find(|f| f.param == "history").expect("history is asked");
            let spec = held.values.spec("history").unwrap();
            assert_eq!(to_json(spec, &history.value), Some(json!(shown)), "shown at the preference's value");
            assert!(request(&app, &held).options.is_empty(), "unchanged, the preference itself still applies");
            app.preferences.freecad_history = !before;
            assert_eq!(
                Value::Object(request(&app, &held).options),
                json!({"history": sent}),
                "after the preference changed, the shown history is sent"
            );
        }
    }

    /// An insert lands in the design whose tab asked, not in one shown by the time it is answered;
    /// an open has no tab to land in.
    #[test]
    fn an_insert_lands_in_the_tab_that_asked() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        assert!(ask(&mut app, "part.step", true));
        let asked = app.docs.current_tab();
        let held = app.import_options.take().expect("asked");
        assert_eq!(held.tab, Some(asked));
        crate::documents::open_tab(&mut app, solidcraft_engine_app::session()).unwrap();
        assert_ne!(app.docs.current_tab(), asked, "another tab is shown");
        assert_eq!(request(&app, &held).tab, Some(asked), "the insert is for the tab that asked");

        assert!(ask(&mut app, "part.step", false));
        let held = app.import_options.take().expect("asked");
        assert_eq!((held.tab, request(&app, &held).tab), (None, None), "an open makes its own tab");
    }

    /// Several files dropped at once are each asked in turn: a later one does not replace the
    /// first, and Cancel gives up only the file it is asked for.
    #[test]
    fn each_file_of_a_drop_is_asked_in_turn() {
        let (a, b) = (step_file("drop-a"), step_file("drop-b"));
        let (pa, pb) = (a.to_string_lossy().to_string(), b.to_string_lossy().to_string());
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.drop_path(&pa);
        h.app.drop_path(&pb);
        h.frames(3);
        assert_eq!(h.app.import_options.as_ref().map(|a| a.path.as_str()), Some(pa.as_str()), "the first file is asked first");
        assert_eq!(h.app.import_options_waiting.len(), 1, "the second waits its turn");
        h.step(&json!({"click": {"handle": "import_options:cancel"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.import_options.as_ref().map(|a| a.path.as_str()), Some(pb.as_str()), "Cancel gave up only the first");
        assert!(h.app.file_load.idle(), "the cancelled file is not read");
        h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
        h.settle();
        assert!(h.app.import_options.is_none() && h.app.import_options_waiting.is_empty());
        let names: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names.len(), 1, "the second file was imported: {names:?}");
        for p in [a, b] {
            let _ = std::fs::remove_dir_all(p.parent().unwrap());
        }
    }

    #[test]
    fn mesh_units_and_step_options_follow_the_drop_order() {
        #[derive(Debug)]
        struct Dropped(std::path::PathBuf);
        impl egui::DroppedFile for Dropped {
            fn path(&self) -> &std::path::Path {
                &self.0
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                std::fs::read(&self.0).map_err(|e| e.to_string())
            }
        }

        let step = step_file("mixed-drop");
        let dir = step.parent().unwrap();
        let stl = dir.join("first.stl");
        let obj = dir.join("last.obj");
        std::fs::write(
            &stl,
            "solid part\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid part\n",
        )
        .unwrap();
        std::fs::write(&obj, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let files = [&stl, &step, &obj].map(|path| std::sync::Arc::new(Dropped(path.clone())) as egui::DroppedFileHandle);
        h.drop_files(egui::pos2(800.0, 500.0), files.into());
        h.frames(3);
        assert_eq!(h.app.mesh_units.as_ref().map(|ask| ask.path.as_str()), stl.to_str());
        assert!(crate::scenario::handle_at("import_options:ok").is_none());

        h.step(&json!({"click": {"handle": "mesh_units:ok"}})).unwrap();
        h.settle();
        assert_eq!(h.app.import_options.as_ref().map(|ask| ask.path.as_str()), step.to_str());
        assert!(h.app.mesh_units.is_none());
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 2, "the STL is inserted");

        h.step(&json!({"click": {"handle": "import_options:cancel"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.mesh_units.as_ref().map(|ask| ask.path.as_str()), obj.to_str());
        assert!(h.app.file_load.idle(), "Cancel starts no import");

        h.step(&json!({"click": {"handle": "mesh_units:ok"}})).unwrap();
        h.settle();
        assert!(h.app.mesh_units.is_none() && h.app.import_options.is_none());
        assert!(h.app.import_options_waiting.is_empty());
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 3, "both meshes are inserted and STEP is skipped");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Pick `paths` together in File > Open.
    fn pick(h: &mut crate::scenario::Harness, paths: &[String]) {
        let picked = paths.to_vec();
        h.app.services.pick_open_many = Some(Box::new(move |_| Box::pin(std::future::ready(picked.clone()))));
        h.app.pick_open_file();
        h.frames(3);
    }

    /// Each open design's bodies' sizes along X, in tab order.
    fn widths(h: &mut crate::scenario::Harness) -> Vec<Vec<f64>> {
        use solidcraft_engine::geom::MeshGeom as _;
        (0..h.app.docs.count())
            .map(|i| {
                crate::documents::switch(&mut h.app, i);
                h.settle();
                h.app
                    .session
                    .world_state()
                    .unwrap()
                    .bodies
                    .iter()
                    .map(|b| {
                        let size = b.mesh().bounds();
                        size.max.x - size.min.x
                    })
                    .collect()
            })
            .collect()
    }

    /// Two STL files picked together share one unit question, as in Insert Mesh, and a design
    /// picked between them asks nothing. The STL files state 10 and 20: in inches they are 254 mm
    /// and 508 mm wide. The three open in the order picked, the first in the empty start tab.
    #[test]
    fn stl_files_picked_together_take_the_unit_answered_and_open_in_order() {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-options-{}-pick-stl", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = |name: &str| dir.join(name).to_string_lossy().to_string();
        for (name, side) in [("a.stl", 10), ("b.solidcraft", 5), ("c.stl", 20)] {
            let mut src = solidcraft_engine_app::session();
            src.execute("solid.box", &json!({"length": side, "width": side, "height": side})).unwrap();
            let save = if name.ends_with(".stl") { "file.export" } else { "file.save" };
            src.execute(save, &json!({"path": path(name)})).unwrap();
        }
        let mut h = crate::scenario::Harness::new();
        pick(&mut h, &[path("a.stl"), path("b.solidcraft"), path("c.stl")]);
        let ask = h.app.mesh_units.as_mut().expect("the unit is asked");
        assert_eq!((ask.path.clone(), ask.also.clone()), (path("a.stl"), vec![path("c.stl")]), "one question for both");
        ask.choice = solidcraft_engine::doc::point_cloud::UNITS.iter().position(|(name, _)| *name == "in").unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "mesh_units:ok"}})).unwrap();
        h.settle();
        assert!(h.app.mesh_units.is_none() && h.app.import_options_waiting.is_empty() && h.app.open_picks.is_empty());
        let got = widths(&mut h);
        let want = [254.0, 5.0, 508.0];
        assert!(got.len() == 3 && got.iter().zip(want).all(|(g, w)| g.len() == 1 && (g[0] - w).abs() < 1e-3), "{got:?} against {want:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two STEP files picked together each ask their options, and both open. Giving the first
    /// one's question up opens only the second, in the empty start tab as a single pick does.
    #[test]
    fn step_files_picked_together_are_each_asked() {
        let (a, b) = (step_file("pick-a"), step_file("pick-b"));
        let paths = [a.to_string_lossy().to_string(), b.to_string_lossy().to_string()];
        for cancel_first in [false, true] {
            let mut h = crate::scenario::Harness::new();
            pick(&mut h, &paths);
            assert_eq!(h.app.import_options.as_ref().map(|a| a.path.clone()), Some(paths[0].clone()), "the first is asked");
            let answer = if cancel_first { "import_options:cancel" } else { "import_options:ok" };
            h.step(&json!({"click": {"handle": answer}})).unwrap();
            h.settle();
            assert_eq!(h.app.import_options.as_ref().map(|a| a.path.clone()), Some(paths[1].clone()), "then the second");
            h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
            h.settle();
            assert!(h.app.import_options.is_none() && h.app.open_picks.is_empty());
            let got = widths(&mut h);
            assert_eq!(got.len(), if cancel_first { 1 } else { 2 }, "{got:?}");
            assert!(got.iter().all(|g| g.len() == 1 && (g[0] - 10.0).abs() < 1e-6), "{got:?}");
        }
        for path in [a, b] {
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }

    /// On Home, Esc gives the question up and leaves Home open, as the unit question does (#15598).
    #[test]
    fn escape_gives_the_question_up_and_keeps_home_open() {
        let path = step_file("home-escape");
        let mut h = crate::scenario::Harness::new();
        h.app.home.show(0);
        h.frames(3);
        h.app.open_chosen_file(&path.to_string_lossy());
        h.frames(3);
        assert!(h.app.home.open && h.app.import_options.is_some(), "asked on Home");
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(3);
        assert!(h.app.import_options.is_none(), "Esc gave the question up");
        assert!(h.app.home.open, "Esc did not close Home behind the question");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// A STEP file in a temporary folder, from another program (SolidCraft's own exports are
    /// never offered to be stood up), with two boxes in one product.
    fn step_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-options-{}-{name}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{name}.step"));
        let mut src = solidcraft_engine_app::session();
        src.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        src.execute("file.export", &json!({"path": path.to_string_lossy()})).unwrap();
        path
    }

    /// Opened from the window, a STEP file shows its options at their defaults (the body names
    /// at the command's own, Automatic); Cancel reads nothing; a changed choice reaches the
    /// command, the solid's own name too; a control-channel open never asks.
    #[test]
    fn a_step_file_opened_from_the_window_asks_and_passes_the_choice_on() {
        let path = step_file("open");
        let p = path.to_string_lossy().to_string();
        let mut h = crate::scenario::Harness::new();
        h.app.open_chosen_file(&p);
        h.frames(3);
        let ask = h.app.import_options.clone().expect("the options are asked");
        assert_eq!(ask.values.fields[0].value, Choice::Choice(0), "the table's default");
        assert!(h.widget("Body names").is_some(), "the option's row is drawn");
        assert!(h.widget("Automatic").is_some(), "the default choice is shown");
        assert!(crate::scenario::handle_at("import_options:ok").is_some());

        // Cancel imports nothing.
        h.step(&json!({"click": {"handle": "import_options:cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.import_options.is_none() && h.app.file_load.idle());
        assert!(h.app.session.doc.features.is_empty(), "Cancel read the file");

        // Esc cancels too.
        h.app.open_chosen_file(&p);
        h.frames(2);
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.import_options.is_none() && h.app.session.doc.features.is_empty(), "Esc read the file");

        // A changed choice is the command's parameter.
        h.app.open_chosen_file(&p);
        h.frames(2);
        h.step(&json!({"click": {"handle": "import_options:names"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Body names:The part that holds it"}})).unwrap();
        h.frames(2);
        let held = h.app.import_options.clone().expect("still open");
        assert_eq!(Value::Object(request(&h.app, &held).options), json!({"names": "product"}));
        h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
        h.settle();
        assert!(h.app.import_options.is_none());
        // The file's solid is `Body1` in a product named after the file: named after the part.
        let names: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["open"], "the chosen names did not reach the import");

        // The solid's own name is a choice of its own, not the default: it is sent, and the
        // body keeps the solid's placeholder name, where Automatic gives the part's.
        h.app.open_chosen_file(&p);
        h.frames(2);
        h.step(&json!({"click": {"handle": "import_options:names"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Body names:The solid's own name"}})).unwrap();
        h.frames(2);
        let held = h.app.import_options.clone().expect("still open");
        assert_eq!(Value::Object(request(&h.app, &held).options), json!({"names": "solid"}));
        h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
        h.settle();
        assert!(h.app.import_options.is_none());
        let names: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(names, ["Body1"], "the solid's own name did not reach the import");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// Insert asks too, and Enter imports with the defaults: the same import as without the dialog.
    #[test]
    fn an_inserted_step_file_asks_and_enter_imports() {
        let path = step_file("insert");
        let mut h = crate::scenario::Harness::new();
        h.app.insert_path_async(&path.to_string_lossy());
        h.frames(3);
        let ask = h.app.import_options.clone().expect("the options are asked");
        assert!(ask.insert && h.widget("Insert").is_some(), "the primary action names the insert");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.import_options.is_none(), "Enter closed the dialog");
        assert_eq!(h.app.session.doc.features.len(), 1, "Enter imported the file");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// A file whose format has no import options (STL asks only its unit) and a design go on
    /// without this dialog.
    #[test]
    fn a_file_without_options_is_not_asked() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        file_load::begin(&mut app, "part.stl", true);
        assert!(app.import_options.is_none() && app.mesh_units.is_some(), "an STL asks its unit only");
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        file_load::begin(&mut app, "design.solidcraft", false);
        assert!(app.import_options.is_none(), "a design has nothing to ask");
    }

    /// The size of the design's bounding box along X, Y and Z.
    fn size(session: &solidcraft_engine::Session) -> [f64; 3] {
        let s = solidcraft_engine::view::bounds(session).expect("bodies").size();
        [s.x, s.y, s.z]
    }

    /// A glTF file opened from the window asks its up axis, at "Y up" (no stand-up offer follows
    /// its import). Enter keeps it: nothing is sent and the file is stood up as before; Z up chosen
    /// sends `up: "z"` and the file keeps its axes.
    #[test]
    fn a_gltf_file_asks_its_up_axis_and_sends_it_only_when_changed() {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-options-{}-gltf", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("slab.glb").to_string_lossy().to_string();
        let mut src = solidcraft_engine_app::session();
        src.execute("solid.box", &json!({"length": 10, "width": 40, "height": 5})).unwrap();
        src.execute("file.export", &json!({"path": path})).unwrap();
        // What the command makes of the file by itself, and with its axes kept.
        let mut by_default = solidcraft_engine_app::session();
        by_default.execute("doc.open", &json!({"path": path})).unwrap();
        let mut kept = solidcraft_engine_app::session();
        kept.execute("doc.open", &json!({"path": path, "up": "z"})).unwrap();
        let (stood, axes) = (size(&by_default), size(&kept));
        assert!((stood[1] - axes[1]).abs() > 1.0, "the two imports differ: {stood:?} {axes:?}");

        let open = |change: bool| {
            let mut h = crate::scenario::Harness::new();
            h.app.open_chosen_file(&path);
            h.frames(3);
            let ask = h.app.import_options.clone().expect("a glTF file asks its up axis");
            assert_eq!(ask.values.fields[0].param, "up");
            assert!(h.widget("Up axis").is_some() && h.widget("The file has Y up").is_some(), "Up axis at Y up");
            if change {
                h.step(&json!({"click": {"handle": "import_options:up"}})).unwrap();
                h.frames(2);
                h.step(&json!({"click": {"handle": "dialog:Up axis:Keep the file's axes (Z up)"}})).unwrap();
                h.frames(2);
                let held = h.app.import_options.clone().expect("still open");
                assert_eq!(Value::Object(request(&h.app, &held).options), json!({"up": "z"}));
                h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
            } else {
                assert!(request(&h.app, &ask).options.is_empty(), "the default sends nothing");
                h.step(&json!({"key": "Enter"})).unwrap();
            }
            h.settle();
            assert!(h.app.import_options.is_none(), "the file was imported");
            size(&h.app.session)
        };
        let s = open(false);
        assert!((s[1] - stood[1]).abs() < 1e-6 && (s[2] - stood[2]).abs() < 1e-6, "Enter: stood up as before: {s:?} {stood:?}");
        let s = open(true);
        assert!((s[1] - axes[1]).abs() < 1e-6 && (s[2] - axes[2]).abs() < 1e-6, "Z up: not turned: {s:?} {axes:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A control-channel (MCP) open or insert runs the command with its own options: never the dialog.
    #[test]
    fn a_control_open_never_asks() {
        let path = step_file("control");
        let board = board_file("control");
        let mut h = crate::scenario::Harness::new();
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        for (command, params) in [
            ("doc.open", json!({"path": path.to_string_lossy()})),
            ("file.insert_step", json!({"path": path.to_string_lossy()})),
            // A board, which always asks from the window, never asks a caller either.
            ("doc.open", json!({"path": board.to_string_lossy(), "copper": "mesh"})),
        ] {
            let (req, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
            tx.send(req).unwrap();
            let mut answer = None;
            for _ in 0..2000 {
                h.frames(1);
                assert!(h.app.import_options.is_none(), "{command} from the control channel opened the dialog");
                answer = reply.try_recv().ok();
                if answer.is_some() {
                    break;
                }
            }
            let answer = answer.expect("answered");
            assert_eq!(answer["ok"], true, "{command}: {answer}");
        }
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        let _ = std::fs::remove_dir_all(board.parent().unwrap());
    }

    /// A KiCad board 2.2 mm thick, its own thickness, with a trace on the front copper.
    fn board_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("solidcraft-import-options-{}-board-{name}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{name}.kicad_pcb"));
        std::fs::write(
            &path,
            r#"(kicad_pcb (version 20240108) (generator pcbnew)
  (general (thickness 2.2))
  (gr_rect (start -20 -20) (end 20 20) (stroke (width 0.1) (type default)) (fill none) (layer "Edge.Cuts"))
  (segment (start -10 0) (end 10 0) (width 2) (layer "F.Cu") (net 0)))"#,
        )
        .unwrap();
        path
    }

    /// A board's options are the table's KiCad row, each starting where `doc.open` does without
    /// it (the thickness at the board's own), and each change is sent as that parameter.
    #[test]
    fn a_boards_options_start_at_the_import_defaults_and_send_each_change() {
        let board = board_file("values");
        let p = board.to_string_lossy();
        let mut v = Values::for_path(&p, &[], &Map::new()).expect("a board imports");
        let shown: Vec<(&str, Choice)> = v.fields.iter().map(|f| (f.param, f.initial.clone())).collect();
        assert_eq!(
            shown,
            [
                ("components", Choice::Bool(true)),
                ("copper", Choice::Choice(1)),
                ("silkscreen", Choice::Bool(true)),
                ("holes", Choice::Choice(1)),
                ("stackup", Choice::Choice(0)),
                ("color", Choice::Color([13, 84, 46])),
                ("thickness", Choice::Number(2.2)),
                ("component_bodies", Choice::Choice(0)),
                ("representation", Choice::Choice(0)),
                ("solder_mask", Choice::Choice(0)),
            ],
            "every option the old window had, the holes, and the board as a solid or a mesh"
        );
        assert!(v.params().is_empty(), "untouched, the board opens as `doc.open` opens it");
        // At the answer, the thickness read from the board and the table's colour are still the
        // import's own: an untouched board sends nothing.
        assert!(v.params_now(&p, &Map::new()).is_empty(), "untouched, nothing is sent at the answer either");
        // A project file finds its board; a board that cannot be read starts at the table's 1.6 mm.
        let project = Values::for_path(&board.with_extension("kicad_pro").to_string_lossy(), &[], &Map::new()).unwrap();
        assert_eq!(project.fields[6].initial, Choice::Number(2.2));
        let missing = Values::for_path("missing.kicad_pcb", &[], &Map::new()).unwrap();
        assert_eq!(missing.fields[6].initial, Choice::Number(1.6));

        let changes = [
            Choice::Bool(false),
            Choice::Choice(2),
            Choice::Bool(false),
            Choice::Choice(3),
            // The stackup stays at its default, so it is not sent.
            Choice::Choice(0),
            Choice::Color([1, 2, 3]),
            Choice::Number(2.4),
            Choice::Choice(0),
            Choice::Choice(1),
            Choice::Choice(1),
        ];
        for (field, value) in v.fields.iter_mut().zip(changes) {
            field.value = value;
        }
        assert_eq!(
            Value::Object(v.params()),
            json!({"components": false, "copper": "mesh", "silkscreen": false, "holes": "all", "color": "#010203", "thickness": 2.4, "representation": "mesh", "solder_mask": "mesh"})
        );
        // The copper back at the overlay it started at is not sent again.
        v.fields[1].value = Choice::Choice(1);
        assert!(!v.params().contains_key("copper"));
        let _ = std::fs::remove_dir_all(board.parent().unwrap());
    }

    /// Every way of opening a board from the window asks its options before anything is read, and
    /// a board chosen to insert opens as a design of its own, as before. The preference that turns
    /// the other formats' questions off leaves a board's alone.
    #[test]
    fn every_way_of_opening_a_board_asks_its_options() {
        let check = |h: &mut crate::scenario::Harness, how: &str| {
            h.frames(2);
            let ask = h.app.import_options.clone().unwrap_or_else(|| panic!("{how} skipped the board's options"));
            assert_eq!((ask.values.format, ask.insert, ask.tab), ("kicad", false, None), "{how}: a board opens as a design of its own");
            assert!(!h.app.file_load.busy(), "{how} read the board before its options were chosen");
        };
        let mut h = crate::scenario::Harness::new();
        h.app.open_chosen_file("board.kicad_pcb");
        check(&mut h, "the Open picker");
        let mut h = crate::scenario::Harness::new();
        h.app.drop_path("board.kicad_pcb");
        check(&mut h, "a drop");
        // The Open command itself (the palette, a pinned button, `ui.start`).
        let mut h = crate::scenario::Harness::new();
        h.step(&json!({ "choose_file": "board.kicad_pcb" })).unwrap();
        h.app.start("doc.open");
        check(&mut h, "the Open command");
        // The app bar's File > Open and Ctrl+O.
        for by_menu in [true, false] {
            let mut h = crate::scenario::Harness::new();
            h.frames(2);
            h.step(&json!({ "choose_file": "board.kicad_pcb" })).unwrap();
            if by_menu {
                h.step(&json!({ "click": { "handle": "appbar:file" } })).unwrap();
                h.step(&json!({ "widget": "Open…" })).unwrap();
            } else {
                h.step(&json!({ "key": "O", "cmd": true })).unwrap();
            }
            check(&mut h, if by_menu { "the File menu" } else { "Ctrl+O" });
        }
        // Insert Design's picker, and an insert while the preference is off.
        let mut h = crate::scenario::Harness::new();
        h.step(&json!({ "choose_file": "board.kicad_pcb" })).unwrap();
        h.app.pick_design_to_insert();
        check(&mut h, "Insert Design");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.ask_import_options = false;
        h.app.insert_path_async("board.kicad_pcb");
        check(&mut h, "an insert with the preference off");
    }

    /// The window shows every option at the board's values; Cancel reads nothing; the options
    /// changed in it are `doc.open`'s, and the board comes in as `doc.open` with them makes it.
    #[test]
    fn a_board_opened_from_the_window_imports_as_doc_open_with_its_choices() {
        let board = board_file("window");
        let p = board.to_string_lossy().to_string();
        let mut h = crate::scenario::Harness::new();
        h.app.open_chosen_file(&p);
        h.frames(4);
        for label in [
            "Include components",
            "Copper (traces, vias, zones, pads)",
            "Overlay on the board",
            "Include silkscreen",
            "Holes",
            "Mounting holes",
            "Board color",
            "Board thickness",
            "Board",
            "Solid",
        ] {
            assert!(h.widget(label).is_some(), "`{label}` is missing");
        }
        // The window widens for its longest label: the copper's is drawn whole, not cut short.
        let drawn = h
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text.starts_with("Copper (") => Some(text.galley.job.text.to_string()),
                _ => None,
            })
            .expect("the copper row drew its label");
        assert!(drawn.contains("pads)") && !drawn.contains('…'), "the copper label is cut short: {drawn:?}");
        for handle in ["components", "copper", "silkscreen", "holes", "stackup", "color", "thickness", "representation", "solder_mask"] {
            assert!(crate::scenario::handle_at(&format!("import_options:{handle}")).is_some(), "no `{handle}` row");
        }
        assert_eq!(h.app.import_options.as_ref().unwrap().values.fields[6].value, Choice::Number(2.2), "the board's thickness");
        h.step(&json!({"click": {"handle": "import_options:cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.import_options.is_none() && h.app.file_load.idle() && h.app.session.doc.features.is_empty(), "Cancel read the board");

        h.app.open_chosen_file(&p);
        h.frames(3);
        h.step(&json!({"click": {"handle": "import_options:copper"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Copper (traces, vias, zones, pads):Modeled"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "import_options:silkscreen"}})).unwrap();
        h.frames(2);
        // The colour picker and the number field are the kit's, tested there: set their values.
        if let Some(ask) = h.app.import_options.as_mut() {
            ask.values.fields[5].value = Choice::Color([200, 30, 30]);
            ask.values.fields[6].value = Choice::Number(1.2);
        }
        h.frames(1);
        let held = h.app.import_options.clone().expect("still open");
        let params = request(&h.app, &held).options;
        assert_eq!(Value::Object(params.clone()), json!({"copper": "mesh", "silkscreen": false, "color": "#c81e1e", "thickness": 1.2}));
        h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
        h.settle();
        assert!(h.app.import_options.is_none() && !h.app.file_load.busy());

        let mut direct = solidcraft_engine_app::session();
        let mut with_path = params.clone();
        with_path.insert("path".into(), json!(p));
        direct.execute("doc.open", &Value::Object(with_path)).unwrap();
        let names = |s: &solidcraft_engine::Session| {
            let mut n: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
            n.sort();
            n
        };
        assert_eq!(names(&h.app.session), names(&direct), "the window's import is `doc.open`'s");
        assert!(names(&direct).iter().any(|n| n == "Copper F.Cu"), "{:?}", names(&direct));
        assert_eq!(size(&h.app.session), size(&direct), "the board's thickness reached the import");
        let _ = std::fs::remove_dir_all(board.parent().unwrap());
    }
}
