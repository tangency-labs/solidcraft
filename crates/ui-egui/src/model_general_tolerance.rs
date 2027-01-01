//! General Tolerance (#36553), a tool of the model's Annotate mode: the general tolerance of a component,
//! for its lengths and angles by a table and for its surfaces by a profile, and which tolerance holds for a
//! dimension or a face picked in it, with where that is from.
//!
//! - It starts from the command search, from the Annotations folder's and an annotation plane's menu, and
//!   from a plane dimension's menu, which picks that dimension.
//! - What OK would change is said before it: `annotation.general.set` with `dry_run`, asked again only when
//!   a field, the design or the model changed.
//! - OK is `annotation.general.set`, one undo step. With nothing left in the fields it is
//!   `annotation.general.clear`.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use solidcraft_engine::doc::annotations::general::{Covers, Edition, GeneralSpecification};
use solidcraft_engine::doc::model_ref::ModelFace;
use solidcraft_engine::doc::tolerance::GeneralTolerance;
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_engine::schema::annotation_general::{DimensionTolerance, EffectiveTolerance, GeneralRequirement, Reason, Source};
use solidcraft_engine::schema::annotation_query::Unit;
use solidcraft_engine::{LeftOut, Sel, general_number as number};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, tool_body::ToolBody};
use crate::selection::{self, SelInput};
use crate::tool_form::{Control, Field};
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Registration, Route, Visit};

/// The command OK runs, and the id the tool starts by.
pub(crate) const SET: &str = "annotation.general.set";
pub(crate) const CLEAR: &str = "annotation.general.clear";

/// The pick box for what to say the tolerance of, and the one for the faces the profile leaves out.
const ASKED: usize = 0;
const EXCEPT: usize = 1;
const EXCEPT_LABEL: &str = "ui.general_tolerance.except";

/// As many dimensions as a line names before it counts the rest.
const NAMED: usize = 6;

/// A row of the table as typed: up to and including which length, and the ± it takes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) up_to: String,
    pub(crate) deviation: String,
}

/// The design and the model something was worked out for.
type Of = (Weak<Document>, Weak<ModelState>);

fn now(app: &SolveApp) -> Of {
    (Arc::downgrade(&app.session.doc), Arc::downgrade(&app.session.model.state()))
}

fn same(a: &Of, b: &Of) -> bool {
    a.0.ptr_eq(&b.0) && a.1.ptr_eq(&b.1)
}

/// What the engine said to parameters, kept until they, the design or the model are others.
#[derive(Clone, Debug, Default)]
struct Preview {
    of: Of,
    asked: Value,
    said: Option<Result<Value, String>>,
}

thread_local! {
    /// What was said last of a pick: the panel, the status bar and every view ask each frame.
    static SAID: RefCell<Option<(Of, &'static str, Sel, Said)>> = const { RefCell::new(None) };
}

/// The tool's fields.
#[derive(Clone, Debug, Default)]
pub struct Form {
    /// The component it is for.
    pub(crate) component: u64,
    /// 0: none, else a place in [`Edition::ALL`] from 1.
    pub(crate) standard: usize,
    /// Whether there is a table for lengths and angles.
    pub(crate) table: bool,
    /// The length unit of the table.
    pub(crate) unit: String,
    pub(crate) rows: Vec<Row>,
    pub(crate) angle: String,
    pub(crate) sizes: bool,
    pub(crate) distances: bool,
    pub(crate) angles: bool,
    /// Whether there is a profile for surfaces.
    pub(crate) surface: bool,
    pub(crate) tolerance: String,
    /// Datum letters in order, as typed: `A, B, C`.
    pub(crate) datums: String,
    pub(crate) text: String,
    /// The faces its profile leaves out as they are saved, each with what shows it in the pick box.
    left_out: Vec<LeftOut>,
    preview: Preview,
}

/// Of a value in the design's unit that was given in another, as many digits as are read.
const READ_DIGITS: usize = 6;

/// `value`, worked out in the design's unit, to read: to six digits, so a small one is never 0.
fn rounded(value: f64) -> String {
    format!("{value:.*e}", READ_DIGITS - 1).parse().map_or_else(|_| number(value), number)
}

/// The number typed in `text`, with a decimal point or a comma.
fn typed(app: &SolveApp, text: &str) -> Result<f64, String> {
    let text = text.trim();
    text.replace(',', ".").parse().ok().filter(|v: &f64| v.is_finite()).ok_or_else(|| tr!(app, "ui.general_tolerance.no_number", text = text))
}

impl Form {
    /// The fields for `component` of the open design, as its general tolerance has them.
    fn of(app: &SolveApp, component: u64) -> Form {
        let doc = &app.session.doc;
        let mut form = Form { component, unit: doc.units.clone(), rows: vec![Row::default()], sizes: true, angles: true, ..Form::default() };
        let Some(general) = doc.annotations.general_of(component) else {
            form.table = true;
            return form;
        };
        let GeneralSpecification { standard, sizes, applies_to, surface, text, .. } = general;
        form.standard = standard.and_then(|edition| Edition::ALL.iter().position(|e| *e == edition)).map_or(0, |i| i + 1);
        form.text.clone_from(text);
        if let Some(GeneralTolerance::ByRange { unit, ranges, angle }) = sizes {
            form.table = true;
            let row = |up_to: Option<f64>, deviation: f64| Row { up_to: up_to.map(number).unwrap_or_default(), deviation: number(deviation) };
            let scale = solidcraft_engine::doc::display_units::unit_scale(unit).0;
            form.fill(unit.clone(), ranges.iter().map(|r| row(r.up_to, r.deviation * scale)).collect(), angle.map(f64::to_degrees));
            [form.sizes, form.distances, form.angles] = [Covers::Sizes, Covers::Distances, Covers::Angles].map(|covers| applies_to.contains(&covers));
        }
        if let Some(surface) = surface {
            form.surface = true;
            form.tolerance = number(surface.zone.value_mm);
            form.datums = surface.datums.iter().map(|d| d.identifier.as_str()).collect::<Vec<_>>().join(", ");
        }
        form
    }

    fn fill(&mut self, unit: String, rows: Vec<Row>, angle: Option<f64>) {
        self.unit = unit;
        self.rows = rows;
        self.angle = angle.map(number).unwrap_or_default();
    }

    fn edition(&self) -> Option<Edition> {
        Edition::ALL.get(self.standard.checked_sub(1)?).copied()
    }

    /// How many of the faces it leaves out the model doesn't have now.
    pub(crate) fn lost(&self) -> usize {
        self.left_out.iter().filter(|face| face.picks.is_empty()).count()
    }

    /// The faces left out, for the command: one that is saved by its names while all that shows it is still picked, or
    /// nothing does, then each other pick. And whether that is `saved`, the list as it is.
    fn except(&self, app: &SolveApp, inputs: &[SelInput], saved: &[ModelFace]) -> (Vec<Value>, bool) {
        let place = |sel: &Sel| if let Sel::Face { body, index, .. } = sel { Some((body.clone(), *index)) } else { None };
        let picks = selection::items(inputs, EXCEPT);
        let picked: Vec<_> = picks.iter().filter_map(place).collect();
        let stays = |face: &&LeftOut| face.picks.iter().filter_map(place).all(|pick| picked.contains(&pick));
        let kept: Vec<&LeftOut> = self.left_out.iter().filter(stays).collect();
        let shown: Vec<_> = kept.iter().flat_map(|face| &face.picks).filter_map(place).collect();
        let others = picks.iter().filter(|sel| place(sel).is_some_and(|pick| !shown.contains(&pick)));
        let others: Vec<Value> = others.filter_map(|sel| face(app, sel)).collect();
        let as_saved = others.is_empty() && kept.iter().map(|face| (&face.body, &face.name)).eq(saved.iter().map(|face| (&face.body, &face.name)));
        (kept.iter().map(|face| json!({"body": face.body, "name": face.name})).chain(others).collect(), as_saved)
    }

    /// The parameters of `annotation.general.set`: what is off is taken away. A table or a profile that reads as the
    /// saved one isn't given, so each of its values stays to the last place.
    fn params(&self, app: &SolveApp, inputs: &[SelInput]) -> Result<Value, String> {
        let general = app.session.doc.annotations.general_of(self.component);
        let shown = Form::of(app, self.component);
        let mut params = json!({"component": self.component, "standard": self.edition(), "text": self.text.trim()});
        if self.table {
            let same = (&self.unit, &self.rows, &self.angle) == (&shown.unit, &shown.rows, &shown.angle);
            if !same || general.is_none_or(|general| general.sizes.is_none()) {
                params["sizes"] = self.typed_table(app)?;
            }
            let chosen = [(self.sizes, "sizes"), (self.distances && self.takes_distances(), "distances"), (self.angles, "angles")];
            params["applies_to"] = json!(chosen.iter().filter(|(on, _)| *on).map(|(_, name)| name).collect::<Vec<_>>());
        } else {
            params["sizes"] = Value::Null;
        }
        if self.surface {
            let saved = general.and_then(|general| general.surface.as_ref());
            let (except, as_saved) = self.except(app, inputs, saved.map(|surface| surface.except.as_slice()).unwrap_or_default());
            let same = (&self.tolerance, &self.datums) == (&shown.tolerance, &shown.datums);
            if !same || !as_saved || saved.is_none() {
                let letters = self.datums.split([',', '|', ';', ' ']).map(str::trim).filter(|l| !l.is_empty());
                // The window shows no modifier of a datum, so one that is saved stays.
                let datum = |letters: String| {
                    let material = saved.and_then(|s| s.datums.iter().find(|d| d.identifier == letters)).and_then(|d| d.material);
                    json!({"letters": letters, "material": material})
                };
                let datums: Vec<Value> = letters.map(|l| datum(l.to_uppercase())).collect();
                params["surface"] = json!({"tolerance_mm": typed(app, &self.tolerance)?, "datums": datums, "except": except});
            }
        } else {
            params["surface"] = Value::Null;
        }
        Ok(params)
    }

    /// The table as typed.
    fn typed_table(&self, app: &SolveApp) -> Result<Value, String> {
        let mut ranges = Vec::new();
        for row in &self.rows {
            let mut range = json!({"deviation": typed(app, &row.deviation)?});
            if !row.up_to.trim().is_empty() {
                range["up_to"] = json!(typed(app, &row.up_to)?);
            }
            ranges.push(range);
        }
        let mut sizes = json!({"unit": self.unit, "ranges": ranges});
        if !self.angle.trim().is_empty() {
            sizes["angle_deg"] = json!(typed(app, &self.angle)?);
        }
        Ok(sizes)
    }

    /// Whether the standard chosen has distances in its scope.
    fn takes_distances(&self) -> bool {
        self.edition().is_none_or(|edition| edition.allows(Covers::Distances))
    }

    /// Whether the fields hold no tolerance and no text: OK takes a saved one away.
    fn is_empty(&self) -> bool {
        !self.table && !self.surface && self.text.trim().is_empty()
    }
}

/// A picked face, as the command takes it.
fn face(app: &SolveApp, sel: &Sel) -> Option<Value> {
    let Sel::Face { body, index, .. } = sel else { return None };
    solidcraft_engine::general_face(&app.session, body, *index)
}

/// The name people see for `component`.
fn name(app: &SolveApp, component: u64) -> String {
    let name = if component == 0 {
        crate::documents::tab_name(app, &app.session)
    } else {
        app.session.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default()
    };
    crate::i18n::tr_name(&name).to_string()
}

/// The component of the annotation plane or the face picked.
fn component_of(app: &SolveApp, sel: &Sel) -> Option<u64> {
    if let Some((plane, _)) = crate::model_gdt::plane_dimension(sel) {
        return Some(app.session.doc.annotations.plane(plane)?.component);
    }
    let Sel::Face { body, .. } = sel else { return None };
    crate::model_gdt::body_component(app, body)
}

/// The tool on the active component, or the component of a face selected before it started.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id != SET {
        return None;
    }
    let picked = app.session.selection.iter().find(|sel| matches!(sel, Sel::Face { .. }));
    let component = picked
        .and_then(|sel| component_of(app, sel))
        .or_else(|| app.session.annotation_plane_active().and_then(|id| Some(app.session.doc.annotations.plane(id)?.component)));
    Some(tool(app, component.unwrap_or(app.session.active_component), picked.cloned()))
}

fn tool(app: &SolveApp, component: u64, asked: Option<Sel>) -> (Kind, Vec<SelInput>) {
    let mut ask = SelInput::new("ui.general_tolerance.ask", selection::FACES | selection::DIMENSIONS, false).tip("ui.general_tolerance.ask_tip");
    ask.items.extend(asked);
    let mut except = SelInput::new(EXCEPT_LABEL, selection::FACES, true).tip("ui.general_tolerance.except_tip").follows_control();
    let left_out = solidcraft_engine::general_left_out(&app.session, component);
    let mut form = Form::of(app, component);
    except.items = left_out.iter().flat_map(|face| &face.picks).cloned().collect();
    form.left_out = left_out;
    (Kind::GeneralTolerance(Box::new(form)), vec![ask, except])
}

/// Opens the tool on `component`, with `asked` picked in it.
pub(crate) fn open(app: &mut SolveApp, component: u64, asked: Option<Sel>) {
    app.start(SET);
    let (kind, inputs) = tool(app, component, asked);
    if let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::GeneralTolerance(_))) {
        (d.kind, d.inputs) = (kind, inputs);
    }
}

/// Whether the open tool takes a plane dimension clicked now.
pub(crate) fn takes_dimension(d: &Dialog) -> bool {
    matches!(d.kind, Kind::GeneralTolerance(_)) && d.active_input().is_some_and(|i| i.accept & selection::DIMENSIONS != 0)
}

/// The first fields: which component, the standard, and whether there is a table.
fn head_fields<'a>(k: &'a mut Form, component: &'a str, standards: &'a [&'a str]) -> Vec<Field<'a>> {
    vec![
        Field::value("general_component", tr!("ui.general_tolerance.component"), component),
        Field::choice("general_standard", tr!("ui.general_tolerance.standard"), &mut k.standard, standards)
            .with_help(tr!("ui.general_tolerance.standard_tip")),
        Field::toggle("general_table", tr!("ui.general_tolerance.table"), &mut k.table),
    ]
}

/// A row of the table: its field's id and the names of its two boxes.
type RowNames = (String, [String; 2]);

fn row_names(at: usize) -> RowNames {
    (format!("general_range_{at}"), [format!("dialog:general:up_to:{at}"), format!("dialog:general:deviation:{at}")])
}

fn row_field<'a>(row: &'a mut Row, (id, names): &'a RowNames, label: &'a str, captions: &'a [String; 2]) -> Field<'a> {
    let values = [&mut row.up_to, &mut row.deviation];
    let hints = [tr!("ui.general_tolerance.above"), "0.1"];
    Field::control(id, Control::TextPair { label, captions: [&captions[0], &captions[1]], values, names: [&names[0], &names[1]], hints })
}

/// The value for angles, and what the table is for. A standard that leaves distances out takes none: the
/// choice made is kept for when another is chosen.
fn applies_fields<'a>(k: &'a mut Form, off: &'a mut bool) -> Vec<Field<'a>> {
    let takes = k.takes_distances();
    let help = if takes { tr!("ui.general_tolerance.distances_tip") } else { tr!("ui.general_tolerance.distances_out") };
    let distances = if takes { &mut k.distances } else { off };
    vec![
        Field::text("general_angle", tr!("ui.general_tolerance.angle"), &mut k.angle, "1"),
        Field::toggle("general_sizes", tr!("ui.general_tolerance.sizes"), &mut k.sizes).with_help(tr!("ui.general_tolerance.sizes_tip")),
        Field::toggle("general_distances", tr!("ui.general_tolerance.distances"), distances).enabled(takes).with_help(help),
        Field::toggle("general_angles", tr!("ui.general_tolerance.angles"), &mut k.angles),
    ]
}

/// Whether there is a profile for surfaces; the pick box for what it leaves out goes under it.
fn surface_field(on: &mut bool) -> Field<'_> {
    let field = Field::toggle("general_surface", tr!("ui.general_tolerance.surface"), on);
    field.with_help(tr!("ui.general_tolerance.surface_tip")).reveals(&[EXCEPT_LABEL])
}

fn zone_fields<'a>(tolerance: &'a mut String, datums: &'a mut String) -> Vec<Field<'a>> {
    vec![
        Field::text("general_surface_tolerance", tr!("ui.general_tolerance.zone"), tolerance, "0.3"),
        Field::text("general_surface_datums", tr!("ui.general_tolerance.datums"), datums, "A, B, C"),
    ]
}

fn text_field(text: &mut String) -> Field<'_> {
    Field::text("general_text", tr!("ui.general_tolerance.text"), text, "").with_help(tr!("ui.general_tolerance.text_tip"))
}

/// The tool's panel.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Form, inputs: &[SelInput]) -> bool {
    if let Some(sel) = selection::items(inputs, ASKED).first() {
        let said = holds(app, sel);
        host.show([Field::value("general_holds", tr!(app, "ui.general_tolerance.holds"), &said.text)]);
        for (i, line) in said.notes.iter().enumerate() {
            host.show([Field::hint(&format!("general_holds_{i}"), line)]);
        }
    }
    let of = name(app, k.component);
    let standards: Vec<&str> = std::iter::once(tr!(app, "ui.general_tolerance.no_standard")).chain(Edition::ALL.map(Edition::name)).collect();
    host.show(head_fields(k, &of, &standards));
    if k.table {
        table_rows(app, host, k);
    }
    host.show([surface_field(&mut k.surface)]);
    if k.surface {
        host.show(zone_fields(&mut k.tolerance, &mut k.datums));
        let (lost, mut forget) = (k.lost(), false);
        if lost > 0 {
            host.show([Field::warning("general_lost_faces", &tr!(app, "ui.general_tolerance.lost_faces", count = &lost.to_string()))]);
            let buttons = vec![("dialog:general:forget_faces", tr!(app, "ui.general_tolerance.forget_faces"), true, &mut forget)];
            host.show([Field::control("general_forget_faces", Control::Actions { buttons })]);
        }
        if forget {
            k.left_out.retain(|face| !face.picks.is_empty());
        }
    }
    host.show([text_field(&mut k.text)]);
    preview(app, host, k, inputs);
    false
}

fn table_rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Form) {
    let captions = [format!("≤ {}", k.unit), format!("± {}", k.unit)];
    let heading = tr!(app, "ui.general_tolerance.ranges", unit = &k.unit);
    for (i, row) in k.rows.iter_mut().enumerate() {
        host.show([row_field(row, &row_names(i), if i == 0 { &heading } else { "" }, &captions)]);
    }
    let (mut add, mut remove, mut load) = (false, false, false);
    let more = k.rows.len() < solidcraft_engine::doc::tolerance::MAX_ROWS;
    let buttons = vec![
        ("dialog:general:add_range", tr!(app, "ui.general_tolerance.add_range"), more, &mut add),
        ("dialog:general:remove_range", tr!(app, "ui.general_tolerance.remove_range"), k.rows.len() > 1, &mut remove),
        ("dialog:general:load", tr!(app, "ui.general_tolerance.load"), true, &mut load),
    ];
    host.show([Field::control("general_ranges", Control::Actions { buttons })]);
    if add {
        k.rows.push(Row::default());
    }
    if remove {
        k.rows.pop();
    }
    if load {
        app.pick_file(tr!(app, "ui.general_tolerance.files"), &["csv"], |app, path| {
            if let Some(path) = path {
                load_table(app, &path);
            }
        });
    }
    host.show(applies_fields(k, &mut false));
}

/// The tool's one mode: which of the command's inputs each field gives, with everything on.
pub(crate) fn registration() -> Result<Registration, String> {
    let id = |id: &str| NodeId::new(id).map_err(|e| e.to_string());
    let tool = id("general_tolerance")?;
    let field = |of: &str| tool.child(of).map_err(|e| e.to_string());
    let (mut k, mut off, mut pick, mut clear) = (Form { rows: vec![Row::default()], ..Form::default() }, false, false, false);
    let (names, captions, standards) = (row_names(0), ["≤ mm".to_owned(), "± mm".to_owned()], [""]);
    let except = Control::Pick {
        label: EXCEPT_LABEL,
        text: "",
        active: false,
        filled: false,
        tip: "",
        clear_tip: "",
        handles: ["", ""],
        pick: &mut pick,
        clear: &mut clear,
    };
    let visit = Visit::new(tool.clone())
        .batch(&head_fields(&mut k, "", &standards))?
        .batch(&[row_field(&mut Row::default(), &names, "", &captions)])?
        .batch(&applies_fields(&mut k, &mut off))?
        .batch(&[surface_field(&mut k.surface)])?
        .batch(&zone_fields(&mut k.tolerance, &mut k.datums))?
        .batch(&[Field::control("general_except", except), text_field(&mut k.text)])?;
    let row = field("general_range_0")?;
    let part = |of: &str| row.child(of).map_err(|e| e.to_string());
    let panel = |parameter, of: &str| Ok::<_, String>(Input { parameter, route: Route::Panel(field(of)?) });
    let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
    let faces = [
        "surface.except[][]",
        "surface.except[].point[]",
        "surface.except[].body",
        "surface.except[].index",
        "surface.except[].name",
        "surface.except[].path[]",
    ];
    let table = "a row of the table, which no feature of the model stands for";
    let inputs = [
        Input { parameter: Some("component"), route: Route::Derived(field("general_component")?) },
        panel(Some("standard"), "general_standard")?,
        panel(None, "general_table")?,
        Input { parameter: Some("sizes.ranges[].up_to"), route: Route::NonSpatial { field: part("0")?, reason: table } },
        Input { parameter: Some("sizes.ranges[].deviation"), route: Route::NonSpatial { field: part("1")?, reason: table } },
        panel(Some("sizes.angle_deg"), "general_angle")?,
        panel(Some("applies_to[]"), "general_sizes")?,
        panel(None, "general_distances")?,
        panel(None, "general_angles")?,
        panel(None, "general_surface")?,
        panel(Some("surface.tolerance_mm"), "general_surface_tolerance")?,
        panel(Some("surface.datums[].letters"), "general_surface_datums")?,
        Input { parameter: None, route: Route::PickGroup { field: field("general_except")?, role: field("general_except")?, parameters: &faces } },
        panel(Some("text"), "general_text")?,
        system("sizes.unit", "the unit of the table loaded, or the design's"),
        system("path", "Load Table reads the file into the fields"),
        system("surface.datums[].material", "kept as it is saved"),
        system("dry_run", "what OK would change is asked with it"),
    ];
    let mode = visit.finish(id("set")?, &inputs, None)?;
    Ok(Registration::Interactive { command: SET, boundary: tool, modes: vec![mode], inventory: None })
}

/// Fills the open tool's table from the CSV file at `path`.
pub(crate) fn load_table(app: &mut SolveApp, path: &str) {
    let read = match solidcraft_engine::read_general_table(path) {
        Ok(read) => read,
        Err(why) => return app.set_status(why.to_string(), true),
    };
    let unit = read.unit.unwrap_or_else(|| app.session.doc.units.clone());
    if let Some(Kind::GeneralTolerance(k)) = app.dialog.as_mut().map(|d| &mut d.kind) {
        let row = |up_to: Option<f64>, deviation| Row { up_to: up_to.map(number).unwrap_or_default(), deviation: number(deviation) };
        k.fill(unit, read.ranges.iter().map(|r| row(r.up_to, r.deviation)).collect(), read.angle_deg);
    }
}

/// What OK would change, under the fields.
fn preview(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Form, inputs: &[SelInput]) {
    let saved = app.session.doc.annotations.general_of(k.component).is_some();
    let (command, params) = match (k.is_empty(), k.params(app, inputs)) {
        (true, _) if !saved => return,
        (true, _) => (CLEAR, json!({"component": k.component, "dry_run": true})),
        (false, Ok(mut params)) => {
            params["dry_run"] = json!(true);
            (SET, params)
        }
        // A field still being typed in: OK says what is missing.
        (false, Err(_)) => return,
    };
    let of = now(app);
    if !same(&k.preview.of, &of) || k.preview.asked != params {
        k.preview = Preview::default();
    }
    let said = k.preview.said.get_or_insert_with(|| app.session.execute(command, &params).map_err(|e| e.to_string())).clone();
    (k.preview.of, k.preview.asked) = (of, params);
    let reply = match said {
        Ok(reply) => reply,
        Err(why) => {
            host.show([Field::hint("general_refused", &why)]);
            return;
        }
    };
    let count = |of: &str| reply["covered"][of].as_u64().unwrap_or(0).to_string();
    let mut lines = vec![tr!(app, "ui.general_tolerance.covers", general = &count("general"), own = &count("own"), none = &count("none"))];
    if let Some(faces) = reply["faces"].as_u64() {
        lines.push(tr!(app, "ui.general_tolerance.covers_faces", faces = &faces.to_string()));
    }
    for (i, line) in lines.iter().enumerate() {
        host.show([Field::hint(&format!("general_covers_{i}"), line)]);
    }
    let lost = named(app, &reply["loses"]);
    if !lost.is_empty() {
        host.show([Field::warning("general_loses", &tr!(app, "ui.general_tolerance.loses", dimensions = &lost))]);
    }
    for (i, why) in reply["attention"].as_array().into_iter().flatten().filter_map(Value::as_str).enumerate() {
        host.show([Field::warning(&format!("general_attention_{i}"), why)]);
    }
}

/// The first dimensions of `moved`, by their text, and how many more there are.
fn named(app: &SolveApp, moved: &Value) -> String {
    let texts: Vec<&str> = moved["first"].as_array().into_iter().flatten().filter_map(|d| d["text"].as_str().or(d["id"].as_str())).collect();
    let count = usize::try_from(moved["count"].as_u64().unwrap_or(0)).unwrap_or(usize::MAX);
    let shown = texts.get(..NAMED).unwrap_or(&texts);
    let mut line = shown.join("; ");
    if let Some(more) = count.checked_sub(shown.len()).filter(|more| *more > 0) {
        line = tr!(app, "ui.general_tolerance.and_more", dimensions = &line, count = &more.to_string());
    }
    line
}

/// Which tolerance holds for a pick, and what else is to be said of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Said {
    pub(crate) text: String,
    pub(crate) notes: Vec<String>,
}

/// Which tolerance holds for `sel`, a face or an annotation plane's dimension, and where it is from.
pub(crate) fn holds(app: &SolveApp, sel: &Sel) -> Said {
    let (of, language) = (now(app), solidcraft_ui_text::language());
    let known = |(was, spoke, on, _): &&(Of, &str, Sel, Said)| same(was, &of) && *spoke == language && on == sel;
    if let Some(said) = SAID.with(|c| c.borrow().as_ref().filter(known).map(|(.., said)| said.clone())) {
        return said;
    }
    let component = component_of(app, sel).map(|component| name(app, component)).unwrap_or_default();
    let said = match (sel, crate::model_gdt::plane_dimension(sel)) {
        (_, Some((plane, id))) => {
            solidcraft_engine::general_tolerance_of_dimension(&app.session, plane, id).map(|d| for_dimension(app, &component, d))
        }
        (Sel::Face { body, index, .. }, _) => {
            solidcraft_engine::general_tolerance_of_face(&app.session, body, *index).map(|g| for_face(app, &component, g))
        }
        _ => None,
    }
    .unwrap_or_default();
    SAID.with(|c| *c.borrow_mut() = Some((of, language, sel.clone(), said.clone())));
    said
}

fn for_dimension(app: &SolveApp, of: &str, dimension: DimensionTolerance) -> Said {
    let EffectiveTolerance { from, reason, counts_as, deviation, unit, conflicts, .. } = dimension.effective;
    let value = dimension.text.unwrap_or_default();
    let text = match (from, reason) {
        (Source::Own, _) => tr!(app, "ui.general_tolerance.from_own", value = &value),
        (Source::General, _) => {
            let deviation = deviation.unwrap_or_default();
            let shown = match unit {
                Unit::Deg => format!("{value} ±{}°", number(deviation)),
                Unit::Mm => {
                    let scale = solidcraft_engine::doc::display_units::unit_scale(&app.session.doc.units).0;
                    format!("{value} ±{}", rounded(deviation * scale))
                }
            };
            tr!(app, "ui.general_tolerance.from_general", value = &shown, component = of)
        }
        (Source::Exact, _) => tr!(app, "ui.general_tolerance.exact").into(),
        (Source::Auxiliary, _) => tr!(app, "ui.general_tolerance.auxiliary").into(),
        (_, Reason::NoGeneral) => tr!(app, "ui.general_tolerance.none_general", component = of),
        (_, Reason::NotChosen) => match counts_as {
            Some(Covers::Sizes) => tr!(app, "ui.general_tolerance.none_sizes").into(),
            Some(Covers::Angles) => tr!(app, "ui.general_tolerance.none_angles").into(),
            _ => tr!(app, "ui.general_tolerance.none_distances").into(),
        },
        (_, Reason::NoRange) => tr!(app, "ui.general_tolerance.none_range", value = &value),
        (_, Reason::OutsideStandard) => tr!(app, "ui.general_tolerance.none_standard", value = &value),
        (_, Reason::NotMeasured) => tr!(app, "ui.general_tolerance.none_lost").into(),
        (_, Reason::SizeOrDistance) => tr!(app, "ui.general_tolerance.none_unclear").into(),
        _ => tr!(app, "ui.general_tolerance.none_table").into(),
    };
    Said { text, notes: conflicts }
}

fn for_face(app: &SolveApp, of: &str, general: GeneralRequirement) -> Said {
    let text = match general.from {
        Source::Own => tr!(app, "ui.general_tolerance.face_own").into(),
        Source::General => {
            let general = app.session.doc.annotations.general_of(general.component).and_then(|general| general.surface.as_ref());
            let zone = general.map(|surface| number(surface.zone.value_mm));
            let datums = general.into_iter().flat_map(|surface| &surface.datums).map(|datum| datum.identifier.clone());
            let value = zone.into_iter().chain(datums).collect::<Vec<_>>().join(" | ");
            tr!(app, "ui.general_tolerance.face_general", value = &value, component = of)
        }
        Source::LeftOut => tr!(app, "ui.general_tolerance.face_left_out").into(),
        Source::Unchecked => tr!(app, "ui.general_tolerance.face_on_edge").into(),
        _ => tr!(app, "ui.general_tolerance.face_none", component = of),
    };
    let copy = (general.from == Source::General && !general.on_one_placement.is_empty())
        .then(|| tr!(app, "ui.general_tolerance.face_one_copy", component = of));
    Said { text, notes: copy.into_iter().chain(general.conflicts).chain(general.attention).collect() }
}

/// What the status bar says of a face selected on its own: the general tolerance that holds for it.
/// Nothing while its component has none for surfaces.
pub(crate) fn status(app: &SolveApp) -> Option<String> {
    let [sel @ Sel::Face { .. }] = app.session.selection.as_slice() else { return None };
    if app.session.doc.annotations.general.is_empty() {
        return None;
    }
    app.session.doc.annotations.general_of(component_of(app, sel)?)?.surface.as_ref()?;
    Some(holds(app, sel).text)
}

/// What OK runs.
pub fn commands(app: &SolveApp, k: &Form, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    if !k.is_empty() {
        return Ok(vec![(SET.into(), k.params(app, inputs)?)]);
    }
    if app.session.doc.annotations.general_of(k.component).is_none() {
        return Err(tr!(app, "ui.general_tolerance.nothing").into());
    }
    Ok(vec![(CLEAR.into(), json!({"component": k.component}))])
}

#[cfg(test)]
#[path = "model_general_tolerance_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
