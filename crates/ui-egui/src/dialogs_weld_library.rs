//! The form that enters or changes one entry of the user's own weld library (#24180 W38, W72): a welding
//! procedure or a filler (`weld.library.set`), or a welder's certificate (`weld.library.certificate.set`).
//! What stands in it is what the user's document says. For a certificate to ISO 9606-1 the form can propose
//! what the test piece covers, for the user to hold against the certificate and change. Nothing says that a
//! procedure or a welder is qualified. Opening it writes nothing: a library begins with the first OK.
//!
//! A certificate is about a person: what the form holds of one stands in no picture the app takes, no
//! problem report and no answer to an agent ([`commands`], `Debug`, [`show_unnamed`]).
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
use solidcraft_engine::doc::weld_certificate::iso9606;
use solidcraft_engine::doc::weld_procedure::MAX_LISTED;
use solidcraft_ui_text::tr_by_id;
use std::sync::Arc;

const SET: &str = "weld.library.set";
const SET_CERTIFICATE: &str = "weld.library.certificate.set";

/// What an entry is.
#[derive(Clone, Copy, PartialEq)]
enum Of {
    Procedure,
    Filler,
    Certificate,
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

/// A row of the form: a field of the record at `key`, one inside another apart by `/`.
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
    row(Group::First, "thickness_mm/min", "ui.weld.library.thickness_min", Is::Length, ""),
    row(Group::First, "thickness_mm/max", "ui.weld.library.thickness_max", Is::Length, ""),
    row(Group::First, "outside_diameter_mm/min", "ui.weld.library.diameter_min", Is::Length, ""),
    row(Group::First, "outside_diameter_mm/max", "ui.weld.library.diameter_max", Is::Length, ""),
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
const CERTIFICATE: &[Row] = &[
    row(Group::First, "welder_id", "ui.weld.library.welder_id", Is::Text, ""),
    row(Group::First, "certificate_no", "ui.weld.library.certificate_no", Is::Text, ""),
    row(Group::First, "name", "ui.weld.library.welder_name", Is::Text, ""),
    row(Group::First, "standard", "ui.weld.library.standard", Is::Text, "ISO 9606-1"),
    row(Group::First, "code", "ui.weld.library.code", Is::Text, ""),
    row(Group::First, "valid_until", "ui.weld.library.valid_until", Is::Text, "2030-12-31"),
    row(Group::Last, "progression", "ui.weld.library.progression", Is::Text, ""),
    row(Group::Last, "backing", "ui.weld.library.backing", Is::Text, ""),
    row(Group::Last, "filler_group", "ui.weld.library.filler_group", Is::Text, "FM1"),
    row(Group::Last, "filler_types", "ui.weld.library.test.type", Is::Text, "S, M"),
    row(Group::Last, "layers", "ui.weld.library.test.layer", Is::Text, "sl, ml"),
    row(Group::Last, "note", "ui.weld.library.note", Is::Text, ""),
];
/// A further range of a certificate.
const MORE: &[Row] = &[
    row(Group::First, "cover/processes", "ui.weld.library.processes", Is::List, "141+135"),
    row(Group::First, "cover/weld_kinds", "ui.weld.library.weld_kinds", Is::Names, "butt; fillet"),
    row(Group::First, "cover/positions", "ui.weld.library.positions", Is::List, "PA, PB"),
    row(Group::First, "cover/material_group", "ui.weld.library.material_group", Is::Text, ""),
    row(Group::First, "cover/thickness_mm/min", "ui.weld.library.thickness_min", Is::Length, ""),
    row(Group::First, "cover/thickness_mm/max", "ui.weld.library.thickness_max", Is::Length, ""),
    row(Group::First, "cover/outside_diameter_mm/min", "ui.weld.library.diameter_min", Is::Length, ""),
    row(Group::First, "cover/outside_diameter_mm/max", "ui.weld.library.diameter_max", Is::Length, ""),
    row(Group::First, "backing", "ui.weld.library.backing", Is::Text, "ss mb"),
    row(Group::First, "filler_group", "ui.weld.library.filler_group", Is::Text, "FM1"),
    row(Group::First, "filler_types", "ui.weld.library.test.type", Is::Text, "S, M"),
    row(Group::First, "layers", "ui.weld.library.test.layer", Is::Text, "sl, ml"),
];

impl Row {
    /// Its text in the saved record `was`; a length in the design's unit.
    fn shown(&self, was: &Value, doc: &Document) -> String {
        let Some(value) = was.pointer(&format!("/{}", self.key)) else { return String::new() };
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
    let Some((part, rest)) = key.split_once('/') else {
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

/// A further range of a certificate as the library saves it.
fn further_range(range: &iso9606::Range, backing: &str, types: &str, layers: &str) -> Result<Value, String> {
    let mut made = json!({ "cover": serde_json::to_value(&range.cover).map_err(|e| e.to_string())? });
    let groups = range.filler_groups.as_deref().unwrap_or_default();
    for (key, text) in [("backing", backing), ("filler_group", groups), ("filler_types", types), ("layers", layers)] {
        set(&mut made, key, Some(text).filter(|text| !text.is_empty()).map(|text| json!(text)));
    }
    Ok(made)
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

/// The test piece a range is proposed from. It is not kept: the certificate's designation says it.
#[derive(Clone, Default, PartialEq)]
struct Test {
    fillet: bool,
    process: String,
    pipe: bool,
    thickness: String,
    diameter: String,
    position: usize,
    /// None, then [`iso9606::FILLER_GROUPS`].
    filler_group: usize,
    /// None, then [`iso9606::filler_types`] of the process.
    filler_type: usize,
    /// None, then [`iso9606::BACKINGS`]; of a butt weld.
    backing: usize,
    /// None, single, several; of a fillet weld, or of the butt weld one was tested with.
    layers: usize,
    /// A butt weld with a supplementary fillet weld test piece (5.4 e).
    fillets: bool,
    /// None, leftward, rightward; in 311.
    direction: usize,
    /// What was put in the note, the backing, the filler's types and the layers for the test piece proposed last.
    noted: String,
    backed: String,
    typed: String,
    layered: String,
    /// The further range of fillet welds put in with it.
    added: Option<Value>,
    /// What is told of the range proposed last, or why there is none.
    told: Option<String>,
    refused: Option<String>,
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
    /// A certificate's further ranges.
    more: Vec<Part>,
    preliminary: bool,
    /// Multiple electrodes: not said, yes, no.
    electrodes: usize,
    test: Test,
    delete: bool,
    /// "Export with Certificates" was clicked ([`export_asked`]).
    export: bool,
}

impl std::fmt::Debug for Form {
    /// Nothing of it: a problem report prints the open form, and a certificate is about a person.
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
    let of = match id {
        SET => Of::Procedure,
        SET_CERTIFICATE => Of::Certificate,
        _ => return None,
    };
    let doc = &app.session.doc;
    let empty = || Part::new(&[], None, doc);
    let mut form = Form {
        of,
        held: None,
        pick: 0,
        loaded: None,
        own: empty(),
        cover: empty(),
        kinds: Vec::new(),
        filler: empty(),
        filler_form: 0,
        runs: Vec::new(),
        more: Vec::new(),
        preliminary: false,
        electrodes: 0,
        test: Test::default(),
        delete: false,
        export: false,
    };
    form.fill(None, doc);
    Some((Kind::WeldLibrary(Box::new(form)), Vec::new()))
}

/// The command whose name and icon the form has.
pub fn command_id(form: &Form) -> &'static str {
    if form.of == Of::Certificate { SET_CERTIFICATE } else { SET }
}

pub fn title(form: &Form) -> &'static str {
    if form.of == Of::Certificate { "cmd.weld.library.certificate.set" } else { "cmd.weld.library.set" }
}

/// What each entry of `held` is known by: no two have the same.
fn names(held: &WeldLibraryHeld, of: Of) -> Vec<Vec<&str>> {
    match of {
        Of::Procedure => held.procedures.iter().map(|own| vec![own.number.as_str()]).collect(),
        Of::Filler => held.fillers.iter().map(|own| vec![own.designation.as_str()]).collect(),
        Of::Certificate => held.certificates.iter().map(|own| vec![own.welder_id.as_str(), own.certificate_no.as_str()]).collect(),
    }
}

impl Form {
    /// The rows filled from the saved record `was`; empty for a new entry.
    fn fill(&mut self, was: Option<&Value>, doc: &Document) {
        let at = |key: &str| was.and_then(|was| was.get(key));
        let (own, filler) = match self.of {
            Of::Procedure => (PROCEDURE, at("filler")),
            Of::Filler => (&[] as &[Row], was),
            Of::Certificate => (CERTIFICATE, None),
        };
        self.own = Part::new(own, was, doc);
        self.cover = Part::new(COVER, at("cover"), doc);
        self.filler = Part::new(FILLER, filler, doc);
        let kinds = at("cover").and_then(|cover| cover.get("weld_kinds")).and_then(Value::as_array);
        self.kinds = TYPES.iter().map(|kind| kinds.is_some_and(|kinds| kinds.iter().any(|own| own.as_str() == Some(*kind)))).collect();
        let form = filler.and_then(|filler| filler.get("form")).and_then(Value::as_str).unwrap_or_default();
        self.filler_form = FILLER_FORMS.iter().position(|own| *own == form).unwrap_or(0);
        self.runs = at("runs").and_then(Value::as_array).into_iter().flatten().map(|run| Part::new(RUN, Some(run), doc)).collect();
        self.more = at("more").and_then(Value::as_array).into_iter().flatten().map(|own| Part::new(MORE, Some(own), doc)).collect();
        self.preliminary = at("preliminary").and_then(Value::as_bool).unwrap_or(false);
        self.electrodes = at("multiple_electrodes").and_then(Value::as_bool).map_or(0, |several| if several { 1 } else { 2 });
        self.test = Test::default();
        self.delete = false;
    }

    /// Fill in what the test piece covers by ISO 9606-1, in place of what stands there, or `further`: as one more range
    /// beside it.
    fn propose(&mut self, doc: &Document, further: bool) -> Result<String, String> {
        let size = |label: &'static str, text: &str| {
            length_input::no_definition(text, label)?;
            length_input::eval_or_zero(doc, text, ValueKind::Length).map_err(|why| format!("{label}: {why}"))
        };
        let of = |rows: &Part, key: &str| {
            rows.rows.iter().zip(&rows.texts).find(|(row, _)| row.key == key).map(|(_, text)| text.trim().to_owned()).unwrap_or_default()
        };
        let standard = of(&self.own, "standard");
        if !standard.is_empty() && !standard.contains("9606-1") {
            return Err(tr!("ui.weld.library.test.other_standard").to_owned());
        }
        let (test, places) = (&self.test, iso9606::positions(self.test.fillet, self.test.pipe));
        let process = test.process.trim().to_ascii_uppercase();
        let tested = iso9606::Tested {
            fillet: test.fillet,
            process: &process,
            thickness_mm: size(tr!("ui.weld.library.test.thickness"), &test.thickness)?,
            pipe_mm: if test.pipe { Some(size(tr!("ui.weld.library.test.diameter"), &test.diameter)?) } else { None },
            position: places.get(test.position).copied().unwrap_or_default(),
            filler_group: test.filler_group.checked_sub(1).and_then(|at| iso9606::FILLER_GROUPS.get(at)).copied(),
        };
        let range = iso9606::range(&tested).map_err(|missing| {
            let why = match missing {
                iso9606::Missing::Process => tr!("ui.weld.library.test.no_process"),
                iso9606::Missing::Position => tr!("ui.weld.library.test.no_position"),
                iso9606::Missing::Size => tr!("ui.weld.library.test.no_size"),
                iso9606::Missing::FillerGroup => tr!("ui.weld.library.test.no_group"),
            };
            why.to_owned()
        })?;
        if range.own_material && of(&self.cover, "material_group").is_empty() && of(&self.cover, "materials").is_empty() {
            return Err(tr!("ui.weld.library.test.no_material").to_owned());
        }

        let named = |on: &str| match on {
            "processes" => tr!("ui.weld.papers.on.process"),
            "weld_kinds" => tr!("ui.weld.papers.on.weld_type"),
            "positions" => tr!("ui.weld.papers.on.position"),
            "thickness_mm" => tr!("ui.weld.papers.on.thickness"),
            "outside_diameter_mm" => tr!("ui.weld.papers.on.diameter"),
            _ => tr!("ui.weld.papers.on.filler_group"),
        };
        let from = range.from.iter().map(|(on, place)| format!("{}: {place}", named(on))).collect::<Vec<_>>().join("; ");
        let mut told = vec![tr!("ui.weld.library.test.proposed", from = &from)];
        if !test.pipe {
            told.push(tr!("ui.weld.library.test.turning", diameter = &length_input::precise(doc, 75.0)));
        }
        if range.no_plates {
            told.push(tr!("ui.weld.library.test.no_plates").to_owned());
        }
        if range.layers {
            told.push(tr!("ui.weld.library.test.layers").to_owned());
        }
        if range.own_material {
            told.push(tr!("ui.weld.library.test.own_material").to_owned());
        }
        if iso9606::dip_open(&process) {
            told.push(tr!("ui.weld.library.test.dip", process = &process));
        }
        let mut types = String::new();
        let kind = test.filler_type.checked_sub(1).and_then(|at| iso9606::filler_types(&process).get(at));
        if let Some((covered, table)) = kind.and_then(|kind| iso9606::covered_types(&process, kind)) {
            told.push(tr!("ui.weld.library.test.type.told", types = &covered, table = table));
            types = covered;
        }
        let mut layers = "";
        if (test.fillet || test.fillets) && test.layers > 0 {
            layers = iso9606::layers(test.layers > 1);
            told.push(tr!("ui.weld.library.test.layer.told", layers = layers));
        }
        // what no row of the certificate holds goes in its note
        let mut noted = String::new();
        if let Some(way) = ["lw", "rw"].get(test.direction.wrapping_sub(1)).copied().filter(|_| process == "311") {
            told.push(tr!("ui.weld.library.test.direction.told", direction = way));
            noted = format!("311 {way} (5.9)");
        }
        let backing = test.backing.checked_sub(1).filter(|_| !test.fillet).and_then(|at| iso9606::BACKINGS.get(at));
        let backing = backing.and_then(|own| iso9606::backings(own)).map(|own| own.join(", ")).unwrap_or_default();
        let fillets = if test.fillets && !test.fillet {
            let covered = iso9606::supplementary(&tested).map_err(|_| tr!("ui.weld.library.test.no_position").to_owned())?;
            told.push(tr!("ui.weld.library.test.fillets.told").to_owned());
            Some(further_range(&covered, "", &types, layers)?)
        } else {
            None
        };
        let layers = if test.fillet { layers } else { "" };
        told.push(tr!("ui.weld.library.test.confirm").to_owned());
        told.push(tr!("ui.weld.library.test.not_worked_out").to_owned());
        if further {
            let mut own = further_range(&range, &backing, &types, layers)?;
            if range.own_material {
                // (without filler the tested material group alone is covered)
                let group = of(&self.cover, "material_group");
                if group.is_empty() {
                    return Err(tr!("ui.weld.library.test.no_material").to_owned());
                }
                set(&mut own, "cover/material_group", Some(json!(group)));
            }
            for one in std::iter::once(own).chain(fillets) {
                // (asked for twice, it is there once)
                if !self.more.iter().any(|had| had.was == one) {
                    self.more.push(Part::new(MORE, Some(&one), doc));
                }
            }
            return Ok(told.join(" "));
        }

        let cover = serde_json::to_value(&range.cover).map_err(|e| e.to_string())?;
        for (row, text) in self.cover.rows.iter().zip(&mut self.cover.texts) {
            // (materials: with filler the standard bounds none, 5.5.2; without, the user has entered the tested one)
            if !matches!(row.key, "materials" | "material_group") {
                *text = row.shown(&cover, doc);
            }
        }
        self.kinds = TYPES.iter().map(|kind| range.cover.weld_kinds.iter().any(|own| own == kind)).collect();
        let groups = range.filler_groups.unwrap_or_default();
        // (the user's own words stay: what the last proposal put there does not)
        let ours = |text: &str, last: &str| text.trim().is_empty() || text == last;
        for (row, text) in self.own.rows.iter().zip(&mut self.own.texts) {
            match row.key {
                // (none where the test piece has none: one of another test piece would say too much)
                "filler_group" => text.clone_from(&groups),
                "backing" if ours(text, &self.test.backed) => text.clone_from(&backing),
                "backing" if !backing.is_empty() && *text != backing => {
                    told.push(tr!("ui.weld.library.test.kept", backing = &backing));
                }
                "filler_types" if ours(text, &self.test.typed) => text.clone_from(&types),
                "layers" if ours(text, &self.test.layered) => layers.clone_into(text),
                "note" if ours(text, &self.test.noted) => text.clone_from(&noted),
                "standard" if text.trim().is_empty() => *text = "ISO 9606-1".to_owned(),
                _ => {}
            }
        }
        (self.test.noted, self.test.backed, self.test.typed, self.test.layered) = (noted, backing, types, layers.to_owned());
        // (the fillet welds of the test piece before go, unless the user changed them)
        let last = self.test.added.take();
        self.more.retain(|own| Some(&own.was) != last.as_ref() || own.texts != own.first);
        if let Some(fillets) = &fillets {
            self.more.push(Part::new(MORE, Some(fillets), doc));
        }
        self.test.added = fillets;
        Ok(told.join(" "))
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
        if self.of == Of::Certificate {
            set(&mut made, "multiple_electrodes", (self.electrodes > 0).then(|| json!(self.electrodes == 1)));
            let mut more = self.more.iter().map(|own| own.record(doc)).collect::<Result<Vec<_>, _>>()?;
            more.retain(|own| !is_empty(own));
            set(&mut made, "more", (!more.is_empty()).then(|| json!(more)));
            return Ok(made);
        }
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
        if let Some(name) = picked.filter(|_| self.delete) {
            return Ok(match (self.of, name.as_slice()) {
                (Of::Certificate, [welder, number]) => ("weld.library.certificate.delete", json!({"welder_id": welder, "certificate_no": number})),
                (Of::Filler, _) => ("weld.library.delete", json!({"filler": name.first()})),
                _ => ("weld.library.delete", json!({"procedure": name.first()})),
            });
        }
        let made = self.record(doc)?;
        let (key, named): (_, &[&str]) = match self.of {
            Of::Procedure => ("procedure", &["number"]),
            Of::Filler => ("filler", &["designation"]),
            Of::Certificate => ("certificate", &["welder_id", "certificate_no"]),
        };
        let name: Vec<&str> = named.iter().map(|field| made.get(*field).and_then(Value::as_str).unwrap_or_default()).collect();
        if name.contains(&"") {
            let why = if self.of == Of::Certificate { tr!("ui.weld.library.unnamed_certificate") } else { tr!("ui.weld.library.unnamed") };
            return Err(why.to_owned());
        }
        // (the command would put it in place of the other one, unasked)
        if names(now.unwrap_or(found), self.of).iter().any(|own| *own == name && Some(own) != picked) {
            return Err(tr!("ui.weld.library.taken").to_owned());
        }
        Ok((command_id(self), json!({ key: made })))
    }
}

/// What OK runs, as `ui.inspect` and a problem report tell it: of a certificate, which is about a person,
/// nothing ([`run`]).
pub fn commands(app: &SolveApp, form: &Form) -> Result<Vec<(String, Value)>, String> {
    if form.of == Of::Certificate {
        return Ok(Vec::new());
    }
    form.asked(&app.session.doc, None).map(|(id, params)| vec![(id.to_owned(), params)])
}

pub fn run(app: &mut SolveApp, form: &Form) -> Result<(), String> {
    let now = app.session.weld_library_held()?;
    let (id, params) = form.asked(&app.session.doc, Some(&now))?;
    app.run(id, params).map(drop)
}

/// Show `list`, whose entries are about people. A dropdown publishes each entry under its text, and `ui.handles`
/// and `ui.at` tell those names to any program on the control channel: of this one only the row is published.
fn show_unnamed(host: &mut impl ToolBody, label: &str, list: Field<'_>) {
    let row = format!("dialog:{label}");
    let at = solidcraft_ui_registry::isolated(|| {
        host.show([list]);
        solidcraft_ui_registry::handle_at(&row)
    });
    if let Some(at) = at {
        solidcraft_ui_registry::publish_handle(&row, at);
    }
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, form: &mut Form) -> bool {
    let held = match form.held.get_or_insert_with(|| app.session.weld_library_held().map(Arc::new)) {
        Ok(held) => held.clone(),
        Err(why) => {
            host.show([Field::warning("weld_library_unread", &crate::i18n::tr_diagnostic(why))]);
            return false;
        }
    };
    if form.of == Of::Certificate {
        if crate::notice_host::pictured(app) {
            host.show([Field::hint("weld_library_pictured", tr!("ui.weld.library.pictured"))]);
            return false;
        }
    } else {
        let mut filler = usize::from(form.of == Of::Filler);
        let options = [tr!("ui.weld.library.procedure"), tr!("ui.weld.library.filler")];
        host.show([Field::choice("weld_library_what", tr!("ui.weld.library.what"), &mut filler, &options)]);
        let of = if filler == 1 { Of::Filler } else { Of::Procedure };
        if of != form.of {
            (form.of, form.loaded) = (of, None);
        }
    }
    let mut entries: Vec<String> = names(&held, form.of).iter().map(|name| name.join(" · ")).collect();
    let new = entries.len();
    entries.push(tr!("ui.weld.library.new").to_owned());
    if form.loaded.is_none() {
        form.pick = new;
    }
    if new > 0 {
        let options: Vec<&str> = entries.iter().map(String::as_str).collect();
        let label = tr!("ui.weld.library.entry");
        let list = Field::choice("weld_library_entry", label, &mut form.pick, &options);
        if form.of == Of::Certificate {
            show_unnamed(host, label, list);
        } else {
            host.show([list]);
        }
    }
    let doc = &app.session.doc;
    if form.loaded != Some(form.pick) {
        let was = match form.of {
            Of::Procedure => held.procedures.get(form.pick).and_then(|own| serde_json::to_value(own).ok()),
            Of::Filler => held.fillers.get(form.pick).and_then(|own| serde_json::to_value(own).ok()),
            Of::Certificate => held.certificates.get(form.pick).and_then(|own| serde_json::to_value(own).ok()),
        };
        form.fill(was.as_ref(), doc);
        form.loaded = Some(form.pick);
    }

    let mut enter = host.show(form.own.fields(Group::First));
    if form.of == Of::Procedure {
        host.show([Field::toggle("preliminary", tr!("ui.weld.library.preliminary"), &mut form.preliminary)]);
    }
    if form.of == Of::Certificate {
        test_rows(host, form, doc);
    }
    if form.of != Of::Filler {
        enter |= cover_rows(host, form);
    }
    if form.of == Of::Certificate {
        enter |= more_rows(host, form, doc);
    }
    if form.of != Of::Certificate {
        let forms = FILLER_FORM_LABELS.map(tr_by_id);
        let mut fields = form.filler.fields(Group::First);
        fields.push(Field::choice("form", tr!("ui.weld.library.form"), &mut form.filler_form, &forms));
        if form.of == Of::Procedure {
            fields = vec![Field::section("filler", tr!("ui.weld.library.filler"), true, fields)];
        }
        enter |= host.show(fields);
    }
    if form.of == Of::Procedure {
        for (id, label, group) in [("work", tr!("ui.weld.library.work"), Group::Work), ("heat", tr!("ui.weld.library.heat"), Group::Heat)] {
            enter |= host.show([Field::section(id, label, true, form.own.fields(group))]);
        }
        enter |= run_rows(host, form, doc);
    }
    enter |= host.show(form.own.fields(Group::Last));
    if form.of == Of::Certificate {
        let options = [tr!("ui.weld.library.not_said"), tr!("ui.weld.library.yes"), tr!("ui.weld.library.no")];
        host.show([Field::choice("multiple_electrodes", tr!("ui.weld.library.electrodes"), &mut form.electrodes, &options)]);
    }
    if form.pick < new {
        host.show([Field::toggle("weld_library_delete", tr!("ui.weld.library.delete"), &mut form.delete)]);
        if form.delete {
            host.show([Field::warning("weld_library_deletes", tr!("ui.weld.library.deletes"))]);
        }
    }
    if form.of == Of::Certificate && !held.certificates.is_empty() {
        host.show([
            Field::action("weld_library_export", tr!("ui.weld.library.export"), true, &mut form.export),
            Field::hint("weld_library_export_hint", tr!("ui.weld.library.export.hint")),
        ]);
    }
    enter
}

/// The forms in the Welds folder's menu, each once the library holds something of its kind: before that, and where it
/// cannot be read, search alone opens them.
pub(crate) fn menu_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    if cfg!(target_arch = "wasm32") {
        return Vec::new();
    }
    let held = app.session.weld_library_kinds();
    let rows = [
        (held.procedures || held.fillers, SET, tr!("ui.weld.library.menu.papers")),
        (held.certificates, SET_CERTIFICATE, tr!("ui.weld.library.menu.certificates")),
    ];
    rows.into_iter().filter(|(any, ..)| *any).map(|(_, id, label)| crate::ui_kit::Item::action(id, label, "weld")).collect()
}

/// Once the form's button was clicked: the user picks a file, and the library as it is saved is written there with its
/// certificates. The click lets this one command say whose they are ([`private_data::telling`]): it answers nobody else.
/// Neither the file's name nor a reason is told, for a program outside can read the status line.
pub(crate) fn export_asked(app: &mut SolveApp, form: &mut Form) {
    use solidcraft_engine::private_data;
    if !std::mem::take(&mut form.export) {
        return;
    }
    app.pick_save("weld-library.json", &["json"], |app, path| {
        let Some(path) = path else { return };
        let params = json!({ "path": path, "certificates": true });
        let written = private_data::telling(true, || app.run("weld.library.export", params)).is_ok();
        // (no chat was told: the next one is not closed for it)
        let _ = private_data::was_told();
        let said = if written { tr!("ui.weld.library.exported") } else { tr!("ui.weld.library.not_exported") };
        app.set_localized_status(said.to_owned(), !written);
    });
}

/// The test piece, and what ISO 9606-1 gives for it. Folded: nothing is proposed unasked.
fn test_rows(host: &mut impl ToolBody, form: &mut Form, doc: &Document) {
    let test = &mut form.test;
    let before = test.clone();
    let places = iso9606::positions(test.fillet, test.pipe);
    let groups: Vec<&str> = std::iter::once(tr!("ui.weld.library.not_said")).chain(iso9606::FILLER_GROUPS.iter().copied()).collect();
    let (mut asked, mut further) = (false, false);
    let (fillet, pipe, fillets) = (test.fillet, test.pipe, test.fillets);
    let gas = test.process.trim() == "311";
    let types_of = |process: &str| iso9606::filler_types(&process.trim().to_ascii_uppercase());
    let own_types = types_of(&test.process);
    let not_said = tr!("ui.weld.library.not_said");
    let types: Vec<&str> = std::iter::once(not_said).chain(own_types.iter().copied()).collect();
    let backings: Vec<&str> = std::iter::once(not_said).chain(iso9606::BACKINGS.iter().copied()).collect();
    let layers = [not_said, tr!("ui.weld.library.test.layer.single"), tr!("ui.weld.library.test.layer.multi")];
    let ways = [not_said, tr!("ui.weld.library.test.direction.left"), tr!("ui.weld.library.test.direction.right")];
    let mut fields = vec![
        Field::binary("test_weld", tr!("ui.weld.library.test.weld"), &mut test.fillet, ["ui.weld.type.butt", "ui.weld.type.fillet"]),
        Field::text("test_process", tr!("ui.weld.library.run.process"), &mut test.process, "135"),
        Field::binary(
            "test_product",
            tr!("ui.weld.library.test.product"),
            &mut test.pipe,
            ["ui.weld.library.test.plate", "ui.weld.library.test.pipe"],
        ),
        Field::text("test_thickness", tr!("ui.weld.library.test.thickness"), &mut test.thickness, ""),
    ];
    if pipe {
        fields.push(Field::text("test_diameter", tr!("ui.weld.library.test.diameter"), &mut test.diameter, ""));
        fields.push(Field::hint("test_hollow", tr!("ui.weld.library.test.hollow")));
    }
    fields.push(Field::choice("test_position", tr!("ui.weld.library.test.position"), &mut test.position, &places));
    fields.push(Field::choice("test_filler_group", tr!("ui.weld.library.filler_group"), &mut test.filler_group, &groups));
    if !own_types.is_empty() {
        fields.push(Field::choice("test_filler_type", tr!("ui.weld.library.test.type"), &mut test.filler_type, &types));
    }
    if gas {
        fields.push(Field::choice("test_direction", tr!("ui.weld.library.test.direction"), &mut test.direction, &ways));
    }
    if !fillet {
        fields.push(Field::choice("test_backing", tr!("ui.weld.library.backing"), &mut test.backing, &backings));
        fields.push(Field::toggle("test_fillets", tr!("ui.weld.library.test.fillets"), &mut test.fillets));
    }
    if fillet || fillets {
        fields.push(Field::choice("test_layers", tr!("ui.weld.library.test.layer"), &mut test.layers, &layers));
    }
    fields.push(Field::hint("test_several", tr!("ui.weld.library.test.several")));
    fields.push(Field::action("test_propose", tr!("ui.weld.library.test.propose"), true, &mut asked));
    fields.push(Field::action("test_further", tr!("ui.weld.library.test.further"), true, &mut further));
    fields.extend(test.refused.iter().map(|why| Field::warning("test_refused", why)));
    fields.extend(test.told.iter().map(|line| Field::hint("test_told", line)));
    host.show([Field::section("test", tr!("ui.weld.library.test"), false, fields)]);
    // what was told is of another test piece now
    if *test != before {
        (test.told, test.refused) = (None, None);
    }
    // the list of another process has other types
    if types_of(&test.process) != own_types {
        test.filler_type = 0;
    }
    // the position picked stays the one picked, in the list of the other weld or product
    if (test.fillet, test.pipe) != (fillet, pipe) {
        let picked = places.get(test.position);
        let now = iso9606::positions(test.fillet, test.pipe);
        test.position = now.iter().position(|place| Some(place) == picked).unwrap_or(0);
    }
    if asked || further {
        let made = form.propose(doc, further);
        (form.test.told, form.test.refused) = match made {
            Ok(told) => (Some(told), None),
            Err(why) => (None, Some(why)),
        };
    }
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

/// A certificate's further ranges.
fn more_rows(host: &mut impl ToolBody, form: &mut Form, doc: &Document) -> bool {
    let (mut enter, mut gone) = (false, None);
    for (at, own) in form.more.iter_mut().enumerate() {
        let (id, label) = (format!("weld_range_{at}"), tr!("ui.weld.library.more", number = &(at + 1).to_string()));
        let (mut remove, new) = (false, is_empty(&own.was));
        let mut fields = own.fields(Group::First);
        fields.push(Field::action("weld_range_remove", tr!("ui.weld.library.more_remove"), true, &mut remove));
        enter |= host.show([Field::section(&id, &label, new, fields)]);
        if remove {
            gone = Some(at);
        }
    }
    if let Some(at) = gone {
        form.more.remove(at);
    }
    let mut add = false;
    host.show([
        Field::action("weld_range_add", tr!("ui.weld.library.more_add"), form.more.len() < MAX_LISTED, &mut add),
        Field::hint("weld_range_hint", tr!("ui.weld.library.more_hint")),
    ]);
    if add {
        form.more.push(Part::new(MORE, None, doc));
    }
    enter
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

#[cfg(test)]
#[path = "dialogs_weld_library_tests.rs"]
mod tests;
