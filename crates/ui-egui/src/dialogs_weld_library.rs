//! The form that enters or changes one entry of the user's own weld library (#24180 W38): a welding
//! procedure or a filler (`weld.library.set`). What stands in it is what the user's document says. Nothing
//! says that a procedure is qualified. Opening it writes nothing: a library begins with the first OK.
use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::ToolBody;
use crate::length_input;
use crate::selection::SelInput;
use crate::tool_form::Field;
use serde_json::{Value, json};
use solidcraft_engine::cmd::weld_papers::WeldLibraryHeld;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::weld::TYPES;
use solidcraft_engine::doc::weld_procedure::MAX_LISTED;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Route};
use solidcraft_ui_text::tr_by_id;
use std::sync::Arc;

const SET: &str = "weld.library.set";

/// What an entry is.
#[derive(Clone, Copy, PartialEq)]
enum Of {
    Procedure,
    Filler,
}

/// How the text of a row is read.
#[derive(Clone, Copy)]
enum Is {
    Text,
    /// Several short names, apart by a comma, a semicolon or a space.
    List,
    /// Several names that may have commas and spaces in them, apart by a semicolon.
    Names,
    /// A length, a bare number in the design's unit; kept in mm.
    Length,
    Number,
}

/// Where in the form a row stands.
#[derive(Clone, Copy, PartialEq)]
enum Group {
    First,
    Work,
    Heat,
    Last,
}

/// A row of the form: a field of the record at `key`, one inside another apart by a dot.
struct Row {
    group: Group,
    key: &'static str,
    label: &'static str,
    is: Is,
    hint: &'static str,
}

const fn row(group: Group, key: &'static str, label: &'static str, is: Is, hint: &'static str) -> Row {
    Row { group, key, label, is, hint }
}

/// A procedure's own fields, in the order of ISO 15609-1:2019 clause 4.
const PROCEDURE: &[Row] = &[
    row(Group::First, "number", "ui.weld.library.number", Is::Text, "WPS-017"),
    row(Group::First, "manufacturer", "ui.weld.library.manufacturer", Is::Text, ""),
    row(Group::First, "wpqr", "ui.weld.library.wpqr", Is::Text, ""),
    row(Group::Work, "preparation", "ui.weld.library.preparation", Is::Text, ""),
    row(Group::Work, "backing", "ui.weld.library.backing", Is::Text, ""),
    row(Group::Work, "back_gouging", "ui.weld.library.back_gouging", Is::Text, ""),
    row(Group::Work, "shielding_gas", "ui.weld.library.shielding_gas", Is::Text, "ISO 14175-M21"),
    row(Group::Work, "backing_gas", "ui.weld.library.backing_gas", Is::Text, ""),
    row(Group::Heat, "preheat", "ui.weld.papers.preheat", Is::Text, "min 100 °C"),
    row(Group::Heat, "interpass", "ui.weld.library.interpass", Is::Text, "max 250 °C"),
    row(Group::Heat, "preheat_maintenance", "ui.weld.library.preheat_maintenance", Is::Text, ""),
    row(Group::Heat, "postheat", "ui.weld.library.postheat", Is::Text, ""),
    row(Group::Heat, "pwht", "ui.weld.papers.pwht", Is::Text, ""),
    row(Group::Last, "quality", "ui.weld.library.quality", Is::Text, "ISO 5817-C"),
    row(Group::Last, "note", "ui.weld.library.note", Is::Text, ""),
];
/// What a document covers.
const COVER: &[Row] = &[
    row(Group::First, "processes", "ui.weld.library.processes", Is::List, "135, 138"),
    row(Group::First, "positions", "ui.weld.library.positions", Is::List, "PA, PB"),
    row(Group::First, "materials", "ui.weld.library.materials", Is::Names, "S235; S355"),
    row(Group::First, "material_group", "ui.weld.library.material_group", Is::Text, ""),
    row(Group::First, "thickness_mm.min", "ui.weld.library.thickness_min", Is::Length, ""),
    row(Group::First, "thickness_mm.max", "ui.weld.library.thickness_max", Is::Length, ""),
    row(Group::First, "outside_diameter_mm.min", "ui.weld.library.diameter_min", Is::Length, ""),
    row(Group::First, "outside_diameter_mm.max", "ui.weld.library.diameter_max", Is::Length, ""),
];
const FILLER: &[Row] = &[
    row(Group::First, "designation", "ui.weld.library.designation", Is::Text, "ISO 14341-A G 3Si1"),
    row(Group::First, "product", "ui.weld.library.product", Is::Text, ""),
    row(Group::First, "diameter_mm", "ui.weld.library.filler_diameter", Is::Length, ""),
    row(Group::First, "handling", "ui.weld.library.handling", Is::Text, ""),
    row(Group::First, "density", "ui.weld.library.density", Is::Number, "7850"),
];
/// The forms a filler comes in, as they are saved; none said first.
const FILLER_FORMS: [&str; 4] = ["", "rod", "wire", "covered_electrode"];
const FILLER_FORM_LABELS: [&str; 4] =
    ["ui.weld.library.not_said", "ui.weld.library.form.rod", "ui.weld.library.form.wire", "ui.weld.library.form.covered"];
/// The columns of ISO 15609-1:2019 Annex A.
const RUN: &[Row] = &[
    row(Group::First, "run", "ui.weld.library.run.which", Is::Text, "2 - n"),
    row(Group::First, "process", "ui.weld.library.run.process", Is::Text, "135"),
    row(Group::First, "filler_size", "ui.weld.library.run.filler_size", Is::Text, "1.2 mm"),
    row(Group::First, "current", "ui.weld.library.run.current", Is::Text, "180 - 220 A"),
    row(Group::First, "voltage", "ui.weld.library.run.voltage", Is::Text, "22 - 24 V"),
    row(Group::First, "polarity", "ui.weld.library.run.polarity", Is::Text, "DC+"),
    row(Group::First, "wire_feed", "ui.weld.library.run.wire_feed", Is::Text, "8 m/min"),
    row(Group::First, "travel_speed", "ui.weld.library.run.travel_speed", Is::Text, "40 cm/min"),
    row(Group::First, "heat_input", "ui.weld.library.run.heat_input", Is::Text, "0.8 kJ/mm"),
    row(Group::First, "transfer_mode", "ui.weld.library.run.transfer_mode", Is::Text, ""),
    row(Group::First, "tungsten", "ui.weld.library.run.tungsten", Is::Text, ""),
];
impl Row {
    /// Its text in the saved record `was`; a length in the design's unit.
    fn shown(&self, was: &Value, doc: &Document) -> String {
        let Some(value) = was.pointer(&format!("/{}", self.key.replace('.', "/"))) else { return String::new() };
        let joined = |by: &str| value.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(by);
        match self.is {
            Is::Text => value.as_str().unwrap_or_default().to_owned(),
            Is::List => joined(", "),
            Is::Names => joined("; "),
            Is::Length => value.as_f64().map(|mm| length_input::precise(doc, mm)).unwrap_or_default(),
            Is::Number => value.as_f64().map(|number| number.to_string()).unwrap_or_default(),
        }
    }

    /// The value `text` stands for; none where it is empty.
    fn read(&self, text: &str, doc: &Document) -> Result<Option<Value>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let number = |kind: ValueKind| {
            let label = tr_by_id(self.label);
            length_input::no_definition(text, label)?;
            length_input::eval(doc, text, kind).map(|value| json!(value)).map_err(|why| format!("{label}: {why}"))
        };
        Ok(Some(match self.is {
            Is::Text => json!(text),
            // (processes and positions are written in capitals)
            Is::List => json!(text.split([',', ';', ' ']).filter(|one| !one.is_empty()).map(str::to_ascii_uppercase).collect::<Vec<_>>()),
            Is::Names => json!(text.split(';').map(str::trim).filter(|one| !one.is_empty()).collect::<Vec<_>>()),
            Is::Length => number(ValueKind::Length)?,
            Is::Number => number(ValueKind::Unitless)?,
        }))
    }
}

/// `new` at `key` of the record, or nothing there; a part of the record left empty goes too.
fn set(record: &mut Value, key: &str, new: Option<Value>) {
    let Some(fields) = record.as_object_mut() else { return };
    let Some((part, rest)) = key.split_once('.') else {
        match new {
            Some(value) => fields.insert(key.to_owned(), value),
            None => fields.remove(key),
        };
        return;
    };
    let inner = fields.entry(part).or_insert_with(|| json!({}));
    set(inner, rest, new);
    if is_empty(inner) {
        fields.remove(part);
    }
}

fn is_empty(record: &Value) -> bool {
    record.as_object().is_some_and(serde_json::Map::is_empty)
}

/// A record, or a part of one, in the form.
#[derive(Clone)]
struct Part {
    rows: &'static [Row],
    /// It as it is saved, and the texts that stand for that.
    was: Value,
    first: Vec<String>,
    texts: Vec<String>,
}

impl Part {
    fn new(rows: &'static [Row], was: Option<&Value>, doc: &Document) -> Self {
        let was = was.cloned().unwrap_or_else(|| json!({}));
        let first: Vec<String> = rows.iter().map(|row| row.shown(&was, doc)).collect();
        Self { rows, was, texts: first.clone(), first }
    }

    /// The record as the form has it. A row nobody changed keeps the saved value itself, not its text read back.
    fn record(&self, doc: &Document) -> Result<Value, String> {
        let mut made = self.was.clone();
        for ((row, text), first) in self.rows.iter().zip(&self.texts).zip(&self.first) {
            if text != first {
                set(&mut made, row.key, row.read(text, doc)?);
            }
        }
        Ok(made)
    }

    fn fields(&mut self, group: Group) -> Vec<Field<'_>> {
        let rows = self.rows.iter().zip(&mut self.texts).filter(|(row, _)| row.group == group);
        rows.map(|(row, text)| Field::text(row.key, tr_by_id(row.label), text, row.hint)).collect()
    }
}

/// One entry of the library in the form.
#[derive(Clone)]
pub struct Form {
    of: Of,
    /// The library as the form found it, or why it cannot be read; read as the form is first drawn, for
    /// search opens every form in passing to know what it can offer.
    held: Option<Result<Arc<WeldLibraryHeld>, String>>,
    /// The entry picked, by its place in the library; after the last one, a new one.
    pick: usize,
    /// The entry the rows were filled from.
    loaded: Option<usize>,
    own: Part,
    cover: Part,
    /// Whether it covers each of [`TYPES`].
    kinds: Vec<bool>,
    filler: Part,
    filler_form: usize,
    runs: Vec<Part>,
    preliminary: bool,
    delete: bool,
}

impl std::fmt::Debug for Form {
    /// Nothing of it: a problem report prints the open form, and the library is the user's own.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form").finish_non_exhaustive()
    }
}

/// The form `id` opens.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    // (the web app has no user profile to keep a library in)
    if cfg!(target_arch = "wasm32") {
        return None;
    }
    if id != SET {
        return None;
    }
    let doc = &app.session.doc;
    let empty = || Part::new(&[], None, doc);
    let mut form = Form {
        of: Of::Procedure,
        held: None,
        pick: 0,
        loaded: None,
        own: empty(),
        cover: empty(),
        kinds: Vec::new(),
        filler: empty(),
        filler_form: 0,
        runs: Vec::new(),
        preliminary: false,
        delete: false,
    };
    form.fill(None, doc);
    Some((Kind::WeldLibrary(Box::new(form)), Vec::new()))
}

/// The command whose name and icon the form has.
pub fn command_id(_form: &Form) -> &'static str {
    SET
}

pub fn title(_form: &Form) -> &'static str {
    "cmd.weld.library.set"
}

/// What each entry of `held` is known by: no two have the same.
fn names(held: &WeldLibraryHeld, of: Of) -> Vec<&str> {
    match of {
        Of::Procedure => held.procedures.iter().map(|own| own.number.as_str()).collect(),
        Of::Filler => held.fillers.iter().map(|own| own.designation.as_str()).collect(),
    }
}

impl Form {
    /// The rows filled from the saved record `was`; empty for a new entry.
    fn fill(&mut self, was: Option<&Value>, doc: &Document) {
        let at = |key: &str| was.and_then(|was| was.get(key));
        let (own, filler) = match self.of {
            Of::Procedure => (PROCEDURE, at("filler")),
            Of::Filler => (&[] as &[Row], was),
        };
        self.own = Part::new(own, was, doc);
        self.cover = Part::new(COVER, at("cover"), doc);
        self.filler = Part::new(FILLER, filler, doc);
        let kinds = at("cover").and_then(|cover| cover.get("weld_kinds")).and_then(Value::as_array);
        self.kinds = TYPES.iter().map(|kind| kinds.is_some_and(|kinds| kinds.iter().any(|own| own.as_str() == Some(*kind)))).collect();
        let form = filler.and_then(|filler| filler.get("form")).and_then(Value::as_str).unwrap_or_default();
        self.filler_form = FILLER_FORMS.iter().position(|own| *own == form).unwrap_or(0);
        self.runs = at("runs").and_then(Value::as_array).into_iter().flatten().map(|run| Part::new(RUN, Some(run), doc)).collect();
        self.preliminary = at("preliminary").and_then(Value::as_bool).unwrap_or(false);
        self.delete = false;
    }

    /// The whole record as the form has it.
    fn record(&self, doc: &Document) -> Result<Value, String> {
        let mut filler = self.filler.record(doc)?;
        set(&mut filler, "form", FILLER_FORMS.get(self.filler_form).filter(|form| !form.is_empty()).map(|form| json!(form)));
        if self.of == Of::Filler {
            return Ok(filler);
        }
        let mut made = self.own.record(doc)?;
        let mut cover = self.cover.record(doc)?;
        let kinds: Vec<&str> = TYPES.iter().zip(&self.kinds).filter(|(_, on)| **on).map(|(kind, _)| *kind).collect();
        set(&mut cover, "weld_kinds", (!kinds.is_empty()).then(|| json!(kinds)));
        set(&mut made, "cover", Some(cover));
        set(&mut made, "preliminary", self.preliminary.then_some(json!(true)));
        set(&mut made, "filler", Some(filler).filter(|filler| !is_empty(filler)));
        let mut runs = self.runs.iter().map(|run| run.record(doc)).collect::<Result<Vec<_>, _>>()?;
        runs.retain(|run| !is_empty(run));
        set(&mut made, "runs", (!runs.is_empty()).then(|| json!(runs)));
        Ok(made)
    }

    /// What OK runs. `now`: the library as it is by then, for another window may have entered something since
    /// the form read it.
    fn asked(&self, doc: &Document, now: Option<&WeldLibraryHeld>) -> Result<(&'static str, Value), String> {
        let Some(held) = &self.held else { return Err(tr!("ui.weld.papers.reading").to_owned()) };
        let found = held.as_ref().map_err(String::clone)?;
        let held = names(found, self.of);
        let picked = held.get(self.pick);
        let (key, named) = match self.of {
            Of::Procedure => ("procedure", "number"),
            Of::Filler => ("filler", "designation"),
        };
        if let Some(name) = picked.filter(|_| self.delete) {
            return Ok(("weld.library.delete", json!({ key: name })));
        }
        let made = self.record(doc)?;
        let name = made.get(named).and_then(Value::as_str).unwrap_or_default();
        if name.is_empty() {
            return Err(tr!("ui.weld.library.unnamed").to_owned());
        }
        // (the command would put it in place of the other one, unasked)
        if names(now.unwrap_or(found), self.of).iter().any(|own| *own == name && Some(own) != picked) {
            return Err(tr!("ui.weld.library.taken").to_owned());
        }
        Ok((SET, json!({ key: made })))
    }
}

/// What OK runs, as `ui.inspect` and a problem report tell it.
pub fn commands(app: &SolveApp, form: &Form) -> Result<Vec<(String, Value)>, String> {
    form.asked(&app.session.doc, None).map(|(id, params)| vec![(id.to_owned(), params)])
}

pub fn run(app: &mut SolveApp, form: &Form) -> Result<(), String> {
    let now = app.session.weld_library_held()?;
    let (id, params) = form.asked(&app.session.doc, Some(&now))?;
    app.run(id, params).map(drop)
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, form: &mut Form) -> bool {
    let held = match form.held.get_or_insert_with(|| app.session.weld_library_held().map(Arc::new)) {
        Ok(held) => held.clone(),
        Err(why) => {
            host.show([Field::warning("weld_library_unread", &crate::i18n::tr_diagnostic(why))]);
            return false;
        }
    };
    let mut filler = usize::from(form.of == Of::Filler);
    let options = [tr!("ui.weld.library.procedure"), tr!("ui.weld.library.filler")];
    host.show([Field::choice("weld_library_what", tr!("ui.weld.library.what"), &mut filler, &options)]);
    let of = if filler == 1 { Of::Filler } else { Of::Procedure };
    if of != form.of {
        (form.of, form.loaded) = (of, None);
    }
    let mut entries: Vec<String> = names(&held, form.of).into_iter().map(str::to_owned).collect();
    let new = entries.len();
    entries.push(tr!("ui.weld.library.new").to_owned());
    if form.loaded.is_none() {
        form.pick = new;
    }
    if new > 0 {
        let options: Vec<&str> = entries.iter().map(String::as_str).collect();
        host.show([Field::choice("weld_library_entry", tr!("ui.weld.library.entry"), &mut form.pick, &options)]);
    }
    let doc = &app.session.doc;
    if form.loaded != Some(form.pick) {
        let was = match form.of {
            Of::Procedure => held.procedures.get(form.pick).and_then(|own| serde_json::to_value(own).ok()),
            Of::Filler => held.fillers.get(form.pick).and_then(|own| serde_json::to_value(own).ok()),
        };
        form.fill(was.as_ref(), doc);
        form.loaded = Some(form.pick);
    }

    let mut enter = host.show(form.own.fields(Group::First));
    if form.of == Of::Procedure {
        host.show([Field::toggle("preliminary", tr!("ui.weld.library.preliminary"), &mut form.preliminary)]);
    }
    if form.of == Of::Procedure {
        enter |= cover_rows(host, form);
    }
    let forms = FILLER_FORM_LABELS.map(tr_by_id);
    let mut fields = form.filler.fields(Group::First);
    fields.push(Field::choice("form", tr!("ui.weld.library.form"), &mut form.filler_form, &forms));
    if form.of == Of::Procedure {
        fields = vec![Field::section("filler", tr!("ui.weld.library.filler"), true, fields)];
    }
    enter |= host.show(fields);
    if form.of == Of::Procedure {
        for (id, label, group) in [("work", tr!("ui.weld.library.work"), Group::Work), ("heat", tr!("ui.weld.library.heat"), Group::Heat)] {
            enter |= host.show([Field::section(id, label, true, form.own.fields(group))]);
        }
        enter |= run_rows(host, form, doc);
    }
    enter |= host.show(form.own.fields(Group::Last));
    if form.pick < new {
        host.show([Field::toggle("weld_library_delete", tr!("ui.weld.library.delete"), &mut form.delete)]);
        if form.delete {
            host.show([Field::warning("weld_library_deletes", tr!("ui.weld.library.deletes"))]);
        }
    }
    enter
}

/// The form in the Welds folder's menu, once the library holds something: before that, and where it cannot be read,
/// search alone opens it.
pub(crate) fn menu_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    let held = app.session.weld_library_kinds();
    let any = held.procedures || held.fillers;
    any.then(|| crate::ui_kit::Item::action(SET, tr!("ui.weld.library.menu.papers"), "weld")).into_iter().collect()
}

/// What the document covers.
fn cover_rows(host: &mut impl ToolBody, form: &mut Form) -> bool {
    let labels: Vec<String> = TYPES.iter().map(|kind| format!("ui.weld.type.{kind}")).collect();
    let kinds: Vec<Field<'_>> =
        TYPES.iter().zip(&labels).zip(&mut form.kinds).map(|((kind, label), on)| Field::toggle(kind, tr_by_id(label), on)).collect();
    let mut fields = vec![Field::hint("cover_hint", tr!("ui.weld.library.cover_hint"))];
    fields.extend(form.cover.fields(Group::First));
    fields.push(Field::section("weld_kinds", tr!("ui.weld.library.weld_kinds"), true, kinds));
    host.show([Field::section("cover", tr!("ui.weld.library.cover"), true, fields)])
}

/// A procedure's runs.
fn run_rows(host: &mut impl ToolBody, form: &mut Form, doc: &Document) -> bool {
    let (mut enter, mut gone) = (false, None);
    for (at, run) in form.runs.iter_mut().enumerate() {
        let (id, label) = (format!("weld_run_{at}"), tr!("ui.weld.library.run", number = &(at + 1).to_string()));
        let (mut remove, new) = (false, is_empty(&run.was));
        let mut fields = run.fields(Group::First);
        fields.push(Field::action("weld_run_remove", tr!("ui.weld.library.run_remove"), true, &mut remove));
        enter |= host.show([Field::section(&id, &label, new, fields)]);
        if remove {
            gone = Some(at);
        }
    }
    if let Some(at) = gone {
        form.runs.remove(at);
    }
    let mut add = false;
    host.show([Field::action("weld_run_add", tr!("ui.weld.library.run_add"), form.runs.len() < MAX_LISTED, &mut add)]);
    if add {
        form.runs.push(Part::new(RUN, None, doc));
    }
    enter
}

/// What the form takes from the user, for the registry test of the commands that open a tool
/// ([`crate::tools::REGISTRATIONS`]): every input of `weld.library.set`, by the row it is set in.
pub(crate) fn definition() -> Result<(NodeId, Vec<Mode>), String> {
    Ok((node("weld_library")?, vec![definition_of(Of::Procedure)?, definition_of(Of::Filler)?]))
}

fn node(path: &str) -> Result<NodeId, String> {
    NodeId::new(path).map_err(|e| format!("{path}: {e}"))
}

/// The input a row sets, inside `of` of the command; a list's one member stands for all.
fn input_of(row: &Row, of: &str) -> String {
    let list = if matches!(row.is, Is::List | Is::Names) { "[]" } else { "" };
    format!("{of}.{}{list}", row.key)
}

fn definition_of(of: Of) -> Result<Mode, String> {
    let doc = Document::default();
    let part = |rows| Part::new(rows, None, &doc);
    let (mut own, mut cover, mut filler, mut run) = (part(PROCEDURE), part(COVER), part(FILLER), part(RUN));
    let mut kinds = [false; TYPES.len()];
    let (mut what, mut entry, mut form, mut preliminary, mut delete) = (0, 0, 0, false, false);

    // Every input with the row it is set in, or with none in the other of the two forms.
    let mut set: Vec<(Option<String>, Option<String>)> = Vec::new();
    let procedure = of == Of::Procedure;
    let here = |shown: bool, path: String| shown.then_some(path);
    for row in PROCEDURE {
        let path = match row.group {
            Group::First | Group::Last => row.key.to_owned(),
            Group::Work => format!("work/{}", row.key),
            Group::Heat => format!("heat/{}", row.key),
        };
        set.push((Some(input_of(row, "procedure")), here(procedure, path)));
    }
    set.extend(COVER.iter().map(|row| (Some(input_of(row, "procedure.cover")), here(procedure, format!("cover/{}", row.key)))));
    set.extend(RUN.iter().map(|row| (Some(input_of(row, "procedure.runs[]")), here(procedure, format!("weld_run_0/{}", row.key)))));
    set.extend(FILLER.iter().map(|row| (Some(input_of(row, "procedure.filler")), here(procedure, format!("filler/{}", row.key)))));
    set.extend(FILLER.iter().map(|row| (Some(input_of(row, "filler")), here(!procedure, row.key.to_owned()))));
    set.push((Some("procedure.preliminary".to_owned()), here(procedure, "preliminary".to_owned())));
    set.push((Some("procedure.filler.form".to_owned()), here(procedure, "filler/form".to_owned())));
    set.push((Some("filler.form".to_owned()), here(!procedure, "form".to_owned())));
    // (a switch for each kind of weld, together one list)
    let mut covers = Some("procedure.cover.weld_kinds[]".to_owned());
    if procedure {
        set.extend(TYPES.iter().map(|kind| (covers.take(), Some(format!("cover/weld_kinds/{kind}")))));
    }
    set.extend(covers.map(|kinds| (Some(kinds), None)));
    // (which entry the form is about: the command knows it by its number or its designation)
    set.extend(["weld_library_what", "weld_library_entry", "weld_library_delete"].map(|row| (None, Some(row.to_owned()))));

    let mut rows = vec![Field::choice("weld_library_what", "", &mut what, &[]), Field::choice("weld_library_entry", "", &mut entry, &[])];
    let mut filled = filler.fields(Group::First);
    filled.push(Field::choice("form", "", &mut form, &[]));
    if procedure {
        rows.push(Field::toggle("preliminary", "", &mut preliminary));
        let mut covered = cover.fields(Group::First);
        covered.push(Field::section("weld_kinds", "", true, TYPES.iter().zip(&mut kinds).map(|(kind, on)| Field::toggle(kind, "", on)).collect()));
        rows.push(Field::section("cover", "", true, covered));
        rows.push(Field::section("filler", "", true, filled));
        rows.push(Field::section("weld_run_0", "", true, run.fields(Group::First)));
        let (mut work, mut heat) = (Vec::new(), Vec::new());
        for (row, text) in own.rows.iter().zip(&mut own.texts) {
            let field = Field::text(row.key, "", text, "");
            match row.group {
                Group::First | Group::Last => rows.push(field),
                Group::Work => work.push(field),
                Group::Heat => heat.push(field),
            }
        }
        rows.extend([Field::section("work", "", true, work), Field::section("heat", "", true, heat)]);
    } else {
        rows.extend(filled);
    }
    rows.push(Field::toggle("weld_library_delete", "", &mut delete));

    let mut inputs = Vec::new();
    for (parameter, row) in &set {
        let route = match row {
            Some(row) => Route::Panel(node(&format!("weld_library/{row}"))?),
            None => Route::System { reason: "a row of the form's other half, which its first row turns to" },
        };
        inputs.push(Input { parameter: parameter.as_deref(), route });
    }
    Mode::bind(node(if procedure { "procedure" } else { "filler" })?, &node("weld_library")?, &rows, &inputs, None)
}

#[cfg(test)]
#[path = "dialogs_weld_library_tests.rs"]
mod tests;
