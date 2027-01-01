//! PMI from the function of picked faces (#36625): the panel of `annotation.suggest.accept`, opened
//! from the Datum Feature and Feature Control Frame tools, a face's right-click menu and the command
//! search.
//!
//! - Faces and Function make a row, such as "Support, 1 face". The rows are drafts: nothing is saved
//!   before OK, and Cancel leaves the design, and what was done in Annotate mode, as it was.
//! - From the rows the engine works out the datum order and the suggestions (`annotation.suggest`).
//!   A suggestion is made only when it is ticked, with the value the person typed.
//! - What the person ticked, typed and placed is kept by the suggestion's id: turning the view,
//!   moving a label or a change to the design changes none of it. What no longer goes is said under
//!   the suggestion, with buttons that put it right, so everything works from the keyboard.
//! - The view shows what OK would make: it is made on a copy of the session with the same command,
//!   without the suggestions that something stands in the way of.
//! - OK runs `annotation.suggest.accept`: it checks everything again, and is one undo step.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use cad_values::{Plane, Vec2, Vec3};
use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::annotation_free_words;
use solidcraft_engine::doc::drawing::dimension::{EdgePick, ModelFace};
use solidcraft_engine::doc::{Document, display_units, expr};
use solidcraft_engine::geom::gdt::Characteristic;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::{Kind, tool_body::ToolBody};
use crate::length_input;
use crate::model_annotations::{self, Placed};
use crate::model_gdt::zone::Picture;
use crate::selection::{self, SelInput};
use crate::tool_form::Field;
use crate::ui_kit;
use crate::viewport::Proj;

/// The command the panel runs, and the id the command search starts.
pub(crate) const ACCEPT: &str = "annotation.suggest.accept";
const SUGGEST: &str = "annotation.suggest";

/// The functions in the order the list shows them, as the command takes them; [`function_names`] has
/// their labels.
const FUNCTIONS: &[&str] = &[
    "support",
    "centring",
    "locating_pin",
    "sliding_guide",
    "press_fit",
    "stop",
    "seal",
    "thread",
    "bearing_seat",
    "keyway",
    "retaining_groove",
    "free",
];

/// The labels of [`FUNCTIONS`], in its order.
fn function_names(app: &SolveApp) -> [&'static str; 12] {
    [
        tr!(app, "ui.pmi_faces.support"),
        tr!(app, "ui.pmi_faces.centring"),
        tr!(app, "ui.pmi_faces.locating_pin"),
        tr!(app, "ui.pmi_faces.sliding_guide"),
        tr!(app, "ui.pmi_faces.press_fit"),
        tr!(app, "ui.pmi_faces.stop"),
        tr!(app, "ui.pmi_faces.seal"),
        tr!(app, "ui.pmi_faces.thread"),
        tr!(app, "ui.pmi_faces.bearing_seat"),
        tr!(app, "ui.pmi_faces.keyway"),
        tr!(app, "ui.pmi_faces.retaining_groove"),
        tr!(app, "ui.pmi_faces.free"),
    ]
}

const LOADS: [&str; 3] = ["unknown", "rotating", "stationary"];
const SOURCES: [&str; 3] = ["chosen", "required", "supplier"];

/// A face picked for a function. Two parts that touch have faces at the same point, so the commands
/// get its index, which is looked up again by the face's name when the design changes.
#[derive(Clone, Debug)]
struct Spot {
    face: Option<ModelFace>,
    at: [f64; 3],
    pick: Value,
}

impl Spot {
    fn of(session: &Session, sel: &Sel) -> Option<Spot> {
        let Sel::Face { body, index, point } = sel else { return None };
        let at = [point.x, point.y, point.z];
        let pick = EdgePick::Index { body: body.clone(), index: *index };
        let face = session.placed_document().face_reference(&session.model, &pick, &[]).ok();
        // A face that can't be named by its index alone is picked by the point.
        let pick = if face.is_some() { json!({"body": body, "index": index}) } else { json!(at) };
        Some(Spot { face, at, pick })
    }

    fn look_up(&mut self, session: &Session) {
        let Some(face) = &mut self.face else { return };
        // A renamed body is the one its feature made, as long as that is one body.
        let state = session.model.state();
        if !state.bodies.iter().any(|b| b.name == face.body) {
            let mut made = state.bodies.iter().filter(|b| b.feature == face.origin_feature);
            if let (Some(body), None) = (made.next(), made.next()) {
                face.body.clone_from(&body.name);
            }
        }
        self.pick = match session.placed_document().contact_face(&session.model, face) {
            Ok(found) => json!({"body": found.body, "index": found.index}),
            // Gone: the command says what is at its point now.
            Err(_) => json!(self.at),
        };
    }
}

/// A function set in the panel.
#[derive(Clone, Debug)]
struct Row {
    /// What its suggestions are called by: the saved function's id, or a word of the panel's.
    key: String,
    /// The saved function it changes.
    role: Option<u64>,
    /// The faces of a new one, or those a saved one moves to.
    faces: Vec<Spot>,
    /// The face of the other part it works with. Without one a saved function keeps its own.
    mate: Option<Spot>,
    compatible: bool,
    function: usize,
    load: usize,
    fit: String,
    source: usize,
    why: String,
    budget: String,
}

/// What the person chose for a suggestion. It is kept while the suggestion is away or unticked.
#[derive(Clone, Debug, Default)]
struct Pick {
    on: bool,
    value: String,
    source: usize,
    /// The letters it was ticked with: they never change by themselves.
    letters: String,
    datums: Option<Value>,
    at: Option<[f64; 2]>,
}

/// What the engine said to a request, for one design and model.
#[derive(Clone, Debug)]
struct Answer {
    doc: Weak<Document>,
    asked: Value,
    /// The suggestions, or why there are none.
    reply: Result<Value, String>,
    preview: Arc<Preview>,
}

/// The annotations OK would make, on a copy of the design.
#[derive(Default)]
struct Preview {
    boxes: Vec<(String, Placed)>,
    /// Dimensions: the suggestion, where its text stands, what it is measured at, and the text.
    sizes: Vec<(String, Vec3, Vec<Vec3>, String)>,
    /// The tolerance zones of the new frames on flat faces.
    zones: Vec<Picture>,
    /// Each new annotation's plane, to place it on again.
    planes: BTreeMap<String, Plane>,
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Preview({} boxes, {} sizes, {} zones)", self.boxes.len(), self.sizes.len(), self.zones.len())
    }
}

/// The open panel.
#[derive(Clone, Debug)]
pub struct Panel {
    component: u64,
    /// The design's length unit the boxes were typed in.
    unit: String,
    /// The row being set, before Set Function.
    new: Row,
    rows: Vec<Row>,
    /// Saved functions taken away on OK.
    clear: BTreeSet<u64>,
    next: u32,
    /// The datum order the person chose; none: the engine's.
    order: Option<Vec<Vec<String>>>,
    picks: BTreeMap<String, Pick>,
    /// Whether the view shows the tolerance zones too.
    zones: bool,
    /// The suggestion the next click in the view places.
    moving: Option<String>,
    answer: Option<Answer>,
}

fn blank() -> Row {
    Row {
        key: String::new(),
        role: None,
        faces: Vec::new(),
        mate: None,
        compatible: false,
        function: 0,
        load: 0,
        fit: String::new(),
        source: 0,
        why: String::new(),
        budget: String::new(),
    }
}

/// The panel, with the selected faces in Faces.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id != ACCEPT {
        return None;
    }
    let faces = SelInput::new("ui.pmi_faces.faces", selection::FACES, true).tip("ui.pmi_faces.faces_tip");
    let mate = SelInput::new("ui.pmi_faces.mate", selection::FACES, false).tip("ui.pmi_faces.mate_tip");
    Some((Kind::PmiFromFaces(Box::new(Panel::new(app.session.active_component, &app.session.doc))), vec![faces, mate]))
}

/// The panel instead of an open tool, with the faces picked there.
pub(crate) fn open(app: &mut SolveApp) {
    let faces: Vec<Sel> =
        app.dialog.as_ref().map_or_else(|| app.session.selection.clone(), |d| d.inputs.iter().flat_map(|i| i.items.iter()).cloned().collect());
    app.start(ACCEPT);
    if let Some(input) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::PmiFromFaces(_))).and_then(|d| d.inputs.first_mut()) {
        input.items = faces.into_iter().filter(|s| matches!(s, Sel::Face { .. })).collect();
    }
}

impl Row {
    fn set(&self, doc: &Document, component: u64) -> Value {
        let mut set = json!({"function": FUNCTIONS.get(self.function), "load": LOADS.get(self.load)});
        let Some(o) = set.as_object_mut() else { return set };
        if self.role.is_none() {
            o.insert("component".into(), json!(component));
        }
        if !self.faces.is_empty() {
            o.insert("faces".into(), self.faces.iter().map(|f| f.pick.clone()).collect());
        }
        if let Some(mate) = &self.mate {
            o.insert("mates_with".into(), mate.pick.clone());
        }
        if self.compatible {
            o.insert("with_compatible".into(), json!(true));
        }
        if self.role.is_some() || !self.fit.trim().is_empty() {
            let mut fit = json!({"fit": self.fit.trim(), "source": SOURCES.get(self.source)});
            if let (false, Some(o)) = (self.why.trim().is_empty(), fit.as_object_mut()) {
                o.insert("why".into(), json!(self.why.trim()));
            }
            o.insert("fit".into(), fit);
        }
        if self.role.is_some() || !self.budget.trim().is_empty() {
            o.insert("budget_mm".into(), json!(if self.budget.trim().is_empty() { 0.0 } else { millimetres(doc, &self.budget) }));
        }
        set
    }
}

/// A length as it is typed, in millimetres: a bare number is in the design's unit. What isn't a
/// length gives one below 0, which the command refuses with its reason, never left out in silence.
fn millimetres(doc: &Document, typed: &str) -> f64 {
    let typed = ui_kit::parse_number(typed).map_or_else(|| typed.trim().to_owned(), |v| v.to_string());
    let length = length_input::no_definition(&typed, "").ok().and_then(|()| length_input::eval(doc, &typed, expr::Kind::Length).ok());
    length.filter(|mm| mm.is_finite()).unwrap_or(-1.0)
}

/// A length for a box whose label names the design's unit: the number alone.
fn bare(doc: &Document, mm: f64) -> String {
    length_input::precise(doc, mm).trim_end_matches(length_input::unit(doc)).trim_end().to_owned()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

impl Panel {
    fn new(component: u64, doc: &Document) -> Panel {
        Panel {
            component,
            unit: length_input::unit(doc).to_owned(),
            new: blank(),
            rows: Vec::new(),
            clear: BTreeSet::new(),
            next: 1,
            order: None,
            picks: BTreeMap::new(),
            zones: true,
            moving: None,
            answer: None,
        }
    }

    /// What the commands take for the panel as it stands.
    fn request(&self, doc: &Document) -> Value {
        let draft: Vec<Value> = self
            .rows
            .iter()
            .map(|r| match r.role {
                Some(role) => json!({"role": role, "set": r.set(doc, self.component)}),
                None => json!({"key": r.key, "set": r.set(doc, self.component)}),
            })
            .collect();
        let accept: Vec<Value> = self.picks.iter().filter(|(_, p)| p.on).map(|(id, p)| p.accept(doc, id)).collect();
        let mut out = json!({"component": self.component, "draft": draft, "accept": accept, "clear": self.clear});
        if let (Some(order), Some(o)) = (&self.order, out.as_object_mut()) {
            o.insert("order".into(), json!(order));
        }
        out
    }

    /// Whether OK has something to do.
    fn has_work(&self) -> bool {
        !self.rows.is_empty() || !self.clear.is_empty() || self.picks.values().any(|p| p.on)
    }

    fn reply(&self) -> Option<&Value> {
        self.answer.as_ref()?.reply.as_ref().ok()
    }

    /// Asks the engine again when the panel, the design or its functions changed.
    fn refresh(&mut self, app: &SolveApp) {
        let session = &app.session;
        if self.answer.as_ref().is_some_and(|a| a.doc.as_ptr() != Arc::as_ptr(&session.doc)) {
            for row in &mut self.rows {
                row.faces.iter_mut().chain(&mut row.mate).for_each(|spot| spot.look_up(session));
            }
        }
        if self.unit != length_input::unit(&session.doc) {
            // A number typed before the design changed its unit keeps its size.
            for typed in self.rows.iter_mut().map(|r| &mut r.budget).chain(self.picks.values_mut().map(|p| &mut p.value)) {
                if let (Some(number), Some((_, scale))) = (ui_kit::parse_number(typed), expr::unit_info(&self.unit)) {
                    *typed = bare(&session.doc, number * scale);
                }
            }
            length_input::unit(&session.doc).clone_into(&mut self.unit);
        }
        let asked = self.request(&session.doc);
        if self.answer.as_ref().is_some_and(|a| a.doc.as_ptr() == Arc::as_ptr(&session.doc) && a.asked == asked) {
            return;
        }
        let mut copy = session.scratch();
        let reply = copy.execute(SUGGEST, &asked).map_err(|e| e.to_string());
        let preview = Arc::new(reply.as_ref().ok().and_then(|r| preview(app, &mut copy, &asked, r)).unwrap_or_default());
        self.answer = Some(Answer { doc: Arc::downgrade(&session.doc), asked, reply, preview });
    }
}

impl Pick {
    fn accept(&self, doc: &Document, id: &str) -> Value {
        let mut out = json!({"id": id});
        let Some(o) = out.as_object_mut() else { return out };
        if !self.value.trim().is_empty() {
            o.insert("value_mm".into(), json!(millimetres(doc, &self.value)));
            o.insert("source".into(), json!(SOURCES.get(self.source)));
        }
        if !self.letters.trim().is_empty() {
            o.insert("letters".into(), json!(self.letters.trim().to_ascii_uppercase()));
        }
        if let Some(datums) = &self.datums {
            o.insert("datums".into(), datums.clone());
        }
        if let Some(at) = self.at {
            o.insert("at".into(), json!(at));
        }
        out
    }
}

/// What the picked suggestions make on `copy`: without those something stands in the way of, and
/// without those that then miss something.
fn preview(app: &SolveApp, copy: &mut Session, asked: &Value, reply: &Value) -> Option<Preview> {
    let mut request = asked.clone();
    let mut stopped: BTreeSet<String> =
        list(reply, "issues").iter().filter(|i| i["blocks"] == true).map(|i| text(i, "suggestion").to_owned()).collect();
    let made = loop {
        let left: Vec<Value> = list(&request, "accept").iter().filter(|a| !stopped.contains(text(a, "id"))).cloned().collect();
        if left.is_empty() {
            return None;
        }
        let before = list(&request, "accept").len();
        request.as_object_mut()?.insert("accept".into(), json!(left));
        let made = copy.execute(ACCEPT, &request).ok()?;
        if made["applied"] == true {
            break made;
        }
        stopped = list(&made, "issues").iter().filter(|i| i["blocks"] == true).map(|i| text(i, "suggestion").to_owned()).collect();
        // Each turn takes at least one away, so this ends.
        if !list(&request, "accept").iter().any(|a| stopped.contains(text(a, "id"))) || before == 0 {
            return None;
        }
    };
    let placed = model_annotations::placed_in(copy);
    let mut out = Preview::default();
    for c in list(&made, "created") {
        let id = text(c, "suggestion").to_owned();
        let plane = c["plane"].as_u64()?;
        if let Some(p) = c["id"].as_u64().and_then(|n| placed.iter().find(|p| p.id == n)) {
            out.planes.insert(id.clone(), p.plane());
            out.zones.extend(Picture::read_in(app, copy, p.id));
            out.boxes.push((id, p.clone()));
        } else if let Some((frame, at, ends, value)) = c["id"].as_str().and_then(|d| model_annotations::dimension_in(app, copy, plane, d)) {
            out.planes.insert(id.clone(), frame);
            out.sizes.push((id, at, ends, value));
        }
    }
    Some(out)
}

/// A suggestion's name in the list: "Datum A", "Position ⌀" or "Diameter".
fn name(app: &SolveApp, x: &Value) -> String {
    match text(x, "kind") {
        "datum" => tr!(app, "ui.pmi_faces.datum", letters = text(x, "letters")),
        "size" => tr!(app, "ui.pmi_faces.size").to_owned(),
        "distance" => tr!(app, "ui.pmi_faces.distance").to_owned(),
        "finish" => tr!(app, "ui.pmi_faces.finish").to_owned(),
        _ => serde_json::from_value::<Characteristic>(x["characteristic"].clone())
            .map(|c| crate::drawing_workspace::gdt::name(c).to_owned())
            .unwrap_or_default(),
    }
}

/// The function `key` as the list names it, with its number of faces.
fn role_name(app: &SolveApp, reply: &Value, key: &str) -> String {
    let role = list(reply, "roles").iter().find(|r| text(r, "key") == key);
    let word = role.map(|r| text(r, "function")).unwrap_or_default();
    FUNCTIONS.iter().position(|f| *f == word).and_then(|i| function_names(app).get(i).copied()).unwrap_or(key).to_owned()
}

fn datums_text(x: &Value) -> String {
    let one = |d: &Value| d.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("-");
    list(x, "datums").iter().map(one).collect::<Vec<_>>().join(", ")
}

/// The panel's rows.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Panel, inputs: &mut [SelInput], active: &mut usize) -> bool {
    let picked: Vec<Sel> = selection::items(inputs, 0).iter().filter(|sel| matches!(sel, Sel::Face { .. })).cloned().collect();
    // The first face says which component it is about, until there is a function.
    if k.rows.is_empty()
        && k.clear.is_empty()
        && let Some(Sel::Face { body, .. }) = picked.first()
        && let Some(component) = crate::model_gdt::body_component(app, body)
        && component != k.component
    {
        k.component = component;
        k.picks.clear();
        k.order = None;
    }
    let mut used = new_row(app, host, k, &picked, inputs);
    k.refresh(app);
    let reply = match k.answer.as_ref().map(|a| &a.reply) {
        Some(Ok(reply)) => reply.clone(),
        Some(Err(why)) => {
            host.show([Field::error_status("pmi_refused", why)]);
            role_rows(app, host, k, &json!({"roles": []}), &picked);
            return false;
        }
        None => return false,
    };
    used |= role_rows(app, host, k, &reply, &picked);
    if used {
        // The next function starts with its own faces.
        inputs.iter_mut().for_each(|input| input.items.clear());
        *active = 0;
    }
    if !list(&reply, "suggestions").is_empty() {
        order_rows(app, host, k, &reply);
        suggestion_rows(app, host, k, &reply);
        if k.answer.as_ref().is_some_and(|a| !a.preview.zones.is_empty()) {
            host.show([Field::toggle("pmi_zones", "ui.pmi_faces.zones", &mut k.zones)]);
        }
    }
    false
}

/// Function and its options, and the button that sets it for the picked faces.
fn new_row(app: &SolveApp, host: &mut impl ToolBody, k: &mut Panel, picked: &[Sel], inputs: &[SelInput]) -> bool {
    let functions = function_names(app);
    host.show([Field::choice("pmi_function", "ui.pmi_faces.function", &mut k.new.function, &functions)]);
    let mut set = false;
    host.show([Field::action("pmi_set", "ui.pmi_faces.set", !picked.is_empty(), &mut set)]);
    if set {
        k.new.faces = picked.iter().filter_map(|sel| Spot::of(&app.session, sel)).collect();
        k.new.mate = selection::items(inputs, 1).iter().find_map(|sel| Spot::of(&app.session, sel));
        k.new.key = format!("f{}", k.next);
        k.next += 1;
        k.rows.push(std::mem::replace(&mut k.new, blank()));
    } else if picked.is_empty() && k.rows.is_empty() {
        host.show([Field::hint("pmi_step", tr!(app, "ui.pmi_faces.pick"))]);
    }
    set
}

/// Each function with its faces, load, fit and budget, the saved ones first. Returns whether one
/// took the `picked` faces.
fn role_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Panel, reply: &Value, picked: &[Sel]) -> bool {
    let functions = function_names(app);
    let loads = [tr!(app, "ui.pmi_faces.load_unknown"), tr!(app, "ui.pmi_faces.load_rotating"), tr!(app, "ui.pmi_faces.load_stationary")];
    let sources = source_names(app);
    // A saved one becomes a row of the panel only when it is changed.
    let saved = app.session.doc.face_roles.iter().filter(|r| r.component == k.component && !k.clear.contains(&r.id));
    let mut rows: Vec<Row> = saved.filter(|r| !k.rows.iter().any(|x| x.role == Some(r.id))).map(|r| saved_row(&app.session.doc, r)).collect();
    let own = rows.len();
    rows.extend(k.rows.iter().cloned());
    let (mut remove, mut used) = (None, false);
    let budget = tr!(app, "ui.pmi_faces.budget", unit = length_input::unit(&app.session.doc));
    for (i, row) in rows.iter_mut().enumerate() {
        let said = list(reply, "roles").iter().find(|r| text(r, "key") == row.key).cloned().unwrap_or_default();
        let faces = list(&said, "faces").len().max(row.faces.len());
        let title =
            format!("{} · {}", functions.get(row.function).copied().unwrap_or_default(), tr!(app, "ui.pmi_faces.face_count", n = &faces.to_string()));
        let was = format!("{row:?}");
        let (mut delete, mut take, mut swap) = (false, false, false);
        let id = format!("pmi_role_{}", row.key);
        let more = list(&said, "compatible").len();
        let more_text = tr!(app, "ui.pmi_faces.more", n = &more.to_string());
        let mut fields = Vec::new();
        if text(&said, "status") == "lost" {
            fields.push(Field::warning("lost", text(&said, "why")));
        }
        fields.push(Field::choice("function", "ui.pmi_faces.function", &mut row.function, &functions));
        fields.push(Field::action("swap", "ui.pmi_faces.swap", !picked.is_empty(), &mut swap));
        if more > 0 {
            // The other half of a bore is only taken when the person says so.
            fields.push(Field::hint("more", &more_text));
            fields.push(Field::action("take", "ui.pmi_faces.take", true, &mut take));
        }
        if let Some(body) = said.get("mates_with").and_then(|m| m.get("body")).and_then(Value::as_str) {
            fields.push(Field::value("mate", "ui.pmi_faces.mate", body));
        }
        fields.push(Field::choice("load", "ui.pmi_faces.load", &mut row.load, &loads));
        fields.push(Field::text("fit", "ui.pmi_faces.fit", &mut row.fit, "H7"));
        fields.push(Field::choice("source", "ui.pmi_faces.source", &mut row.source, &sources));
        fields.push(Field::text("why", "ui.pmi_faces.why", &mut row.why, ""));
        fields.push(Field::text("budget", &budget, &mut row.budget, ""));
        fields.push(Field::action("remove", "ui.pmi_faces.remove", true, &mut delete));
        host.show([Field::section(&id, &title, false, fields)]);
        row.compatible |= take;
        if swap {
            // Its load, fit, reason and budget go along.
            (row.faces, row.compatible, used) = (picked.iter().filter_map(|sel| Spot::of(&app.session, sel)).collect(), false, true);
        }
        if delete {
            remove = Some(i);
        } else if i < own && format!("{row:?}") != was {
            k.rows.push(row.clone());
        } else if let Some(mine) = i.checked_sub(own).and_then(|n| k.rows.get_mut(n)) {
            mine.clone_from(row);
        }
    }
    if let Some(gone) = remove.and_then(|i| rows.get(i)) {
        k.clear.extend(gone.role);
        k.rows.retain(|r| r.key != gone.key);
        k.order = None;
    }
    used
}

fn saved_row(doc: &Document, r: &solidcraft_engine::doc::face_roles::FaceRole) -> Row {
    use solidcraft_engine::doc::face_roles::{Load, ValueSource};
    Row {
        key: r.id.to_string(),
        role: Some(r.id),
        faces: Vec::new(),
        mate: None,
        compatible: false,
        function: FUNCTIONS.iter().position(|f| *f == r.role.word()).unwrap_or(0),
        load: match r.load {
            None => 0,
            Some(Load::Rotating) => 1,
            Some(Load::Stationary) => 2,
        },
        fit: r.fit.as_ref().map(|f| f.fit.clone()).unwrap_or_default(),
        source: match r.fit.as_ref().map(|f| f.source) {
            None | Some(ValueSource::Chosen) => 0,
            Some(ValueSource::Required) => 1,
            Some(ValueSource::Supplier) => 2,
        },
        why: r.fit.as_ref().map(|f| f.why.clone()).unwrap_or_default(),
        budget: r.budget_mm.map(|mm| bare(doc, mm)).unwrap_or_default(),
    }
}

fn source_names(app: &SolveApp) -> [&'static str; 3] {
    [tr!(app, "ui.pmi_faces.chosen"), tr!(app, "ui.pmi_faces.required"), tr!(app, "ui.pmi_faces.supplier")]
}

/// What stays free, its places in the design's unit with the decimals the person set for lengths.
fn free_text(app: &SolveApp, free: &Value) -> String {
    let units = &app.session.doc.units;
    let number = |mm| display_units::length_number(mm, units, app.preferences.length_decimals);
    serde_json::from_value(free.clone())
        .map_or_else(|_| text(free, "text").to_owned(), |free| annotation_free_words(&free, display_units::unit_scale(units).1, number))
}

/// The datum order: what each datum holds and what stays free, and the other orders.
fn order_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Panel, reply: &Value) {
    let steps = list(reply, "order");
    let named = |order: &Value| {
        let one = |d: &Value| {
            d.as_array().into_iter().flatten().filter_map(Value::as_str).map(|key| role_name(app, reply, key)).collect::<Vec<_>>().join("-")
        };
        order.as_array().into_iter().flatten().map(one).collect::<Vec<_>>().join(", ")
    };
    let now = Value::Array(steps.iter().map(|x| x["roles"].clone()).collect());
    let mut orders = vec![now.clone()];
    orders.extend(list(reply, "alternatives").iter().map(|a| a["order"].clone()));
    let held = |i: usize| match i {
        0 => reply["holds"].as_u64(),
        _ => list(reply, "alternatives").get(i - 1).and_then(|a| a["holds"].as_u64()),
    };
    let labels: Vec<String> =
        orders.iter().enumerate().map(|(i, o)| tr!(app, "ui.pmi_faces.order_of", order = &named(o), n = &held(i).unwrap_or(0).to_string())).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut chosen = 0;
    host.show([Field::choice("pmi_order", "ui.pmi_faces.order", &mut chosen, &labels)]);
    if chosen != 0 {
        k.order = orders.get(chosen).and_then(|o| serde_json::from_value(o.clone()).ok());
    }
    let lines: Vec<(String, String)> = steps
        .iter()
        .map(|x| {
            let letters = list(x, "letters").iter().filter_map(Value::as_str).collect::<Vec<_>>().join("-");
            let free = &x["free"];
            let said = free_text(app, free);
            let left = if list(free, "slides").is_empty() && list(free, "turns").is_empty() {
                sentence(&said)
            } else {
                tr!(app, "ui.pmi_faces.left", what = &said)
            };
            (letters, format!("{}. {left}", sentence(text(x, "reason"))))
        })
        .collect();
    let mut later = vec![false; lines.len()];
    let mut fields = Vec::new();
    let ids: Vec<String> = (0..lines.len()).map(|i| format!("later_{i}")).collect();
    let line_ids: Vec<String> = (0..lines.len()).map(|i| format!("step_{i}")).collect();
    let captions: Vec<String> = lines.iter().map(|(letters, _)| tr!(app, "ui.pmi_faces.later", letters = letters)).collect();
    for (((i, (letters, line)), later), caption) in lines.iter().enumerate().zip(&mut later).zip(&captions) {
        if let (Some(id), Some(line_id)) = (ids.get(i), line_ids.get(i)) {
            fields.push(Field::value(line_id, letters, line));
            if i + 1 < steps.len() {
                fields.push(Field::action(id, caption, true, later));
            }
        }
    }
    let said: Vec<String> = list(reply, "ambiguities").iter().filter_map(Value::as_str).map(sentence).collect();
    let said_ids: Vec<String> = (0..said.len()).map(|i| format!("ambiguous_{i}")).collect();
    fields.extend(said.iter().zip(&said_ids).map(|(line, id)| Field::hint(id, line)));
    host.show([Field::section("pmi_steps", "ui.pmi_faces.steps", true, fields)]);
    if let Some(i) = later.iter().position(|l| *l)
        && let Ok(mut order) = serde_json::from_value::<Vec<Vec<String>>>(now)
        && i + 1 < order.len()
    {
        order.swap(i, i + 1);
        k.order = Some(order);
    }
}

/// What the engine says, as a sentence of its own.
fn sentence(said: &str) -> String {
    let mut letters = said.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

/// The button of a way out. None for a value: the box for it is there already.
fn remedy_label(app: &SolveApp, remedy: &Value) -> Option<String> {
    let letters = text(remedy, "letters");
    Some(match text(remedy, "do") {
        "restore" if letters.is_empty() => tr!(app, "ui.pmi_faces.do_size").to_owned(),
        "restore" => tr!(app, "ui.pmi_faces.do_datum", letters = letters),
        "bind" => tr!(app, "ui.pmi_faces.do_bind", letters = letters),
        "letters" => tr!(app, "ui.pmi_faces.do_letters", letters = letters),
        "omit" => tr!(app, "ui.pmi_faces.do_omit").to_owned(),
        _ => return None,
    })
}

/// A suggestion's line in the list: what it is, and for which function.
fn title(app: &SolveApp, reply: &Value, x: &Value) -> String {
    format!("{} · {}", name(app, x), role_name(app, reply, text(x, "role")))
}

/// Why OK waits, for the line beside it: the first suggestion something stands in the way of, and
/// what that is.
pub(crate) fn waiting(app: &SolveApp, k: &Panel) -> Option<String> {
    let reply = k.reply()?;
    let issue = list(reply, "issues").iter().find(|i| i["blocks"] == true)?;
    let why = sentence(text(issue, "reason"));
    let about = list(reply, "suggestions").iter().find(|x| text(x, "id") == text(issue, "suggestion"));
    Some(about.map_or_else(|| why.clone(), |x| format!("{}: {why}", title(app, reply, x))))
}

/// The suggestions of each function: a tick, the reason, what is typed for it, and what stands in
/// its way with the ways out.
fn suggestion_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Panel, reply: &Value) {
    let sources = source_names(app);
    let mut done = None;
    for x in list(reply, "suggestions") {
        let id = text(x, "id");
        let pick = k.picks.entry(id.to_owned()).or_default();
        let state = text(x, "state");
        let mut title = title(app, reply, x);
        let datums = datums_text(x);
        if !datums.is_empty() && pick.datums.is_none() {
            title = format!("{title} · {datums}");
        }
        let there = matches!(state, "present" | "not_available" | "conflict");
        let was = pick.on;
        // What the model has already, or can't have, has no tick, unless it was ticked before.
        if there && !pick.on {
            let word = match state {
                "present" => tr!(app, "ui.pmi_faces.present"),
                "conflict" => tr!(app, "ui.pmi_faces.conflict"),
                _ => tr!(app, "ui.pmi_faces.not_available"),
            };
            let line_id = format!("pmi_{id}");
            host.show([Field::value(&line_id, &title, word)]);
        } else {
            let tick = format!("pmi_{id}");
            host.show([Field::toggle(&tick, &title, &mut pick.on)]);
        }
        if pick.on && !was && pick.letters.is_empty() {
            pick.letters = text(x, "letters").to_owned();
        }
        let line = format!("pmi_{id}_reason");
        host.show([Field::hint(&line, &sentence(text(x, "reason")))]);
        if let Some(way) = x.get("remedy").and_then(Value::as_str) {
            let line = format!("pmi_{id}_way");
            host.show([Field::hint(&line, &sentence(way))]);
        }
        if let Some(open) = x.get("open_reason").and_then(Value::as_str) {
            let line = format!("pmi_{id}_open");
            host.show([Field::hint(&line, &sentence(open))]);
        }
        if !pick.on {
            continue;
        }
        let ids = ["letters", "value", "source", "move"].map(|part| format!("pmi_{id}_{part}"));
        let [letters_id, value_id, source_id, move_id] = &ids;
        let mut place = false;
        match text(x, "kind") {
            "datum" => {
                host.show([Field::text(letters_id, "ui.pmi_faces.letters", &mut pick.letters, "")]);
            }
            kind => {
                let unit = length_input::unit(&app.session.doc);
                let label =
                    if kind == "frame" { tr!(app, "ui.pmi_faces.value", unit = unit) } else { tr!(app, "ui.pmi_faces.deviation", unit = unit) };
                if x.get("fit").is_some_and(|f| !f.is_null()) {
                    let line = format!(
                        "{} ({})",
                        text(&x["fit"], "fit"),
                        sources.get(SOURCES.iter().position(|w| *w == text(&x["fit"], "source")).unwrap_or(0)).copied().unwrap_or_default()
                    );
                    host.show([Field::value(value_id, "ui.pmi_faces.fit", &line)]);
                } else {
                    host.show([Field::text(value_id, &label, &mut pick.value, tr!(app, "ui.pmi_faces.open"))]);
                    if !pick.value.trim().is_empty() {
                        host.show([Field::choice(source_id, "ui.pmi_faces.source", &mut pick.source, &sources)]);
                    }
                }
            }
        }
        host.show([Field::action(move_id, "ui.drawing_gdt.move", true, &mut place)]);
        if place {
            k.moving = Some(id.to_owned());
        }
        if k.moving.as_deref() == Some(id) {
            let line = format!("pmi_{id}_place");
            host.show([Field::hint(&line, tr!(app, "ui.model_gdt.place"))]);
        }
        let mut omit = None;
        for (n, issue) in list(reply, "issues").iter().filter(|i| text(i, "suggestion") == id).enumerate() {
            let line = format!("pmi_{id}_issue_{n}");
            host.note([Field::warning(&line, &sentence(text(issue, "reason")))]);
            for (m, remedy) in list(issue, "remedies").iter().enumerate() {
                let Some(label) = remedy_label(app, remedy) else { continue };
                // One Leave Out is enough, after everything that stands in the way.
                if text(remedy, "do") == "omit" {
                    omit = Some((label, remedy));
                    continue;
                }
                let button = format!("pmi_{id}_remedy_{n}_{m}");
                let mut clicked = false;
                host.show([Field::action(&button, &label, true, &mut clicked)]);
                if clicked {
                    done = Some(remedy.clone());
                }
            }
        }
        if let Some((label, remedy)) = omit {
            let button = format!("pmi_{id}_omit");
            let mut clicked = false;
            host.show([Field::action(&button, &label, true, &mut clicked)]);
            if clicked {
                done = Some(remedy.clone());
            }
        }
    }
    if let Some(remedy) = done {
        k.remedy(&remedy);
    }
}

impl Panel {
    /// Does what a remedy's button says.
    fn remedy(&mut self, remedy: &Value) {
        let pick = self.picks.entry(text(remedy, "suggestion").to_owned()).or_default();
        match text(remedy, "do") {
            "omit" => pick.on = false,
            "restore" => {
                pick.on = true;
                if let Some(letters) = remedy.get("letters").and_then(Value::as_str) {
                    pick.letters = letters.to_owned();
                }
            }
            "letters" => pick.letters = text(remedy, "letters").to_owned(),
            "bind" => pick.datums = remedy.get("datums").cloned(),
            _ => {}
        }
    }
}

/// The panel's inputs for the check of every tool (`tools::REGISTRATIONS`). Only picks and choices
/// place something in the view: the values are tolerances, which move nothing.
pub(crate) fn registration() -> Result<solidcraft_ui_intent::form::registration::Registration, String> {
    use solidcraft_ui_intent::NodeId;
    use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
    use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};
    let node = |id: &str| NodeId::new(id).map_err(|e| e.to_string());
    let parent = node("pmi_from_faces")?;
    let mut outcome = PickOutcome::default();
    let pick = GeometryPick {
        label: "ui.pmi_faces.faces",
        prompt: "",
        help: "",
        active: true,
        filled: false,
        available: true,
        clearable: true,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    };
    let mating = GeometryPick { label: "ui.pmi_faces.mate", active: false, listed: None, ..pick };
    let mut mating_outcome = PickOutcome::default();
    let (mut row, mut chosen, mut order, mut source, mut on) = (blank(), Pick::default(), 0, 0, false);
    let fields = [
        Field::accessory("faces", Accessory::GeometryPick(&pick, &mut outcome)),
        Field::accessory("mate", Accessory::GeometryPick(&mating, &mut mating_outcome)),
        Field::choice("function", "ui.pmi_faces.function", &mut row.function, &["support"]),
        Field::choice("load", "ui.pmi_faces.load", &mut row.load, &LOADS),
        Field::text("fit", "ui.pmi_faces.fit", &mut row.fit, ""),
        Field::choice("fit_source", "ui.pmi_faces.source", &mut row.source, &SOURCES),
        Field::text("why", "ui.pmi_faces.why", &mut row.why, ""),
        Field::text("budget", "ui.pmi_faces.budget", &mut row.budget, ""),
        Field::choice("order", "ui.pmi_faces.order", &mut order, &[""]),
        Field::toggle("suggestion", "ui.pmi_faces.title", &mut on),
        Field::text("value", "ui.pmi_faces.value", &mut chosen.value, ""),
        Field::choice("value_source", "ui.pmi_faces.source", &mut source, &SOURCES),
        Field::text("letters", "ui.pmi_faces.letters", &mut chosen.letters, ""),
    ];
    let panel = |parameter: &'static str, field: &str| -> Result<Input<'static>, String> {
        Ok(Input { parameter: Some(parameter), route: Route::Panel(parent.child(field).map_err(|e| e.to_string())?) })
    };
    let system = |parameter: &'static str, reason: &'static str| Input { parameter: Some(parameter), route: Route::System { reason } };
    let mut inputs = vec![
        Input {
            parameter: None,
            route: Route::PickGroup {
                field: parent.child("faces").map_err(|e| e.to_string())?,
                role: node("faces")?,
                parameters: &["draft[].set.faces[].body", "draft[].set.faces[].index", "draft[].set.faces[][]"],
            },
        },
        Input {
            parameter: None,
            route: Route::PickGroup {
                field: parent.child("mate").map_err(|e| e.to_string())?,
                role: node("mate")?,
                parameters: &["draft[].set.mates_with.body", "draft[].set.mates_with.index", "draft[].set.mates_with[]"],
            },
        },
        panel("draft[].set.function", "function")?,
        panel("draft[].set.load", "load")?,
        panel("draft[].set.fit.fit", "fit")?,
        panel("draft[].set.fit.source", "fit_source")?,
        panel("draft[].set.fit.why", "why")?,
        panel("draft[].set.budget_mm", "budget")?,
        panel("order[][]", "order")?,
        panel("accept[].id", "suggestion")?,
        panel("accept[].value_mm", "value")?,
        panel("accept[].source", "value_source")?,
        panel("accept[].letters", "letters")?,
    ];
    let own = "the panel keeps it for the row or suggestion it belongs to";
    inputs.extend(["draft[].key", "draft[].role", "clear[]"].map(|p| system(p, own)));
    inputs.push(system("draft[].set.with_compatible", "Add Them, the button under the function, sets it"));
    inputs.push(system("accept[].at[]", "the click after Move gives it"));
    inputs.extend(
        ["accept[].datums[].letters", "accept[].datums[].material", "accept[].datums[].common[].letters", "accept[].datums[].common[].material"]
            .map(|p| system(p, "the button that names another datum gives it")),
    );
    inputs.extend(["component", "draft[].set.component"].map(|p| system(p, "the component of the picked faces")));
    inputs.extend(
        [
            "roles[]",
            "plane",
            "dry_run",
            "draft[].set.faces[].point[]",
            "draft[].set.faces[].path[]",
            "draft[].set.mates_with.point[]",
            "draft[].set.mates_with.path[]",
        ]
        .map(|p| system(p, "for scripts and agents: the panel leaves it out")),
    );
    let mode = Mode::bind(node("faces")?, &parent, &fields, &inputs, None)?;
    Ok(Registration::Interactive { command: ACCEPT, boundary: parent, modes: vec![mode], inventory: None })
}

/// Whether OK can run: there is something to save, and nothing stands in the way.
pub(crate) fn ready(k: &Panel) -> bool {
    k.has_work() && k.reply().is_some_and(|r| !list(r, "issues").iter().any(|i| i["blocks"] == true))
}

/// OK: the command that saves the functions and makes what is ticked, as one undo step.
pub(crate) fn commands(app: &SolveApp, k: &Panel) -> Vec<(String, Value)> {
    vec![(ACCEPT.to_owned(), k.request(&app.session.doc))]
}

/// Runs OK. The command checks again: what changed since the panel last looked is said there.
pub(crate) fn run(app: &mut SolveApp, k: &Panel) -> Result<(), String> {
    let asked = k.request(&app.session.doc);
    let reply = app.run(ACCEPT, asked)?;
    if reply["applied"] == true {
        return Ok(());
    }
    let first = list(&reply, "issues").iter().find(|i| i["blocks"] == true).map(|i| text(i, "reason").to_owned());
    Err(first.unwrap_or_else(|| tr!(app, "ui.pmi_faces.refused").to_owned()))
}

fn panel(app: &SolveApp) -> Option<&Panel> {
    match &app.dialog.as_ref()?.kind {
        Kind::PmiFromFaces(k) => Some(k),
        _ => None,
    }
}

/// Each frame: the annotations OK would make, in the accent colour.
pub(crate) fn show(app: &SolveApp, painter: &egui::Painter, proj: &Proj, pointer: Option<Pos2>) {
    let Some((k, answer)) = panel(app).and_then(|k| Some((k, k.answer.as_ref()?))) else { return };
    let ink = Tokens::get().accent;
    let scale = model_annotations::view_pixels_per_mm(app, proj);
    let to_screen = |id: &str, at: Vec3| match (pointer, answer.preview.planes.get(id)) {
        (Some(p), Some(_)) if k.moving.as_deref() == Some(id) => Some(p),
        _ => proj.to_screen(at),
    };
    if k.zones {
        answer.preview.zones.iter().for_each(|z| z.outline(app, painter, proj));
    }
    for (id, p) in &answer.preview.boxes {
        if let Some(at) = to_screen(id, p.at()) {
            let rect = p.paint_at(painter, proj, at, ink, scale);
            crate::scenario::publish_target(&format!("pmi:{id}"), rect);
        }
    }
    for (id, at, ends, value) in &answer.preview.sizes {
        let Some(at) = to_screen(id, *at) else { continue };
        let galley = painter.layout_no_wrap(value.clone(), egui::FontId::proportional(Tokens::get().font_body), ink);
        let rect = egui::Rect::from_center_size(at, galley.size());
        for end in ends.iter().filter_map(|e| proj.to_screen(*e)) {
            painter.line_segment([end, at], egui::Stroke::new(1.0, ink));
        }
        painter.rect_filled(rect.expand(3.0), 2.0, Tokens::get().panel);
        painter.galley(rect.min, galley, ink);
        crate::scenario::publish_target(&format!("pmi:{id}"), rect);
    }
}

/// A click in the view while a label is placed: puts it there. Everything else the panel holds stays.
pub(crate) fn click(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    let Some((id, plane)) = panel(app).and_then(|k| {
        let id = k.moving.clone()?;
        let plane = k.answer.as_ref()?.preview.planes.get(&id).copied();
        Some((id, plane))
    }) else {
        return false;
    };
    let local: Option<Vec2> = plane.and_then(|plane| crate::dim_view::on_plane(proj, &plane, p));
    if let Some(Kind::PmiFromFaces(k)) = app.dialog.as_mut().map(|d| &mut d.kind) {
        // A click that misses the plane, seen from its edge, places nothing: the next one can.
        if let Some(at) = local {
            k.picks.entry(id).or_default().at = Some([at.x, at.y]);
            k.moving = None;
        }
    }
    true
}

#[cfg(test)]
#[path = "pmi_from_faces_tests.rs"]
mod tests;
