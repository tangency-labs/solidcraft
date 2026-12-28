//! Weld-on Parts (`weld.part.place`, `weld.part.edit`): studs, weld nuts, earthing parts and pins, each placed together
//! with its weld. The kinds and sizes come from `weld.part.library`; the commands check the values. A row that means
//! nothing for the kind picked is not there.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_ui_text::{format, tr_by_id};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::length_input;
use crate::selection::{AXES, EDGES, FACES, POINTS, SelInput};
use crate::tool_form::{Content, Field, Report};

const PLACE: &str = "weld.part.place";
const EDIT: &str = "weld.part.edit";
/// The labels of the two pick boxes.
const PLACES: &str = "ui.weld_part.places";
const DIRECTION: &str = "ui.weld_part.direction";
/// The four buttons: a group's id in the library and its label.
const GROUPS: [(&str, &str); 4] =
    [("stud", "ui.weld_part.stud"), ("nut", "ui.weld_part.nut"), ("earthing", "ui.weld_part.earthing"), ("pin", "ui.weld_part.pin")];
/// What Arrange offers, by its index.
const ARRANGE: [&str; 4] = ["ui.weld_part.single", "ui.weld_part.row", "ui.weld_part.grid", "ui.weld_part.circle"];
const ROW: usize = 1;
const GRID: usize = 2;
const CIRCLE: usize = 3;
/// The most parts one layout sets out, as the command takes it.
const MOST: f64 = 1000.0;
/// The most places left out that are told one by one.
const TOLD: usize = 6;

/// One listed size of a kind, as `weld.part.library` gives it.
#[derive(Clone, Debug, Deserialize)]
struct Size {
    size: String,
    dims: BTreeMap<String, f64>,
    lengths: Vec<f64>,
    #[serde(default)]
    default_length: Option<f64>,
}

/// One kind of weld-on part, as `weld.part.library` gives it.
#[derive(Clone, Debug, Deserialize)]
struct PartKind {
    id: String,
    group: String,
    what: String,
    label: String,
    standard: String,
    source: String,
    one_maker: bool,
    processes: Vec<String>,
    keys: Vec<String>,
    proposed: Vec<String>,
    sizes: Vec<Size>,
}

impl PartKind {
    /// The dimensions that have a box of their own. The length has its row, and `under` of a screw is its Welded buttons.
    fn boxes(&self) -> impl Iterator<Item = &str> {
        self.keys.iter().map(String::as_str).filter(move |key| *key != "len" && !(*key == "under" && self.what == "screw"))
    }

    /// Whether the part has a length to choose.
    fn long(&self) -> bool {
        self.keys.iter().any(|key| key == "len") || self.sizes.iter().any(|row| !row.lengths.is_empty() || row.dims.contains_key("len"))
    }

    /// Its name in the user's language, with its standard or maker.
    fn shown(&self) -> String {
        let id = format!("ui.weld_part.kind.{}", self.id);
        let name = match tr_by_id(&id) {
            shown if shown == id => self.label.clone(),
            shown => shown.to_owned(),
        };
        if self.standard.is_empty() { name } else { format!("{name} ({})", self.standard) }
    }
}

/// The panel's state.
#[derive(Clone, Debug)]
pub struct WeldPart {
    /// The library, read once.
    lib: Arc<Vec<PartKind>>,
    kind: usize,
    /// Index into the kind's sizes; past the last: every dimension typed.
    size: usize,
    /// The typed dimensions, by key, as text.
    typed: Vec<(String, String)>,
    /// The name of a typed thread, `1/4-20 UNC`.
    thread_name: String,
    /// Index into the size's lengths; past the last: `length` as typed.
    listed_length: usize,
    length: String,
    /// A weld screw: 0 welded under its head, 1 on it.
    head: usize,
    /// Index into [`ARRANGE`].
    arrange: usize,
    count: [String; 2],
    pitch: [String; 2],
    diameter: String,
    start: String,
    /// The direction the layout was saved with, until another is picked.
    along: Option<[f64; 3]>,
    /// That direction is given up: along the face's longest edge again.
    longest: bool,
    material: String,
    /// The component changed; none while a new part is placed.
    pub editing: Option<u64>,
    /// How many places that part was put at.
    put_at: usize,
    /// The Weld panel this one took over from at a click on a bare plate: it comes back when a stud that is there already
    /// is clicked.
    pub(crate) weld: Option<Box<crate::dialogs_weld::WeldDialog>>,
    /// What the panel said when it opened on that part: only what differs is sent.
    opened: Map<String, Value>,
}

/// The library, read without changing anything.
fn library(app: &SolveApp) -> Vec<PartKind> {
    let reply = app.session.scratch().execute("weld.part.library", &json!({})).ok();
    reply.and_then(|mut v| serde_json::from_value(v.get_mut("kinds")?.take()).ok()).unwrap_or_default()
}

/// The panel with nothing chosen yet: the first kind, one part at each place.
fn fresh(app: &SolveApp) -> WeldPart {
    let doc = &app.session.doc;
    let mut k = WeldPart {
        lib: Arc::new(library(app)),
        kind: 0,
        size: 0,
        typed: Vec::new(),
        thread_name: String::new(),
        listed_length: 0,
        length: String::new(),
        head: 0,
        arrange: 0,
        count: ["3".into(), "2".into()],
        pitch: [length_input::default(doc, "50"), length_input::default(doc, "50")],
        diameter: length_input::default(doc, "100"),
        start: "0 deg".into(),
        along: None,
        longest: false,
        material: "Steel".into(),
        editing: None,
        put_at: 0,
        weld: None,
        opened: Map::new(),
    };
    choose(doc, &mut k, 0);
    k
}

fn direction_input() -> SelInput {
    SelInput::new(DIRECTION, EDGES | AXES, false).tip("ui.weld_part.direction_tip").follows_control()
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    // (the library command only lists: started from the app it opens the panel that shows it, as Standard Parts does)
    matches!(id, PLACE | "weld.part.library").then(|| {
        let places = SelInput::new(PLACES, FACES | EDGES | POINTS, true).places().tip("ui.weld_part.places_tip");
        (Kind::WeldPart(Box::new(fresh(app))), vec![places, direction_input()])
    })
}

/// Edit: the panel of a weld-on part of the design, all rows as it is now. `None` for any other component.
pub fn for_component(app: &SolveApp, component: u64) -> Option<(Kind, Vec<SelInput>)> {
    let doc = &app.session.doc;
    let part = doc.parts.get(&component)?;
    let mut k = fresh(app);
    let lib = Arc::clone(&k.lib);
    let index = lib.iter().position(|kind| kind.id == part.family)?;
    let kind = lib.get(index)?;
    let record = doc.weld_parts.get(&component);
    let typed = record.map(|r| r.typed.clone()).unwrap_or_default();
    choose(doc, &mut k, index);

    let listed = kind.sizes.iter().position(|row| row.size == part.size);
    if let Some(row) = listed.filter(|_| typed.is_empty()) {
        size_to(doc, &mut k, row);
    } else {
        let mut dims = listed.and_then(|row| kind.sizes.get(row)).map(|row| row.dims.clone()).unwrap_or_default();
        dims.extend(typed.iter().map(|(key, v)| (key.clone(), *v)));
        k.size = kind.sizes.len();
        k.typed = boxes(doc, kind, &dims);
        k.thread_name = if part.size == "typed" { String::new() } else { part.size.clone() };
        k.head = usize::from(typed.get("under") == Some(&0.0));
    }
    if let Some(mm) = part.length.or_else(|| typed.get("len").copied()) {
        length_to(doc, &mut k, mm);
    }
    let state = app.session.model.state();
    let own = state.bodies.iter().find(|b| doc.model_body_component(b) == component);
    if let Some(material) = own.and_then(|b| doc.materials.get(&b.name)) {
        k.material = material.clone();
    }

    k.editing = Some(component);
    let placed = doc.occurrences.iter().filter(|o| o.component == component).count();
    k.put_at = record.map_or(placed, |r| r.at.len());
    // Read as the JSON the command takes, so that what is shown is what is sent back.
    let saved = record.and_then(|r| serde_json::to_value(r.layout.as_ref()?).ok()).unwrap_or_default();
    let mm = |v: &Value| v.as_f64().map(|mm| length_input::model(doc, mm)).unwrap_or_default();
    if let Some(row) = saved.get("row") {
        k.arrange = ROW;
        k.count[0] = row["count"].to_string();
        k.pitch[0] = mm(&row["pitch"]);
        k.along = serde_json::from_value(row["along"].clone()).ok();
    } else if let Some(grid) = saved.get("grid") {
        k.arrange = GRID;
        k.count = [0, 1].map(|i| grid["count"][i].to_string());
        k.pitch = [0, 1].map(|i| mm(&grid["pitch"][i]));
        k.along = serde_json::from_value(grid["along"].clone()).ok();
    } else if let Some(circle) = saved.get("circle") {
        k.arrange = CIRCLE;
        k.count[0] = circle["count"].to_string();
        k.diameter = mm(&circle["diameter"]);
        k.start = format!("{} deg", circle["start_deg"].as_f64().unwrap_or(0.0));
    }
    let inputs = if k.can_arrange() { vec![direction_input()] } else { Vec::new() };
    k.opened = args(app, &k, &inputs).unwrap_or_default();
    Some((Kind::WeldPart(Box::new(k)), inputs))
}

/// New: the next part of the same kind and sizes, at places still to pick.
pub fn again(k: &mut WeldPart, inputs: &mut [SelInput]) {
    if k.editing.is_none()
        && let Some(places) = inputs.iter_mut().find(|i| i.label == PLACES)
    {
        places.items.clear();
        places.from_face.clear();
    }
}

impl WeldPart {
    fn kind(&self) -> Option<&PartKind> {
        self.lib.get(self.kind)
    }

    fn row(&self) -> Option<&Size> {
        self.kind()?.sizes.get(self.size)
    }

    /// The lengths the size is listed in.
    fn lengths(&self) -> &[f64] {
        self.row().map_or(&[][..], |row| &row.lengths)
    }

    /// Whether the part can be set out in a row, a grid or a circle: that starts from one place.
    fn can_arrange(&self) -> bool {
        self.editing.is_none() || self.put_at <= 1
    }
}

/// Another kind: the size of the same name, else M8, else its first.
fn choose(doc: &Document, k: &mut WeldPart, index: usize) {
    let was = k.row().map(|row| row.size.clone()).unwrap_or_default();
    k.kind = index;
    k.typed.clear();
    k.thread_name.clear();
    let lib = Arc::clone(&k.lib);
    let Some(kind) = lib.get(index) else { return };
    let named = |name: &str| kind.sizes.iter().position(|row| row.size == name);
    size_to(doc, k, named(&was).or_else(|| named("M8")).unwrap_or(0));
}

/// Another size: its usual length, or, past the last one, the dimensions there were, to type over.
fn size_to(doc: &Document, k: &mut WeldPart, size: usize) {
    let had = k.row().map(|row| row.dims.clone()).unwrap_or_default();
    k.size = size;
    let usual = match k.row() {
        Some(row) => row.default_length.or_else(|| row.lengths.first().copied()),
        None => {
            if let Some(kind) = k.kind() {
                k.typed = boxes(doc, kind, &had);
            }
            // (the length stays as it reads)
            k.listed_length = 0;
            None
        }
    };
    if let Some(mm) = usual {
        length_to(doc, k, mm);
    }
}

fn length_to(doc: &Document, k: &mut WeldPart, mm: f64) {
    k.length = length_input::model(doc, mm);
    k.listed_length = k.lengths().iter().position(|l| (l - mm).abs() < 1e-9).unwrap_or(k.lengths().len());
}

/// The boxes of a typed part, filled from `dims`, in the kind's order.
fn boxes(doc: &Document, kind: &PartKind, dims: &BTreeMap<String, f64>) -> Vec<(String, String)> {
    kind.boxes().map(|key| (key.to_owned(), dims.get(key).map(|mm| length_input::model(doc, *mm)).unwrap_or_default())).collect()
}

/// The label of a dimension, by its key in the library.
fn dimension(key: &str) -> Option<&'static str> {
    Some(match key {
        "d" => "ui.weld_part.dim.d",
        "pitch" => "ui.weld_part.dim.pitch",
        "foot" => "ui.weld_part.dim.foot",
        "foot_h" => "ui.weld_part.dim.foot_h",
        "flange_d" => "ui.weld_part.dim.flange_d",
        "flange_h" => "ui.weld_part.dim.flange_h",
        "collar_d" => "ui.weld_part.dim.collar_d",
        "collar_h" => "ui.weld_part.dim.collar_h",
        "under" => "ui.weld_part.dim.under",
        "head_d" => "ui.weld_part.dim.head_d",
        "head_h" => "ui.weld_part.dim.head_h",
        "af" => "ui.weld_part.dim.af",
        "height" => "ui.weld_part.dim.height",
        "pilot_d" => "ui.weld_part.dim.pilot_d",
        "pilot_h" => "ui.weld_part.dim.pilot_h",
        "bore" => "ui.weld_part.dim.bore",
        "bore_l" => "ui.weld_part.dim.bore_l",
        "plain" => "ui.weld_part.dim.plain",
        "weld_d" => "ui.weld_part.dim.weld_d",
        "weld_h" => "ui.weld_part.dim.weld_h",
        "t" => "ui.weld_part.dim.t",
        "foot_w" => "ui.weld_part.dim.foot_w",
        "foot_l" => "ui.weld_part.dim.foot_l",
        "tab_w" => "ui.weld_part.dim.tab_w",
        "tab_l" => "ui.weld_part.dim.tab_l",
        "hole" => "ui.weld_part.dim.hole",
        "hole_at" => "ui.weld_part.dim.hole_at",
        _ => return None,
    })
}

/// [`dimension`] in the user's language; a key the library gains later shows as it is.
fn dimension_name(key: &str) -> String {
    dimension(key).map_or_else(|| key.replace('_', " "), |id| tr_by_id(id).to_owned())
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, inputs: &mut [SelInput]) -> bool {
    let lib = Arc::clone(&k.lib);
    if lib.is_empty() {
        host.hide_picks(&[DIRECTION]);
        return render(host, [Field::hint("weld_part_unavailable", tr_by_id("ui.weld_part.unavailable"))]);
    }
    kind_rows(app, host, k, &lib);
    let Some(kind) = lib.get(k.kind) else { return false };
    let mut enter = size_rows(app, host, k, kind);
    if k.can_arrange() {
        enter |= arrange_rows(host, k, inputs);
    }
    let names = app.session.doc.material_names();
    let shown: Vec<&str> = names.iter().map(String::as_str).collect();
    let was = names.iter().position(|name| *name == k.material).unwrap_or(0);
    let mut material = was;
    enter |= render(host, [Field::choice("weld_part_material", "Material", &mut material, &shown)]);
    if material != was
        && let Some(name) = names.get(material)
    {
        k.material = name.clone();
    }
    let lines: Vec<Report> = told(app, k, kind).into_iter().enumerate().map(|(i, text)| Report::line(&format!("weld_part_line_{i}"), text)).collect();
    render(host, [Field::content("weld_part_told", Content::Report(&lines))]);
    enter
}

/// Type and Kind; of a part that stands already, only what it is.
fn kind_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, lib: &[PartKind]) {
    let doc = &app.session.doc;
    let Some(now) = lib.get(k.kind) else { return };
    if k.editing.is_some() {
        render(host, [Field::value("weld_part_kind", "ui.weld_part.kind", &now.shown())]);
        return;
    }
    let was = GROUPS.iter().position(|(id, _)| *id == now.group).unwrap_or(0);
    let mut group = was;
    render(host, [Field::segments("weld_part_group", "Type", &mut group, &GROUPS.map(|(_, label)| label), &[])]);
    if group != was
        && let Some(first) = GROUPS.get(group).and_then(|(id, _)| lib.iter().position(|kind| kind.group == *id))
    {
        choose(doc, k, first);
    }
    let Some(now) = lib.get(k.kind) else { return };
    let shown: Vec<(usize, String)> = lib.iter().enumerate().filter(|(_, kind)| kind.group == now.group).map(|(i, kind)| (i, kind.shown())).collect();
    let names: Vec<&str> = shown.iter().map(|(_, name)| name.as_str()).collect();
    let was = shown.iter().position(|(i, _)| *i == k.kind).unwrap_or(0);
    let mut at = was;
    render(host, [Field::choice("weld_part_kind", "ui.weld_part.kind", &mut at, &names)]);
    if at != was
        && let Some((index, _)) = shown.get(at)
    {
        choose(doc, k, *index);
    }
}

/// Size, the typed dimensions, Length and a screw's Welded.
fn size_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, kind: &PartKind) -> bool {
    let doc = &app.session.doc;
    let mut enter = false;
    if !kind.sizes.is_empty() {
        let names: Vec<&str> = kind.sizes.iter().map(|row| row.size.as_str()).chain(["ui.weld_part.typed"]).collect();
        let mut size = k.size;
        enter |= render(host, [Field::choice("weld_part_size", "Size", &mut size, &names)]);
        if size != k.size {
            size_to(doc, k, size);
        }
    }
    if k.size >= kind.sizes.len() {
        let labels: Vec<(String, String)> = k.typed.iter().map(|(key, _)| (format!("weld_part_{key}"), dimension_name(key))).collect();
        let mut fields: Vec<Field<'_>> =
            labels.iter().zip(&mut k.typed).map(|((id, label), (_, text))| Field::expr(id.as_str(), label.as_str(), text, "")).collect();
        if kind.keys.iter().any(|key| key == "pitch") {
            let help = tr_by_id("ui.weld_part.thread_name_tip");
            fields.push(Field::text("weld_part_thread", "ui.weld_part.thread_name", &mut k.thread_name, "1/4-20 UNC").with_help(help));
        }
        enter |= render(host, fields);
    }
    if kind.long() {
        let lengths = k.lengths().to_vec();
        if !lengths.is_empty() {
            let shown: Vec<String> = lengths.iter().map(|mm| length_input::shown(doc, *mm)).collect();
            let names: Vec<&str> = shown.iter().map(String::as_str).chain(["ui.weld_part.other_length"]).collect();
            enter |= render(host, [Field::choice("weld_part_listed_length", "Length", &mut k.listed_length, &names)]);
        }
        match lengths.get(k.listed_length) {
            // (another length starts from this one)
            Some(mm) => k.length = length_input::model(doc, *mm),
            None => enter |= render(host, [Field::expr("weld_part_length", "Length", &mut k.length, "")]),
        }
    }
    if kind.what == "screw" {
        let sides = ["ui.weld_part.under_head", "ui.weld_part.on_head"];
        let help = tr_by_id("ui.weld_part.welded_tip");
        enter |= render(host, [Field::segments("weld_part_head", "ui.weld_part.welded", &mut k.head, &sides, &[]).with_help(help)]);
    }
    enter
}

/// Arrange, and what a row, a grid or a circle needs.
fn arrange_rows(host: &mut impl ToolBody, k: &mut WeldPart, inputs: &[SelInput]) -> bool {
    let mut enter = render(host, [Field::choice("weld_part_arrange", "ui.weld_part.arrange", &mut k.arrange, &ARRANGE)]);
    let directed = matches!(k.arrange, ROW | GRID);
    if !directed {
        host.hide_picks(&[DIRECTION]);
    }
    let kept = k.along.is_some() && !k.longest;
    let ([count, count2], [pitch, pitch2]) = (&mut k.count, &mut k.pitch);
    let mut fields = Vec::new();
    if k.arrange != 0 {
        fields.push(Field::expr("weld_part_count", "ui.weld_part.count", count, ""));
    }
    if directed {
        fields.push(Field::expr("weld_part_pitch", "ui.weld_part.pitch", pitch, "").reveals(&[DIRECTION]));
    }
    if k.arrange == GRID {
        fields.push(Field::expr("weld_part_count2", "ui.weld_part.count2", count2, ""));
        fields.push(Field::expr("weld_part_pitch2", "ui.weld_part.pitch2", pitch2, ""));
    }
    if k.arrange == CIRCLE {
        fields.push(Field::expr("weld_part_diameter", "Diameter", &mut k.diameter, ""));
        fields.push(Field::expr("weld_part_start", "Start angle", &mut k.start, ""));
    }
    if directed && picks(inputs, DIRECTION).is_empty() {
        if k.along.is_some() {
            fields.push(Field::toggle("weld_part_longest", "ui.weld_part.along_longest", &mut k.longest));
        }
        let id = if kept { "ui.weld_part.direction_kept" } else { "ui.weld_part.direction_longest" };
        fields.push(Field::hint("weld_part_direction", tr_by_id(id)));
    }
    enter |= render(host, fields);
    enter
}

/// The lines under the rows: the process and its collar, where the sizes come from, what is a proposal, and what the
/// preview left out or noted.
fn told(app: &SolveApp, k: &WeldPart, kind: &PartKind) -> Vec<String> {
    let doc = &app.session.doc;
    let mut lines = Vec::new();
    if let Some(process) = kind.processes.first() {
        let size = |key: &str| k.row().and_then(|row| row.dims.get(key)).map(|mm| length_input::shown(doc, *mm));
        // (a flanged stud's or a pin's own collar is no weld collar: only drawn arc has one)
        lines.push(match (size("collar_d"), size("collar_h")) {
            (Some(d), Some(h)) if process == "783" => format("ui.weld_part.welded_collar", &[("process", process), ("diameter", &d), ("height", &h)]),
            _ => format("ui.weld_part.welded_by", &[("process", process)]),
        });
    }
    let source = if kind.one_maker { "ui.weld_part.source_one_maker" } else { "ui.weld_part.source" };
    lines.push(format(source, &[("source", &kind.source)]));
    let proposed: Vec<String> = kind.boxes().filter(|key| kind.proposed.iter().any(|p| p == key)).map(dimension_name).collect();
    if !proposed.is_empty() {
        lines.push(format("ui.weld_part.proposed", &[("list", &proposed.join(", "))]));
    }
    if let Some(component) = k.editing {
        let weld = doc.weld_parts.get(&component).and_then(|record| record.weld);
        if !weld.is_some_and(|id| doc.welds.iter().any(|w| w.id == id)) {
            lines.push(tr_by_id("ui.weld_part.weld_again").to_owned());
        }
    }
    if let Some(reply) = &app.preview.report {
        let told = |words: &str| crate::dialogs_weld::by_command(words, solidcraft_ui_text::locale()).unwrap_or_else(|| words.to_owned());
        lines.extend(reply["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(told));
        let left: &[Value] = reply["left_out"].as_array().map_or(&[], Vec::as_slice);
        for l in left.iter().take(TOLD) {
            lines.push(format("ui.weld_part.left_out", &[("place", &l["place"].to_string()), ("why", &told(l["why"].as_str().unwrap_or_default()))]));
        }
        if left.len() > TOLD {
            lines.push(format("ui.weld_part.left_out_more", &[("count", &(left.len() - TOLD).to_string())]));
        }
    }
    lines
}

fn picks<'a>(inputs: &'a [SelInput], label: &str) -> &'a [Sel] {
    inputs.iter().find(|i| i.label == label).map_or(&[][..], |i| &i.items)
}

/// The places picked, one for each. A click on a hole's rim may pick both halves of its circle: that is one place.
fn places(app: &SolveApp, items: &[Sel]) -> Result<Vec<[f64; 3]>, String> {
    let mut rims: Vec<([f64; 3], f64)> = Vec::new();
    let mut at = Vec::new();
    for sel in items {
        if let Sel::Edge { body, index, .. } = sel
            && let Some((middle, _, radius)) = crate::dialogs::edge_circle(&app.session, body, *index)
        {
            let middle: [f64; 3] = middle.into();
            let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
            if rims.iter().any(|(m, r)| near(*r, radius) && m.iter().zip(middle).all(|(a, b)| near(*a, b))) {
                continue;
            }
            rims.push((middle, radius));
        }
        // a sketch point is picked as "<sketch id>:<point id>"
        let of_sketch = match sel {
            Sel::SketchPoint { id } => {
                id.split_once(':').and_then(|(sketch, id)| Some(Sel::ExternalSketchPoint { sketch: sketch.parse().ok()?, id: id.to_owned() }))
            }
            _ => None,
        };
        let point = crate::primitive_placement::world_point(&app.session, of_sketch.as_ref().unwrap_or(sel));
        at.push(point.ok_or_else(|| tr_by_id("error.weld_part_place"))?.into());
    }
    Ok(at)
}

/// The length typed as `text`, mm; `label` names its row where it does not read.
fn mm(app: &SolveApp, label: &str, text: &str) -> Result<f64, String> {
    length_input::eval(&app.session.doc, text, ValueKind::Length).map_err(|e| format!("{label}: {e}"))
}

fn count(app: &SolveApp, text: &str) -> Result<u32, String> {
    let v = length_input::eval(&app.session.doc, text, ValueKind::Unitless).map_err(|e| e.to_string())?;
    if v.fract() == 0.0 && (1.0..=MOST).contains(&v) { Ok(v as u32) } else { Err(tr_by_id("error.weld_part_count").into()) }
}

/// The layout as the commands take it.
fn layout(app: &SolveApp, k: &WeldPart, inputs: &[SelInput]) -> Result<Value, String> {
    let pitch = |i: usize| mm(app, tr_by_id("ui.weld_part.pitch"), &k.pitch[i]);
    let directed = |mut set_out: Value| -> Result<Value, String> {
        let along = match picks(inputs, DIRECTION).first() {
            // (a round edge would give the way of its axis, which nobody sees in the edge clicked)
            Some(Sel::Edge { body, index, .. }) if crate::dialogs::edge_circle(&app.session, body, *index).is_some() => {
                return Err(tr_by_id("error.weld_part_direction").into());
            }
            Some(sel) => Some(crate::dialogs::axis_of(app, sel).ok_or_else(|| tr_by_id("error.weld_part_direction"))?.1.into()),
            None => k.along.filter(|_| !k.longest),
        };
        // (none: the engine takes the face's longest straight edge)
        if let Some(along) = along {
            set_out["along"] = json!(along);
        }
        Ok(set_out)
    };
    Ok(match k.arrange {
        ROW => json!({"row": directed(json!({"count": count(app, &k.count[0])?, "pitch": pitch(0)?}))?}),
        GRID => json!({"grid": directed(json!({"count": [count(app, &k.count[0])?, count(app, &k.count[1])?], "pitch": [pitch(0)?, pitch(1)?]}))?}),
        CIRCLE => {
            let turn = length_input::eval_or_zero(&app.session.doc, &k.start, ValueKind::Angle).map_err(|e| e.to_string())?;
            let diameter = mm(app, tr_by_id("Diameter"), &k.diameter)?;
            json!({"circle": {"count": count(app, &k.count[0])?, "diameter": diameter, "start_deg": turn.to_degrees()}})
        }
        _ => json!("single"),
    })
}

/// What the rows say of the part, under the keys both commands take.
fn args(app: &SolveApp, k: &WeldPart, inputs: &[SelInput]) -> Result<Map<String, Value>, String> {
    let kind = k.kind().ok_or_else(|| tr_by_id("ui.weld_part.unavailable"))?;
    let mut p = Map::new();
    if let Some(row) = k.row() {
        p.insert("size".into(), json!(row.size));
    } else {
        let mut typed = Map::new();
        // (an empty box: the part is without it, or the command asks for it)
        for (key, text) in k.typed.iter().filter(|(_, text)| !text.trim().is_empty()) {
            typed.insert(key.clone(), json!(mm(app, &dimension_name(key), text)?));
        }
        if kind.what == "screw" && k.head == 1 {
            typed.insert("under".into(), json!(0.0));
        }
        p.insert("typed".into(), Value::Object(typed));
        let name = k.thread_name.trim();
        if !name.is_empty() {
            p.insert("thread_name".into(), json!(name));
        }
    }
    if kind.long() {
        let length = match k.lengths().get(k.listed_length) {
            Some(mm) => *mm,
            None => mm(app, tr_by_id("Length"), &k.length)?,
        };
        p.insert("length".into(), json!(length));
    }
    if k.can_arrange() {
        p.insert("layout".into(), layout(app, k, inputs)?);
    }
    p.insert("material".into(), json!(k.material));
    Ok(p)
}

/// The command OK runs: the part placed, or of a part that stands already only what was changed.
pub fn commands(app: &SolveApp, k: &WeldPart, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let mut p = args(app, k, inputs)?;
    let Some(component) = k.editing else {
        let at = places(app, picks(inputs, PLACES))?;
        if at.is_empty() {
            return Err(tr_by_id("error.weld_part_places").into());
        }
        if k.arrange != 0 && at.len() != 1 {
            return Err(tr_by_id("error.weld_part_one_place").into());
        }
        let kind = k.kind().ok_or_else(|| tr_by_id("ui.weld_part.unavailable"))?;
        p.insert("kind".into(), json!(kind.id));
        p.insert("at".into(), json!(at));
        return Ok(vec![(PLACE.into(), Value::Object(p))]);
    };
    // The four that make the part go together: each is read by the others.
    let shape = ["size", "typed", "thread_name", "length"];
    if shape.iter().all(|key| p.get(*key) == k.opened.get(*key)) {
        p.retain(|key, _| !shape.contains(&key.as_str()));
    } else if p.contains_key("size") {
        // (a listed size as it is listed: what was typed over it before goes)
        p.insert("typed".into(), json!({}));
    } else {
        // (without a name the part would keep that of the size it had)
        p.entry("thread_name").or_insert_with(|| json!("typed"));
    }
    p.retain(|key, v| shape.contains(&key.as_str()) || k.opened.get(key) != Some(&*v));
    p.insert("component".into(), json!(component));
    Ok(vec![(EDIT.into(), Value::Object(p))])
}

#[cfg(test)]
mod tests {
    use solidcraft_engine::Session;

    use super::*;
    use crate::Services;

    fn panel(app: &SolveApp, id: &str, size: &str) -> (WeldPart, Vec<SelInput>) {
        let Some((Kind::WeldPart(mut k), inputs)) = start(app, PLACE) else { panic!("not the panel") };
        let index = k.lib.iter().position(|kind| kind.id == id).unwrap();
        choose(&app.session.doc, &mut k, index);
        let kind = k.lib[index].clone();
        size_to(&app.session.doc, &mut k, kind.sizes.iter().position(|row| row.size == size).unwrap_or(kind.sizes.len()));
        (*k, inputs)
    }

    fn click(x: f64) -> Sel {
        Sel::Face { body: "Plate".into(), index: 0, point: cad_values::Vec3::new(x, 0.0, 0.0) }
    }

    /// A plate 80 x 40 x 8, its top at z = 0, with a hole of 12 through it at x = 20.
    fn plate(units: &str) -> SolveApp {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 80, "width": 40, "height": 8, "corner": [-40, -20, -8], "operation": "new", "body_name": "Plate"}))
            .unwrap();
        s.execute("solid.cylinder", &json!({"base": [20, 0, -9], "radius": 6, "height": 10, "operation": "cut"})).unwrap();
        s.doc_mut().units = units.into();
        SolveApp::new(s, Services::default())
    }

    fn said(app: &SolveApp, k: &WeldPart, inputs: &[SelInput]) -> Value {
        let mut all = commands(app, k, inputs).unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0).1
    }

    /// A PT stud M8 opens at the listed length nearest 2.5 x 8 = 20. The rows become the parameters; a layout takes one
    /// place, and without a direction picked none is sent.
    #[test]
    fn weld_part_panel_places_a_listed_size_w912() {
        let app = plate("mm");
        let (mut k, mut inputs) = panel(&app, "stud_pt", "M8");
        assert!(commands(&app, &k, &inputs).is_err(), "no place yet");
        inputs[0].items = vec![click(-20.0), click(0.0)];
        let want = json!({"kind": "stud_pt", "size": "M8", "length": 20.0, "layout": "single", "material": "Steel",
            "at": [[-20.0, 0.0, 0.0], [0.0, 0.0, 0.0]]});
        assert_eq!(said(&app, &k, &inputs), want);
        k.arrange = ROW;
        k.pitch[0] = "15 mm".into();
        assert!(commands(&app, &k, &inputs).is_err(), "a row starts from one place");
        inputs[0].items.truncate(1);
        assert_eq!(said(&app, &k, &inputs)["layout"], json!({"row": {"count": 3, "pitch": 15.0}}));
        inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
        assert_eq!(said(&app, &k, &inputs)["layout"], json!({"row": {"count": 3, "pitch": 15.0, "along": [0.0, 1.0, 0.0]}}));
        k.arrange = CIRCLE;
        (k.count[0], k.diameter, k.start) = ("4".into(), "30 mm".into(), String::new());
        assert_eq!(said(&app, &k, &inputs)["layout"], json!({"circle": {"count": 4, "diameter": 30.0, "start_deg": 0.0}}));
        k.count[0] = "2.5".into();
        assert!(commands(&app, &k, &inputs).is_err());
        again(&mut k, &mut inputs);
        assert!(inputs[0].items.is_empty() && !inputs[1].items.is_empty());
    }

    /// Every edge of the hole's rim, clicked twice over, is one place.
    #[test]
    fn weld_part_panel_takes_a_rim_as_one_place_w912() {
        let app = plate("mm");
        let world = crate::open_meshing::session_world(&app.session);
        let body = &world.body("Plate").unwrap().body;
        let top = |i: &usize| crate::dialogs::edge_circle(&app.session, "Plate", *i).is_some_and(|(c, ..)| <[f64; 3]>::from(c)[2].abs() < 1e-6);
        let rim: Vec<usize> = (0..body.edge_count()).filter(top).collect();
        assert!(!rim.is_empty());
        let pick = |i: &usize, y: f64| Sel::Edge { body: "Plate".into(), index: *i, point: cad_values::Vec3::new(20.0, y, 0.0) };
        let items: Vec<Sel> = rim.iter().map(|i| pick(i, 6.0)).chain(rim.iter().map(|i| pick(i, -6.0))).collect();
        assert_eq!(places(&app, &items).unwrap(), [[20.0, 6.0, 0.0]]);
    }

    /// In an inch design a bare 0.25 is 6.35 mm and 0.05 is 1.27 mm, a 1/4-20 thread. A screw's length has its own row, and
    /// `under` is sent only for one welded on its head.
    #[test]
    fn weld_part_panel_types_a_screw_in_inches_w912() {
        let app = plate("in");
        let (mut k, mut inputs) = panel(&app, "screw_weld", "");
        inputs[0].items = vec![click(0.0)];
        let keys: Vec<&str> = k.typed.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["d", "pitch", "head_d", "head_h"]);
        for (row, text) in k.typed.iter_mut().zip(["0.25", "0.05", "0.5", ""]) {
            row.1 = text.into();
        }
        (k.length, k.thread_name) = ("1".into(), " 1/4-20 UNC ".into());
        let p = said(&app, &k, &inputs);
        let near = |v: &Value, want: f64| v.as_f64().is_some_and(|v| (v - want).abs() < 1e-9);
        let typed = &p["typed"];
        assert!(near(&typed["d"], 6.35) && near(&typed["pitch"], 1.27) && near(&typed["head_d"], 12.7) && near(&p["length"], 25.4), "{p}");
        assert!(typed.get("head_h").is_none() && typed.get("under").is_none() && p.get("size").is_none(), "{p}");
        assert_eq!(p["thread_name"], "1/4-20 UNC");
        k.head = 1;
        assert_eq!(said(&app, &k, &inputs)["typed"]["under"], 0.0);
    }

    /// Opened on a placed part the panel shows it, sends nothing that is as it was, and with another size the length too.
    #[test]
    fn weld_part_panel_edits_only_what_changed_w912() {
        let mut app = plate("mm");
        let row = json!({"row": {"count": 2, "pitch": 15.0}});
        let made = json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-25, 0, 0]], "layout": row});
        let component = app.session.execute(PLACE, &made).unwrap()["component"].as_u64().unwrap();
        let open = |app: &SolveApp| {
            let Some((Kind::WeldPart(k), inputs)) = for_component(app, component) else { panic!("not the panel") };
            (*k, inputs)
        };
        let (mut k, inputs) = open(&app);
        assert_eq!((k.arrange, k.count[0].as_str(), k.pitch[0].as_str(), k.row().unwrap().size.as_str()), (ROW, "2", "15 mm", "M8"));
        assert_eq!(said(&app, &k, &inputs), json!({"component": component}));
        k.arrange = 0;
        assert_eq!(said(&app, &k, &inputs), json!({"component": component, "layout": "single"}));
        let m6 = k.kind().unwrap().sizes.iter().position(|row| row.size == "M6").unwrap();
        size_to(&app.session.doc, &mut k, m6);
        k.arrange = ROW;
        let p = said(&app, &k, &inputs);
        assert_eq!((&p["size"], &p["typed"], p.get("layout")), (&json!("M6"), &json!({}), None), "{p}");
        assert!(p["length"].is_number());

        // all typed, from M8: the flange 9 becomes 10, and the part is no M8 any more
        let (mut k, inputs) = open(&app);
        size_to(&app.session.doc, &mut k, usize::MAX);
        k.typed.iter_mut().find(|(key, _)| key == "flange_d").unwrap().1 = "10".into();
        let p = said(&app, &k, &inputs);
        assert_eq!((p["typed"]["d"].as_f64(), p["typed"]["flange_d"].as_f64(), p["length"].as_f64()), (Some(8.0), Some(10.0), Some(20.0)), "{p}");
        assert_eq!(p["thread_name"], "typed");
        app.session.execute(EDIT, &p).unwrap();
        let (k, inputs) = open(&app);
        assert!(k.row().is_none() && k.thread_name.is_empty(), "opened typed");
        assert_eq!(said(&app, &k, &inputs), json!({"component": component}));
        assert!(for_component(&app, 1).is_none(), "no weld-on part");
    }

    /// A row set across the plate opens with that direction and sends nothing; given up, the layout goes without one and the
    /// row stands along the plate's long side, 15 apart from x = -25: at x = -10. The hole's rim is refused as a direction.
    #[test]
    fn weld_part_panel_gives_up_a_saved_direction_w912b() {
        let mut app = plate("mm");
        let row = json!({"row": {"count": 2, "pitch": 15.0, "along": [0, 1, 0]}});
        let made = json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[-25, 0, 0]], "layout": row});
        let component = app.session.execute(PLACE, &made).unwrap()["component"].as_u64().unwrap();
        let Some((Kind::WeldPart(mut k), mut inputs)) = for_component(&app, component) else { panic!("not the panel") };
        assert_eq!(said(&app, &k, &inputs), json!({"component": component}));
        k.longest = true;
        let p = said(&app, &k, &inputs);
        assert_eq!(p, json!({"component": component, "layout": {"row": {"count": 2, "pitch": 15.0}}}));

        let world = crate::open_meshing::session_world(&app.session);
        let body = &world.body("Plate").unwrap().body;
        let rim = (0..body.edge_count()).find(|i| crate::dialogs::edge_circle(&app.session, "Plate", *i).is_some()).unwrap();
        inputs[0].items = vec![Sel::Edge { body: "Plate".into(), index: rim, point: cad_values::Vec3::new(26.0, 0.0, 0.0) }];
        assert!(commands(&app, &k, &inputs).is_err(), "a round edge is no direction");

        app.session.execute(EDIT, &p).unwrap();
        let world = app.session.world_state().unwrap();
        let studs = world.bodies.iter().filter(|b| app.session.doc.model_body_component(b) == component);
        let mut middles: Vec<f64> = studs.map(|b| b.body.exact_bounds().unwrap()).map(|b| (b.min.x + b.max.x) / 2.0).collect();
        middles.sort_by(f64::total_cmp);
        assert!(middles.len() == 2 && (middles[0] + 25.0).abs() < 1e-6 && (middles[1] + 10.0).abs() < 1e-6, "{middles:?}");
    }

    /// Each kind stands under one of the four buttons, and each of its dimensions has a label.
    #[test]
    fn weld_part_panel_knows_every_kind_w912() {
        let app = plate("mm");
        let lib = library(&app);
        assert!(GROUPS.iter().all(|(id, _)| lib.iter().any(|kind| kind.group == *id)));
        for kind in &lib {
            assert!(GROUPS.iter().any(|(id, _)| *id == kind.group), "{}", kind.id);
            assert_eq!(kind.processes.len(), 1, "{}: two processes need a row to choose by", kind.id);
            for key in kind.boxes() {
                assert!(dimension(key).is_some(), "{} {key}", kind.id);
            }
        }
    }
}
