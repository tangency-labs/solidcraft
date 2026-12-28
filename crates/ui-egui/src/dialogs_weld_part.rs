//! Weld-on Parts (`weld.part.place`, `weld.part.edit`): studs, weld nuts, earthing parts and pins, each placed together
//! with its weld. The kinds and sizes come from `weld.part.library`; the commands check the values. A row that means
//! nothing for the kind picked is not there. A new part is found first, in a grid of small drawings ([`Finding`]); a click there
//! folds the grid away and shows the part with its rows.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use serde::Deserialize;
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::physical_material::Family;
use solidcraft_engine::doc::{DEFAULT_MATERIAL, Document, UserMaterial};
use solidcraft_ui_intent::form::{Drawing, Readout, Tile};
use solidcraft_ui_text::{format, tr_by_id, tr_label};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::length_input;
use crate::selection::{AXES, EDGES, FACES, POINTS, SelInput};
use crate::tool_form::{Accessory, Content, Field, Report};

const PLACE: &str = "weld.part.place";
const EDIT: &str = "weld.part.edit";
/// The labels of the two pick boxes.
pub(crate) const PLACES: &str = "ui.weld_part.places";
const DIRECTION: &str = "ui.weld_part.direction";
/// The groups in the order of their buttons: a group's id in the library and its label.
const GROUPS: [(&str, &str); 7] = [
    ("stud", "ui.weld_part.group.stud"),
    ("nut", "ui.weld_part.group.nut"),
    ("screw", "ui.weld_part.group.screw"),
    ("earthing", "ui.weld_part.group.earthing"),
    ("pin", "ui.weld_part.group.pin"),
    ("boss", "ui.weld_part.group.boss"),
    ("plate", "ui.weld_part.group.plate"),
];
/// What Arrange offers, by its index.
const ARRANGE: [&str; 4] = ["ui.weld_part.single", "ui.weld_part.row", "ui.weld_part.grid", "ui.weld_part.circle"];
const ROW: usize = 1;
const GRID: usize = 2;
const CIRCLE: usize = 3;
/// What a stud is chosen by: its shape, a tile each, and in its rows how it is welded and how far its thread goes.
const SHAPES: [&str; 6] = [
    "ui.weld_part.shape.threaded",
    "ui.weld_part.shape.plain",
    "ui.weld_part.shape.inside",
    "ui.weld_part.shape.shear",
    "ui.weld_part.shape.collar",
    "ui.weld_part.shape.coarse",
];
const COARSE: usize = 5;
const WELDINGS: [&str; 3] = ["ui.weld_part.welding.arc", "ui.weld_part.welding.short", "ui.weld_part.welding.tip"];
const THREADS: [&str; 3] = ["ui.weld_part.thread.full", "ui.weld_part.thread.partial", "ui.weld_part.thread.reduced"];
/// Nearly the same stud as FD: not offered, a saved one keeps its name.
const NOT_OFFERED: &str = "stud_md";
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
    /// The metals it comes in, the usual one first.
    #[serde(default)]
    materials: Vec<String>,
    sizes: Vec<Size>,
    /// From the side and from above, drawn when its tile is first in sight: the library is shared, so once for all panels.
    #[serde(skip)]
    views: OnceLock<Vec<Drawing>>,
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

    /// Its name in the user's language.
    fn name(&self) -> String {
        let id = format!("ui.weld_part.kind.{}", self.id);
        match tr_by_id(&id) {
            shown if shown == id => self.label.clone(),
            shown => shown.to_owned(),
        }
    }

    /// Its name with its standard or maker.
    fn shown(&self) -> String {
        if self.standard.is_empty() { self.name() } else { format!("{} ({})", self.name(), self.standard) }
    }

    /// Its place among [`GROUPS`]; past them for a group no button stands for.
    fn group(&self) -> usize {
        GROUPS.iter().position(|(id, _)| *id == self.group).unwrap_or(GROUPS.len())
    }

    /// The size it opens with, an index into its sizes.
    fn usual_size(&self) -> usize {
        self.sizes.iter().position(|row| row.size == "M8").unwrap_or(0)
    }

    /// What its tile shows of its usual size: a stud from the side, any other part from above too, for many differ only there.
    fn views(&self) -> &[Drawing] {
        let views = self.views.get_or_init(|| {
            let size = self.sizes.get(self.usual_size()).map(|row| row.size.as_str());
            crate::weld_part_sketch::views(&self.id, size)
        });
        let shown = if self.group == "stud" { 1 } else { 2 };
        views.get(..shown).unwrap_or_default()
    }

    fn usual_metal(&self) -> &str {
        self.materials.first().map_or(DEFAULT_MATERIAL, String::as_str)
    }

    fn comes_in(&self, metal: &str) -> bool {
        self.materials.iter().any(|name| name == metal)
    }
}

/// The kind a stud's rows (index into [`SHAPES`], [`WELDINGS`] and [`THREADS`]) stand for. A row that says nothing for the
/// others is not read.
fn stud_id(rows: [usize; 3]) -> &'static str {
    match rows {
        [0, 0, 0] => "stud_fd",
        [0, 0, 1] => "stud_pd",
        [0, 0, _] => "stud_rd",
        [0, 1, _] => "stud_ps",
        [0, ..] => "stud_pt",
        [1, 0, _] => "stud_ud",
        [1, 1, _] => "stud_us",
        [1, ..] => "stud_ut",
        [2, 0, _] => "stud_id",
        [2, 1, _] => "stud_is",
        [2, ..] => "stud_it",
        [3, ..] => "stud_sd",
        [4, ..] => "stud_collar",
        [5, 2, _] => "stud_fir_tip",
        _ => "stud_fir",
    }
}

/// The rows of a stud kind, as near `now` as it allows; none for a kind they do not reach.
fn stud_rows(id: &str, now: [usize; 3]) -> Option<[usize; 3]> {
    let welded = |shape| (0..WELDINGS.len()).flat_map(move |welding| (0..THREADS.len()).map(move |thread| [shape, welding, thread]));
    let all = (0..SHAPES.len()).flat_map(welded);
    let kept = |rows: &[usize; 3]| rows.iter().zip(&now).filter(|(a, b)| a == b).count();
    all.filter(|rows| stud_id(*rows) == id).max_by_key(kept)
}

/// One part to be found: a kind, or the stud kinds of one shape, which its rows tell apart.
#[derive(Clone, Debug)]
struct Found {
    /// Index into the library; of a shape the kind that is drawn.
    kind: usize,
    /// Index into [`SHAPES`].
    shape: Option<usize>,
    /// Index into [`GROUPS`].
    group: usize,
    name: String,
    /// Of a shape what the standards of its kinds share.
    standard: String,
    /// All it is found by, in small letters: names, standards, group and sizes.
    words: String,
}

impl Found {
    /// Whether every word of `search` (in small letters) is in it.
    fn has(&self, search: &str) -> bool {
        search.split_whitespace().all(|word| self.words.contains(word))
    }

    /// Whether it is the part the panel has now.
    fn is(&self, k: &WeldPart) -> bool {
        self.kind == k.kind || k.kind().is_some_and(|kind| self.shape.is_some() && shape_of(kind) == self.shape)
    }
}

/// The shape a stud's tile stands for; none for a kind with a tile of its own.
fn shape_of(kind: &PartKind) -> Option<usize> {
    stud_rows(&kind.id, [0; 3]).filter(|_| kind.group == "stud").map(|rows| rows[0])
}

/// The parts of the library, by group: each kind but MD stands behind exactly one.
fn found(lib: &[PartKind]) -> Vec<Found> {
    let mut all: Vec<Found> = Vec::new();
    for (index, kind) in lib.iter().enumerate().filter(|(_, kind)| kind.id != NOT_OFFERED) {
        let (shape, group) = (shape_of(kind), kind.group());
        let name = kind.name();
        let mut words = vec![name.as_str(), &kind.label, &kind.standard, &kind.group];
        words.extend(GROUPS.get(group).map(|(_, label)| tr_by_id(label)));
        words.extend(kind.sizes.iter().map(|row| row.size.as_str()));
        // (DIN929 as well as DIN 929)
        let words = format!("{} {} ", words.join(" "), kind.standard.replace(' ', "")).to_lowercase();
        if let Some(same) = all.iter_mut().find(|one| shape.is_some() && one.shape == shape) {
            let shared = same.standard.split(' ').zip(kind.standard.split(' ')).take_while(|(a, b)| a == b).map(|(a, _)| a);
            same.standard = shared.collect::<Vec<_>>().join(" ");
            same.words += &words;
            continue;
        }
        let label = shape.and_then(|shape| SHAPES.get(shape)).map(|id| tr_by_id(id));
        let words = [label.unwrap_or_default().to_lowercase(), words].join(" ");
        let name = label.map_or_else(|| name.clone(), str::to_owned);
        all.push(Found { kind: index, shape, group, name, standard: kind.standard.clone(), words });
    }
    all.sort_by_key(|one| one.group);
    all
}

/// The first step of a new part: finding it. The rows wait behind it as they are.
#[derive(Clone, Debug)]
struct Finding {
    parts: Arc<Vec<Found>>,
    search: String,
    /// The one of [`GROUPS`] that is shown; none: all of them, as a search begins.
    group: Option<usize>,
    /// The part was chosen before: it can be kept as it is.
    chosen: bool,
}

/// The metals of `kind`, then the design's own. One another kind comes in is no metal of the design's own.
fn metals(doc: &Document, lib: &[PartKind], kind: &PartKind) -> Vec<String> {
    let metal =
        |m: &UserMaterial| !m.physical_card.as_ref().is_some_and(|card| matches!(card.card().family, Family::Wood | Family::Polymer | Family::Glass));
    let own = doc.user_materials.iter().filter(|m| metal(m) && !listed_metal(lib, &m.name)).map(|m| m.name.clone());
    kind.materials.iter().cloned().chain(own).collect()
}

/// Whether some kind of the library comes in `name`.
fn listed_metal(lib: &[PartKind], name: &str) -> bool {
    lib.iter().flat_map(|kind| &kind.materials).any(|m| m.eq_ignore_ascii_case(name))
}

/// `text` as the name of a metal nobody has listed. None for a material that is known: one the row lists is picked there, and
/// any other, such as Oak, is no option.
fn new_metal(doc: &Document, lib: &[PartKind], text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && doc.material_name(text).is_none() && !listed_metal(lib, text)).then(|| text.to_owned())
}

/// The metal a part of `kind` opens with: `wanted` (a name, and for a typed one the metal it is like) where the kind comes in
/// it, else its usual one.
fn metal_for(doc: &Document, lib: &[PartKind], kind: &PartKind, wanted: &(String, String)) -> String {
    let (name, like) = wanted;
    let typed = kind.comes_in(like) && new_metal(doc, lib, name).is_some();
    if typed || metals(doc, lib, kind).contains(name) { name.clone() } else { kind.usual_metal().to_owned() }
}

/// Puts `name` into the parameters `p`, and for a metal the design does not know the listed one it is like.
fn put_metal(p: &mut Map<String, Value>, doc: &Document, kind: &PartKind, name: &str, like: &str) {
    p.insert("material".into(), json!(name));
    if !kind.comes_in(name) && doc.material_name(name).is_none() {
        p.insert("material_like".into(), json!(if kind.comes_in(like) { like } else { kind.usual_metal() }));
    }
}

/// The Material row: the metals of `names` or a new one typed. The metal picked and, for a typed one, the metal it was typed
/// over; none while it stays `now`, also where the name of something that is no option was typed.
fn metal_row(app: &SolveApp, host: &mut impl ToolBody, lib: &[PartKind], names: &[String], now: &str) -> (bool, Option<(String, Option<String>)>) {
    let shown: Vec<&str> = names.iter().map(String::as_str).collect();
    let was = names.iter().position(|name| name == now).unwrap_or(names.len());
    let (mut at, mut text) = (was, now.to_owned());
    let help = tr_by_id("ui.weld_part.typed_tip");
    let enter = render(host, [Field::typed_choice("weld_part_material", "Material", &mut at, &shown, &mut text, false).with_help(help)]);
    let picked = match names.get(at) {
        Some(name) => (at != was).then(|| (name.clone(), None)),
        None if text == now => None,
        None => new_metal(&app.session.doc, lib, &text).map(|name| (name, Some(now.to_owned()))),
    };
    (enter, picked)
}

/// One component placed in the design, at one place or more.
#[derive(Clone, Debug)]
struct Placed {
    component: u64,
    name: String,
    /// Index into the library.
    kind: usize,
    size: String,
    length: Option<f64>,
    /// Its placements: id and name.
    at: Vec<(u64, String)>,
    material: String,
    no_symbol: bool,
}

impl Placed {
    /// Those of `picked` that are placements of this part.
    fn among(&self, picked: &[u64]) -> Vec<u64> {
        self.at.iter().map(|(id, _)| *id).filter(|id| picked.contains(id)).collect()
    }
}

/// The weld-on parts of the design.
fn placed(app: &SolveApp, lib: &[PartKind]) -> Vec<Placed> {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    let owners = doc.model_body_components(&state);
    let found = doc.weld_parts.iter().filter_map(|(component, record)| {
        let part = doc.parts.get(component)?;
        let own = state.bodies.iter().zip(&owners).find(|(_, owner)| *owner == component);
        let weld = record.weld.and_then(|id| doc.welds.iter().find(|w| w.id == id));
        Some(Placed {
            component: *component,
            name: doc.components.iter().find(|c| c.id == *component)?.name.clone(),
            kind: lib.iter().position(|kind| kind.id == part.family)?,
            size: part.size.clone(),
            length: part.length.or_else(|| record.typed.get("len").copied()),
            at: doc.occurrences.iter().filter(|o| o.component == *component).map(|o| (o.id, o.name.clone())).collect(),
            material: own.and_then(|(body, _)| doc.materials.get(&body.name)).map_or_else(|| DEFAULT_MATERIAL.to_owned(), String::clone),
            no_symbol: weld.is_some_and(|w| w.symbol_deleted),
        })
    });
    found.collect()
}

/// A value of several parts: `shared` by them all, else none, and what stands in its row now.
#[derive(Clone, Debug)]
struct Common<T> {
    shared: Option<T>,
    now: Option<T>,
}

impl<T: Clone + PartialEq> Common<T> {
    fn of(mut values: impl Iterator<Item = T>) -> Self {
        let shared = values.next().filter(|first| values.all(|v| v == *first));
        Self { now: shared.clone(), shared }
    }

    /// What the parts are to have instead; none where the row was left as it was.
    fn changed(&self) -> Option<&T> {
        self.now.as_ref().filter(|_| self.now != self.shared)
    }
}

/// Several parts of the list changed together.
#[derive(Clone, Debug)]
struct Several {
    /// Indices into the library, each kind once.
    kinds: Vec<usize>,
    size: Common<String>,
    /// Typed dimensions in place of a listed size, brought along from one part.
    custom: Option<SizeRows>,
    /// As text, empty where a part has none.
    length: Common<String>,
    material: Common<String>,
    /// For a typed metal, the one it is like.
    like: String,
    no_symbol: Common<bool>,
}

/// A size as its rows have it.
#[derive(Clone, Debug)]
struct SizeRows {
    /// The kind it is a size of, an index into the library.
    kind: usize,
    /// None: the typed dimensions.
    listed: Option<String>,
    typed: Vec<(String, String)>,
    thread_name: String,
    head: usize,
}

/// The rows from Arrange on.
#[derive(Clone, Debug, PartialEq)]
struct LayoutRows {
    arrange: usize,
    count: [String; 2],
    pitch: [String; 2],
    diameter: String,
    start: String,
    along: Option<[f64; 3]>,
    longest: bool,
    direction: Vec<Sel>,
}

/// What was changed in the panel and not confirmed yet: it goes along when other parts are taken from the list.
#[derive(Clone, Debug, Default)]
struct Changes {
    size: Option<SizeRows>,
    /// The side a listed screw is welded on, as `WeldPart::head`.
    head: Option<usize>,
    length: Option<String>,
    /// The metal, and for a typed one the metal it is like.
    metal: Option<(String, String)>,
    no_symbol: Option<bool>,
    layout: Option<LayoutRows>,
}

impl Changes {
    fn none(&self) -> bool {
        self.size.is_none()
            && self.head.is_none()
            && self.length.is_none()
            && self.metal.is_none()
            && self.no_symbol.is_none()
            && self.layout.is_none()
    }
}

/// The panel's state.
#[derive(Clone, Debug)]
pub struct WeldPart {
    /// The library, read once.
    lib: Arc<Vec<PartKind>>,
    /// The part is still to be found; none once its rows are shown, and for a part that stands already.
    finding: Option<Finding>,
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
    /// The metal asked for last, here or in an earlier panel, and for a typed one the metal it is like: a kind that does not
    /// come in it opens with its own, and the next one that does has it again.
    wanted: (String, String),
    /// It was picked in this panel, so OK remembers it.
    metal_picked: bool,
    /// A stud's rows, also those its kind does not read.
    stud: [usize; 3],
    /// Built without its weld symbol.
    no_symbol: bool,
    /// Several parts of the list are changed together; [`Self::editing`] is the first of them.
    several: Option<Several>,
    /// The placements the change is for, by id; none while a new part is placed.
    picked: Vec<u64>,
    /// They are all of their part's: else they become a part of their own.
    whole: bool,
    /// They are lit in the view as long as the panel is open.
    lit: Vec<Sel>,
    /// Changes that mean nothing for the parts picked now, such as a size of another kind: they wait for a part they fit.
    kept: Changes,
    /// The new part that was being set up when parts were taken from the list: it is there again once none is.
    draft: Option<Box<(WeldPart, Vec<SelInput>)>>,
    /// The parts of the design, read again when it changes.
    placed: Option<(Arc<Document>, Arc<Vec<Placed>>)>,
    /// The part under the pointer, before the click.
    pub(crate) hover: crate::weld_part_hover::Hover,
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

/// The library, read once without changing anything: it is the same in every design.
fn library(app: &SolveApp) -> Arc<Vec<PartKind>> {
    static READ: OnceLock<Arc<Vec<PartKind>>> = OnceLock::new();
    if let Some(lib) = READ.get() {
        return Arc::clone(lib);
    }
    let reply = app.session.scratch().execute("weld.part.library", &json!({})).ok();
    let kinds: Vec<PartKind> = reply.and_then(|mut v| serde_json::from_value(v.get_mut("kinds")?.take()).ok()).unwrap_or_default();
    if kinds.is_empty() { Arc::default() } else { Arc::clone(READ.get_or_init(|| Arc::new(kinds))) }
}

/// The panel with nothing chosen yet: the first kind, one part at each place.
fn fresh(app: &SolveApp, lib: Arc<Vec<PartKind>>) -> WeldPart {
    let doc = &app.session.doc;
    let mut k = WeldPart {
        lib,
        finding: None,
        kind: 0,
        // (none yet: `choose` keeps the size there was, and takes the usual one where there was none)
        size: usize::MAX,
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
        material: String::new(),
        wanted: (app.preferences.weld_part_material.clone(), app.preferences.weld_part_material_like.clone()),
        metal_picked: false,
        stud: [0; 3],
        no_symbol: app.preferences.weld_part_no_symbol,
        several: None,
        picked: Vec::new(),
        whole: true,
        lit: Vec::new(),
        kept: Changes::default(),
        draft: None,
        placed: None,
        hover: Default::default(),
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
        let mut k = fresh(app, library(app));
        find(&mut k, false);
        (Kind::WeldPart(Box::new(k)), vec![places, direction_input()])
    })
}

/// Edit: the panel of a weld-on part of the design, all rows as it is now. `None` for any other component.
pub fn for_component(app: &SolveApp, component: u64) -> Option<(Kind, Vec<SelInput>)> {
    app.session.doc.parts.get(&component)?;
    let (k, inputs) = open(app, library(app), component, None)?;
    Some((Kind::WeldPart(Box::new(k)), inputs))
}

/// The panel of the part `component`, for its placements `picked` alone where they are given.
fn open(app: &SolveApp, lib: Arc<Vec<PartKind>>, component: u64, picked: Option<&[u64]>) -> Option<(WeldPart, Vec<SelInput>)> {
    let doc = &app.session.doc;
    let part = doc.parts.get(&component)?;
    let mut k = fresh(app, Arc::clone(&lib));
    let index = lib.iter().position(|kind| kind.id == part.family)?;
    let kind = lib.get(index)?;
    let record = doc.weld_parts.get(&component);
    let typed = record.map(|r| r.typed.clone()).unwrap_or_default();
    choose(doc, &mut k, index);

    let listed = kind.sizes.iter().position(|row| row.size == part.size);
    // (which side of a listed screw is welded is no dimension typed over it)
    let as_listed = typed.iter().all(|(key, v)| key == "under" && *v == 0.0);
    if let Some(row) = listed.filter(|_| as_listed) {
        size_to(doc, &mut k, row);
    } else {
        let mut dims = listed.and_then(|row| kind.sizes.get(row)).map(|row| row.dims.clone()).unwrap_or_default();
        dims.extend(typed.iter().map(|(key, v)| (key.clone(), *v)));
        k.size = kind.sizes.len();
        k.typed = boxes(doc, kind, &dims);
        k.thread_name = if part.size == "typed" { String::new() } else { part.size.clone() };
    }
    k.head = usize::from(typed.get("under") == Some(&0.0));
    if let Some(mm) = part.length.or_else(|| typed.get("len").copied()) {
        length_to(doc, &mut k, mm);
    }
    let now = placed(app, &lib).into_iter().find(|p| p.component == component)?;
    k.material.clone_from(&now.material);
    k.no_symbol = now.no_symbol;

    k.editing = Some(component);
    k.put_at = record.map_or(now.at.len(), |r| r.at.len());
    k.picked = picked.map_or_else(|| now.at.iter().map(|(id, _)| *id).collect(), |picked| now.among(picked));
    k.whole = k.picked.len() == now.at.len();
    k.lit = lit(doc, &k.picked);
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
    Some((k, inputs))
}

/// The placements `picked` as the view lights them.
fn lit(doc: &Document, picked: &[u64]) -> Vec<Sel> {
    let own = doc.occurrences.iter().filter(|o| picked.contains(&o.id));
    own.map(|o| Sel::Occurrence { path: [doc.first_path(o.parent), vec![o.id]].concat() }).collect()
}

/// The panel of the placements `picked` of the list: of one part, or what several share, and only what is changed reaches
/// them.
fn open_picked(app: &SolveApp, lib: &Arc<Vec<PartKind>>, picked: &[u64]) -> Option<(WeldPart, Vec<SelInput>)> {
    let doc = &app.session.doc;
    let parts: Vec<Placed> = placed(app, lib).into_iter().filter(|p| !p.among(picked).is_empty()).collect();
    let (mut k, inputs) = open(app, Arc::clone(lib), parts.first()?.component, Some(picked))?;
    if parts.len() == 1 {
        return Some((k, inputs));
    }
    let mut kinds: Vec<usize> = parts.iter().map(|p| p.kind).collect();
    kinds.sort_unstable();
    kinds.dedup();
    k.several = Some(Several {
        kinds,
        size: Common::of(parts.iter().map(|p| p.size.clone())),
        custom: None,
        length: Common::of(parts.iter().map(|p| p.length.map(|mm| length_input::model(doc, mm)).unwrap_or_default())),
        material: Common::of(parts.iter().map(|p| p.material.clone())),
        like: String::new(),
        no_symbol: Common::of(parts.iter().map(|p| p.no_symbol)),
    });
    (k.picked, k.lit) = (picked.to_vec(), lit(doc, picked));
    Some((k, Vec::new()))
}

/// The rows from Arrange on, as they are.
fn layout_rows(k: &WeldPart, inputs: &[SelInput]) -> LayoutRows {
    LayoutRows {
        arrange: k.arrange,
        count: k.count.clone(),
        pitch: k.pitch.clone(),
        diameter: k.diameter.clone(),
        start: k.start.clone(),
        along: k.along,
        longest: k.longest,
        direction: picks(inputs, DIRECTION).to_vec(),
    }
}

/// What the user changed in the panel of parts that stand already, with what still waits for a part it fits.
fn changes(app: &SolveApp, k: &WeldPart, inputs: &[SelInput]) -> Changes {
    let mut c = k.kept.clone();
    if let Some(s) = &k.several {
        let listed = s.size.changed().zip(s.kinds.first()).map(|(size, kind)| SizeRows {
            kind: *kind,
            listed: Some(size.clone()),
            typed: Vec::new(),
            thread_name: String::new(),
            head: 0,
        });
        c.size = s.custom.clone().or(listed).or(c.size);
        c.length = s.length.changed().cloned().or(c.length);
        c.metal = s.material.changed().map(|name| (name.clone(), s.like.clone())).or(c.metal);
        c.no_symbol = s.no_symbol.changed().copied().or(c.no_symbol);
        return c;
    }
    let Some((was, _)) = k.editing.and_then(|component| open(app, Arc::clone(&k.lib), component, Some(&k.picked))) else { return c };
    let typed = |k: &WeldPart| k.row().is_none().then(|| (k.typed.clone(), k.thread_name.clone(), k.head));
    let resized = k.size != was.size || typed(k) != typed(&was);
    if resized {
        c.size = Some(SizeRows {
            kind: k.kind,
            listed: k.size_name().map(str::to_owned),
            typed: k.typed.clone(),
            thread_name: k.thread_name.clone(),
            head: k.head,
        });
    }
    if k.row().is_some() && k.on_its_head() != was.on_its_head() {
        c.head = Some(k.head);
    }
    // (the length a new size came with is no change of its own)
    let usual = k.row().and_then(|row| row.default_length.or_else(|| row.lengths.first().copied())).filter(|_| resized);
    if k.length != was.length && usual.is_none_or(|mm| k.length != length_input::model(&app.session.doc, mm)) {
        c.length = Some(k.length.clone());
    }
    if k.material != was.material {
        c.metal = Some((k.material.clone(), k.wanted.1.clone()));
    }
    if k.no_symbol != was.no_symbol {
        c.no_symbol = Some(k.no_symbol);
    }
    let rows = layout_rows(k, inputs);
    if k.can_arrange() && rows != layout_rows(&was, &[]) {
        c.layout = Some(rows);
    }
    c
}

/// Puts the changes `c` into the rows of the parts picked now; what means nothing for them stays in `k.kept`.
fn carry(app: &SolveApp, k: &mut WeldPart, inputs: &mut [SelInput], c: Changes) {
    let doc = &app.session.doc;
    let lib = Arc::clone(&k.lib);
    let takes = |kind: &PartKind, (name, like): &(String, String)| metal_for(doc, &lib, kind, &(name.clone(), like.clone())) == *name;
    let Changes { size, head, length, metal, no_symbol, layout } = c;
    if k.editing.is_none() {
        k.kept = Changes { size, head, length, metal, no_symbol, layout };
        return;
    }
    if let Some(s) = k.several.as_mut() {
        let kinds: Vec<&PartKind> = s.kinds.iter().filter_map(|i| lib.get(*i)).collect();
        match size {
            Some(rows) if s.kinds == [rows.kind] => match rows.listed {
                Some(size) => s.size.now = Some(size),
                None => s.custom = Some(rows),
            },
            other => k.kept.size = other,
        }
        match length {
            Some(length) if kinds.iter().all(|kind| kind.long()) => s.length.now = Some(length),
            other => k.kept.length = other,
        }
        match metal {
            Some(metal) if kinds.iter().all(|kind| takes(kind, &metal)) => (s.material.now, s.like) = (Some(metal.0), metal.1),
            other => k.kept.metal = other,
        }
        s.no_symbol.now = no_symbol.or(s.no_symbol.now);
        (k.kept.head, k.kept.layout) = (head, layout);
        return;
    }
    let Some(kind) = lib.get(k.kind) else { return };
    match size {
        Some(rows) if rows.kind == k.kind => {
            let had = k.length_mm(app);
            let listed = rows.listed.as_ref().and_then(|size| kind.sizes.iter().position(|row| row.size == *size));
            size_to(doc, k, listed.unwrap_or(kind.sizes.len()));
            if listed.is_none() {
                (k.typed, k.thread_name, k.head) = (rows.typed, rows.thread_name, rows.head);
            }
            // The length it had, where the new size comes in it.
            if let Some(had) = had.filter(|had| k.lengths().iter().any(|l| (l - had).abs() < 1e-9)) {
                length_to(doc, k, had);
            }
        }
        other => k.kept.size = other,
    }
    if kind.what == "screw" {
        k.head = head.unwrap_or(k.head);
    } else {
        k.kept.head = head;
    }
    match length {
        Some(length) if kind.long() => {
            k.listed_length = k.lengths().len();
            match mm(app, "", &length) {
                Ok(mm) => length_to(doc, k, mm),
                Err(_) => k.length = length,
            }
        }
        other => k.kept.length = other,
    }
    match metal {
        Some(metal) if takes(kind, &metal) => {
            k.material.clone_from(&metal.0);
            k.wanted = metal;
        }
        other => k.kept.metal = other,
    }
    k.no_symbol = no_symbol.unwrap_or(k.no_symbol);
    match layout {
        Some(rows) if k.can_arrange() => {
            (k.arrange, k.count, k.pitch) = (rows.arrange, rows.count, rows.pitch);
            (k.diameter, k.start, k.along, k.longest) = (rows.diameter, rows.start, rows.along, rows.longest);
            if let Some(direction) = inputs.iter_mut().find(|input| input.label == DIRECTION) {
                direction.items = rows.direction;
            }
        }
        other => k.kept.layout = other,
    }
}

/// OK went through: the metal the user picked for a new part and its weld symbol are those of the next new one, after a
/// restart too. A part that was changed is no new one.
pub(crate) fn remember(app: &mut SolveApp, k: &WeldPart) {
    if k.editing.is_some() {
        return;
    }
    app.preferences.weld_part_no_symbol = k.no_symbol;
    if k.metal_picked {
        (app.preferences.weld_part_material, app.preferences.weld_part_material_like) = k.wanted.clone();
    }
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
        self.editing.is_none() || (self.put_at <= 1 && self.whole)
    }

    /// What the view lights while the panel is open.
    pub(crate) fn lit(&self) -> &[Sel] {
        &self.lit
    }

    pub(crate) fn kind_id(&self) -> &str {
        self.kind().map_or("", |kind| &kind.id)
    }

    /// The listed size; none where every dimension is typed.
    pub(crate) fn size_name(&self) -> Option<&str> {
        self.row().map(|row| row.size.as_str())
    }

    /// The typed dimensions that read, by key, mm; for a listed size only the side a screw is welded on.
    pub(crate) fn typed_mm(&self, app: &SolveApp) -> BTreeMap<String, f64> {
        let typed = self.row().is_none().then_some(&self.typed);
        let read = typed.into_iter().flatten().filter_map(|(key, text)| Some((key.clone(), mm(app, key, text).ok()?)));
        read.chain(self.on_its_head().then(|| ("under".to_owned(), 0.0))).collect()
    }

    /// The name of a typed thread.
    pub(crate) fn typed_thread(&self) -> Option<&str> {
        Some(self.thread_name.trim()).filter(|name| self.row().is_none() && !name.is_empty())
    }

    /// A weld screw welded on its head.
    fn on_its_head(&self) -> bool {
        self.head == 1 && self.kind().is_some_and(|kind| kind.what == "screw")
    }

    /// Its length, mm, where it has one and it reads.
    pub(crate) fn length_mm(&self, app: &SolveApp) -> Option<f64> {
        self.kind().filter(|kind| kind.long())?;
        self.lengths().get(self.listed_length).copied().or_else(|| mm(app, "", &self.length).ok())
    }

    /// The layout as the commands take it, where its rows read.
    pub(crate) fn layout_json(&self, app: &SolveApp, inputs: &[SelInput]) -> Option<Value> {
        layout(app, self, inputs).ok()
    }
}

/// Opens the grid of parts at the group of the one there is now.
fn find(k: &mut WeldPart, chosen: bool) {
    let group = k.kind().map(PartKind::group);
    k.finding = Some(Finding { parts: Arc::new(found(&k.lib)), search: String::new(), group, chosen });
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
    size_to(doc, k, named(&was).unwrap_or_else(|| kind.usual_size()));
    k.stud = stud_rows(&kind.id, k.stud).unwrap_or(k.stud);
    k.material = metal_for(doc, &lib, kind, &k.wanted);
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

/// The label of a dimension, by its key in the library: the string of that key. A key without one shows as it is.
fn dimension_name(key: &str) -> String {
    if key == "len" {
        return tr_by_id("Length").to_owned();
    }
    let id = format!("ui.weld_part.dim.{key}");
    match tr_by_id(&id) {
        shown if shown == id => key.replace('_', " "),
        shown => shown.to_owned(),
    }
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, inputs: &mut Vec<SelInput>) -> bool {
    let lib = Arc::clone(&k.lib);
    if lib.is_empty() {
        host.hide_picks(&[DIRECTION]);
        return render(host, [Field::hint("weld_part_unavailable", tr_by_id("ui.weld_part.unavailable"))]);
    }
    let enter = if k.several.is_some() { several_rows(app, host, k, &lib) } else { part_rows(app, host, k, inputs, &lib) };
    if !k.whole && k.several.is_none() {
        render(host, [Field::hint("weld_part_own", tr_by_id("ui.weld_part.own"))]);
    }
    if !k.kept.none() {
        render(host, [Field::hint("weld_part_kept", tr_by_id("ui.weld_part.kept"))]);
    }
    list_rows(app, host, k, inputs);
    enter
}

/// The rows of a new part once it is found, or of one that stands already.
fn part_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, inputs: &[SelInput], lib: &[PartKind]) -> bool {
    let doc = &app.session.doc;
    if k.finding.is_some() {
        host.hide_picks(&[DIRECTION]);
        find_rows(app, host, k, lib);
        return false;
    }
    let Some(kind) = lib.get(k.kind) else { return false };
    header(host, k, kind);
    let drawn = crate::weld_part_sketch::asked(app, k);
    crate::weld_part_sketch::show(app, host, &drawn);
    thread_row(app, host, k, lib);
    let Some(kind) = lib.get(k.kind) else { return false };
    let mut enter = size_rows(app, host, k, kind);
    let (entered, picked) = metal_row(app, host, lib, &metals(doc, lib, kind), &k.material);
    enter |= entered;
    if let Some((name, over)) = picked {
        let like = match over {
            Some(over) if kind.comes_in(&over) => over,
            Some(_) if kind.comes_in(&k.wanted.1) => k.wanted.1.clone(),
            Some(_) => kind.usual_metal().to_owned(),
            // (typed for an earlier part, and the design's own by now)
            None if name == k.wanted.0 => k.wanted.1.clone(),
            None => String::new(),
        };
        k.material.clone_from(&name);
        (k.wanted, k.metal_picked) = ((name, like), true);
    }
    if k.can_arrange() {
        enter |= arrange_rows(host, k, inputs);
    }
    welding_row(app, host, k, lib);
    let Some(kind) = lib.get(k.kind) else { return enter };
    render(host, [Field::toggle("weld_part_no_symbol", "ui.weld_part.no_symbol", &mut k.no_symbol)]);
    let lines: Vec<Report> = told(app, k, kind).into_iter().enumerate().map(|(i, text)| Report::line(&format!("weld_part_line_{i}"), text)).collect();
    render(host, [Field::content("weld_part_told", Content::Report(&lines))]);
    // (the sketch and the name stand above the rows that change them)
    if crate::weld_part_sketch::asked(app, k) != drawn {
        host.request_repaint();
    }
    enter
}

/// The rows of several parts: each shows what they share, or that they differ.
fn several_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, lib: &[PartKind]) -> bool {
    let doc = &app.session.doc;
    let Some(s) = k.several.as_mut() else { return false };
    let differs = tr_by_id("ui.weld.several.differs");
    let kinds: Vec<&PartKind> = s.kinds.iter().filter_map(|i| lib.get(*i)).collect();
    let one = if let [kind] = kinds.as_slice() { Some(*kind) } else { None };
    let named = one.map_or_else(|| differs.to_owned(), PartKind::shown);
    render(host, [Field::value("weld_part_kind", "ui.weld_part.kind", &named)]);
    let mut enter = false;

    if let Some(kind) = one.filter(|kind| !kind.sizes.is_empty()) {
        let mut names: Vec<&str> = kind.sizes.iter().map(|row| row.size.as_str()).collect();
        // (the parts differ, or share a size that was typed)
        let other = s.size.shared.as_deref().filter(|size| !names.contains(size));
        let typed = s.custom.is_some() || other.is_some();
        let head = if typed { Some("ui.weld_part.typed") } else { s.size.shared.is_none().then_some(differs) };
        let listed = names.len();
        names.extend(head);
        let now = s.size.now.as_deref().filter(|_| s.custom.is_none());
        let was = now.and_then(|size| kind.sizes.iter().position(|row| row.size == size)).unwrap_or(listed);
        let mut at = was;
        enter |= render(host, [Field::choice("weld_part_size", "Size", &mut at, &names)]);
        if at != was {
            s.size.now = kind.sizes.get(at).map_or_else(|| s.size.shared.clone(), |row| Some(row.size.clone()));
            s.custom = None;
        }
    }

    if !kinds.is_empty() && kinds.iter().all(|kind| kind.long()) {
        let row = one.filter(|_| s.custom.is_none()).and_then(|kind| kind.sizes.iter().find(|row| Some(&row.size) == s.size.now.as_ref()));
        let lengths: Vec<String> = row.map(|row| row.lengths.iter().map(|mm| length_input::model(doc, *mm)).collect()).unwrap_or_default();
        let before = s.length.now.clone().unwrap_or_default();
        let mut text = before.clone();
        if lengths.is_empty() {
            let hint = if s.length.now.is_none() { differs } else { "" };
            enter |= render(host, [Field::expr("weld_part_length", "Length", &mut text, hint)]);
        } else {
            let names: Vec<&str> = lengths.iter().map(String::as_str).collect();
            let mut at = lengths.iter().position(|length| *length == before).unwrap_or(lengths.len());
            if s.length.now.is_none() {
                text = differs.to_owned();
            }
            let help = tr_by_id("ui.weld_part.typed_tip");
            enter |= render(host, [Field::typed_choice("weld_part_length", "Length", &mut at, &names, &mut text, true).with_help(help)]);
            if let Some(length) = lengths.get(at) {
                text.clone_from(length);
            } else if text == differs {
                text.clear();
            }
        }
        if text != before {
            // (emptied again: as the parts have it)
            s.length.now = if text.trim().is_empty() { s.length.shared.clone() } else { Some(text) };
        }
    }

    let mut names = kinds.first().map(|kind| metals(doc, lib, kind)).unwrap_or_default();
    names.retain(|name| kinds.iter().all(|kind| metals(doc, lib, kind).contains(name)));
    let now = s.material.now.clone().unwrap_or_else(|| differs.to_owned());
    let (entered, picked) = metal_row(app, host, lib, &names, &now);
    enter |= entered;
    if let Some((name, over)) = picked {
        s.like = over.unwrap_or_default();
        s.material.now = Some(name);
    }

    let was = s.no_symbol.now.unwrap_or(false);
    let mut off = was;
    render(host, [Field::toggle("weld_part_no_symbol", "ui.weld_part.no_symbol", &mut off)]);
    if off != was {
        s.no_symbol.now = Some(off);
    }
    if s.size.shared.is_none() || s.length.shared.is_none() || s.material.shared.is_none() || s.no_symbol.shared.is_none() {
        render(host, [Field::hint("weld_part_differs", tr_by_id("ui.weld_part.several_hint"))]);
    }
    enter
}

/// The parts placed in the design: a click on a row takes them into the panel, or out of it again ([`taken`], [`pick`]).
fn list_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, inputs: &mut Vec<SelInput>) {
    let doc = Arc::clone(&app.session.doc);
    let parts = match &k.placed {
        Some((read, parts)) if Arc::ptr_eq(read, &doc) => Arc::clone(parts),
        _ => {
            let parts = Arc::new(placed(app, &k.lib));
            k.placed = Some((Arc::clone(&doc), Arc::clone(&parts)));
            parts
        }
    };
    let every: Vec<u64> = parts.iter().flat_map(|p| p.at.iter().map(|(id, _)| *id)).collect();
    if every.is_empty() || !host.expanded("weld_part_placed", &format("ui.weld_part.placed_count", &[("count", &every.len().to_string())]), true) {
        return;
    }
    // A part with several places that is in the panel shows them, to take one or some of them.
    let mut shown: Vec<(&Placed, Option<u64>)> = Vec::new();
    let mut rows = Vec::new();
    let row = |key: String, name: &str, value: String, secondary: String, selected: bool| Readout {
        key,
        name: name.to_owned(),
        copy_text: value.clone(),
        value,
        secondary: Some(secondary),
        selected: Some(selected),
        copy: false,
    };
    for p in parts.iter().filter(|p| !p.at.is_empty()) {
        let size = if p.size == "typed" { tr_by_id("ui.weld_part.typed") } else { p.size.as_str() };
        let value = [Some(size.to_owned()), p.length.map(|mm| length_input::shown(&doc, mm))].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let taken = !p.among(&k.picked).is_empty();
        let secondary = format!("{} x, {}", p.at.len(), tr_label(&p.material));
        shown.push((p, None));
        rows.push(row(format!("weld_part_{}", p.component), &p.name, value, secondary, taken));
        for (id, name) in p.at.iter().filter(|_| taken && p.at.len() > 1) {
            shown.push((p, Some(*id)));
            rows.push(row(format!("weld_part_place_{id}"), &format!("    {name}"), String::new(), String::new(), k.picked.contains(id)));
        }
    }
    let (mut chosen, mut hovered, mut all) = (None, None, false);
    let list = Accessory::Readouts {
        namespace: "weld_part",
        secondary_label: Some(tr_by_id("ui.weld_part.placed_at")),
        rows,
        chosen: &mut chosen,
        hovered: &mut hovered,
    };
    render(
        host,
        [
            Field::accessory("weld_part_list", list),
            Field::action("weld_part_all", tr_by_id("ui.weld_part.placed_all"), k.picked.len() < every.len(), &mut all),
        ],
    );
    let picked = match chosen.and_then(|i| shown.get(i)) {
        _ if all => every,
        Some((part, place)) => taken(&k.picked, part, *place),
        None => return,
    };
    pick(app, k, inputs, &picked);
    host.request_repaint();
}

/// The placements picked after a click on the row of `part`, or on that of its placement `place`. The part's row takes all of
/// them, or none if all were; a placement's row takes that one alone out of all, else it goes in or out.
fn taken(picked: &[u64], part: &Placed, place: Option<u64>) -> Vec<u64> {
    let own = part.among(picked);
    let whole = own.len() == part.at.len();
    let mut now: Vec<u64> = picked.iter().copied().filter(|id| !own.contains(id)).collect();
    match place {
        Some(place) if whole => now.push(place),
        Some(place) if own.contains(&place) => now.extend(own.into_iter().filter(|id| *id != place)),
        Some(place) => now.extend(own.into_iter().chain([place])),
        None if whole => {}
        None => now.extend(part.at.iter().map(|(id, _)| *id)),
    }
    now
}

/// Takes the placements `picked` into the panel, with what was changed and not confirmed yet; none: the new part again that
/// was being set up before.
fn pick(app: &SolveApp, k: &mut WeldPart, inputs: &mut Vec<SelInput>, picked: &[u64]) {
    let changed = changes(app, k, inputs);
    let draft = k.draft.take().or_else(|| k.editing.is_none().then(|| Box::new((k.clone(), inputs.clone()))));
    let opened = if picked.is_empty() {
        draft.map(|draft| *draft).or_else(|| match start(app, PLACE)? {
            (Kind::WeldPart(new), inputs) => Some((*new, inputs)),
            _ => None,
        })
    } else {
        open_picked(app, &k.lib, picked).map(|(mut next, inputs)| {
            next.draft = draft;
            (next, inputs)
        })
    };
    let Some((next, picks)) = opened else { return };
    (*k, *inputs) = (next, picks);
    carry(app, k, inputs, changed);
}

/// Finding the part: a search over all groups, the groups with their numbers, and a tile for each part.
fn find_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, lib: &[PartKind]) {
    let Some(mut f) = k.finding.take() else { return };
    let was = f.search.clone();
    let search = Content::Filter { label: "Search", query: &mut f.search, placeholder: "ui.weld_part.search_hint" };
    render(host, [Field::content("weld_part_search", search)]);
    let words = f.search.to_lowercase();
    if f.search != was {
        // (a search goes over all groups; one of them can be picked after it)
        f.group = if words.trim().is_empty() { k.kind().map(PartKind::group) } else { None };
    }

    let hits: Vec<&Found> = f.parts.iter().filter(|part| part.has(&words)).collect();
    let mut at = Vec::new();
    let mut buttons = Vec::new();
    for (group, (id, label)) in GROUPS.iter().enumerate().filter(|(group, _)| f.parts.iter().any(|part| part.group == *group)) {
        let count = hits.iter().filter(|part| part.group == group).count();
        at.push(group);
        buttons.push((*id, format!("{} {count}", tr_by_id(label))));
    }
    let mut picked = None;
    let selected = at.iter().position(|group| Some(*group) == f.group);
    render(host, [Field::accessory("weld_part_group", Accessory::Buttons { buttons, selected, chosen: &mut picked })]);
    if let Some(group) = picked.and_then(|i| at.get(i)) {
        f.group = Some(*group);
    }

    let of_group = hits.into_iter().filter(|part| f.group.is_none_or(|group| part.group == group));
    let shown: Vec<(&Found, &PartKind)> = of_group.filter_map(|part| Some((part, lib.get(part.kind)?))).collect();
    let mut chosen = None;
    if shown.is_empty() {
        render(host, [Field::hint("weld_part_none", tr_by_id("ui.weld_part.none_found"))]);
    } else {
        let tiles = shown.iter().map(|(part, kind)| Tile { key: &kind.id, name: &part.name, note: &part.standard, selected: part.is(k) });
        let views = |i: usize, show: &mut dyn FnMut(&[Drawing])| show(shown.get(i).map_or(&[][..], |(_, kind)| kind.views()));
        render(host, [Field::accessory("weld_part_tiles", Accessory::Tiles { tiles: tiles.collect(), views: &views, chosen: &mut chosen })]);
    }
    let mut keep = false;
    if f.chosen {
        render(host, [Field::action("weld_part_keep", "ui.weld_part.keep", true, &mut keep)]);
    }

    if let Some((part, _)) = chosen.and_then(|i| shown.get(i)) {
        take(app, k, lib, part, &words);
    } else if !keep {
        k.finding = Some(f);
        return;
    }
    host.request_repaint();
}

/// The part of a tile, in the size that was searched for. The part there is already stays as it was set up.
fn take(app: &SolveApp, k: &mut WeldPart, lib: &[PartKind], part: &Found, search: &str) {
    let doc = &app.session.doc;
    if !part.is(k) {
        let of_shape = part.shape.map(|shape| stud_id([shape, k.stud[1], k.stud[2]]));
        choose(doc, k, of_shape.and_then(|id| lib.iter().position(|kind| kind.id == id)).unwrap_or(part.kind));
    }
    let Some(kind) = lib.get(k.kind) else { return };
    let asked = kind.sizes.iter().position(|row| search.split_whitespace().any(|word| row.size.eq_ignore_ascii_case(word)));
    if let Some(size) = asked.filter(|size| *size != k.size) {
        size_to(doc, k, size);
    }
}

/// What the part is, and for a new one the way back to the others.
fn header(host: &mut impl ToolBody, k: &mut WeldPart, kind: &PartKind) {
    let group = GROUPS.get(kind.group()).map_or("", |(_, label)| tr_by_id(label));
    let under = [kind.standard.as_str(), group].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(", ");
    render(host, [Field::content("weld_part_kind", Content::Caption(&kind.name()))]);
    if k.editing.is_some() {
        render(host, [Field::content("weld_part_standard", Content::Note(&under))]);
        return;
    }
    let mut change = false;
    render(host, [Field::labeled_action("weld_part_change", &under, "ui.weld_part.change", true, &mut change)]);
    if change {
        find(k, true);
        host.request_repaint();
    }
}

/// The rows of a new stud that has a tile with others of its shape.
fn rows_of(k: &WeldPart) -> Option<[usize; 3]> {
    let kind = k.kind().filter(|kind| k.editing.is_none() && kind.group == "stud")?;
    stud_rows(&kind.id, k.stud)
}

/// How far a stud's thread goes: only a threaded one welded by drawn arc comes in all three.
fn thread_row(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, lib: &[PartKind]) {
    let Some(rows @ [0, 0, was]) = rows_of(k) else { return };
    let mut thread = was;
    render(host, [Field::segments("weld_part_thread_form", "ui.weld_part.thread", &mut thread, &THREADS, &[])]);
    if thread != was {
        stud_to(app, k, lib, [rows[0], rows[1], thread]);
    }
}

/// How a stud is welded, where its shape leaves a choice.
fn welding_row(app: &SolveApp, host: &mut impl ToolBody, k: &mut WeldPart, lib: &[PartKind]) {
    let Some([shape, welding, thread]) = rows_of(k) else { return };
    // (no coarse stud is welded by drawn arc)
    let from = match shape {
        0..3 => 0,
        COARSE => 1,
        _ => return,
    };
    let was = welding.max(from) - from;
    let mut at = was;
    render(host, [Field::choice("weld_part_welding", "ui.weld_part.welding", &mut at, &WELDINGS[from..])]);
    if at != was {
        stud_to(app, k, lib, [shape, at + from, thread]);
    }
}

/// The stud of other rows, in the size and the length there were where it comes in them; a typed length stays.
fn stud_to(app: &SolveApp, k: &mut WeldPart, lib: &[PartKind], rows: [usize; 3]) {
    let Some(index) = lib.iter().position(|kind| kind.id == stud_id(rows)) else { return };
    let (length, typed) = (k.length_mm(app), k.listed_length >= k.lengths().len());
    k.stud = rows;
    choose(&app.session.doc, k, index);
    if let Some(mm) = length.filter(|mm| typed || k.lengths().iter().any(|l| (l - mm).abs() < 1e-9)) {
        length_to(&app.session.doc, k, mm);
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
        if lengths.is_empty() {
            enter |= render(host, [Field::expr("weld_part_length", "Length", &mut k.length, "")]);
        } else {
            let shown: Vec<String> = lengths.iter().map(|mm| length_input::shown(doc, *mm)).collect();
            let names: Vec<&str> = shown.iter().map(String::as_str).collect();
            let field = Field::typed_choice("weld_part_length", "Length", &mut k.listed_length, &names, &mut k.length, true);
            enter |= render(host, [field.with_help(tr_by_id("ui.weld_part.typed_tip"))]);
            match lengths.get(k.listed_length) {
                Some(mm) => k.length = length_input::model(doc, *mm),
                // (a listed length written another way is that length)
                None => {
                    if let Some(at) = mm(app, "", &k.length).ok().and_then(|v| lengths.iter().position(|l| (l - v).abs() < 1e-9)) {
                        k.listed_length = at;
                    }
                }
            }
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
    let proposed: Vec<String> = kind.boxes().chain(["len"]).filter(|key| kind.proposed.iter().any(|p| p == key)).map(dimension_name).collect();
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
pub(crate) fn places(app: &SolveApp, items: &[Sel]) -> Result<Vec<[f64; 3]>, String> {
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

/// The typed dimensions as the commands take them.
fn typed_dims(app: &SolveApp, rows: &[(String, String)], on_its_head: bool) -> Result<Value, String> {
    let mut typed = Map::new();
    // (an empty box: the part is without it, or the command asks for it)
    for (key, text) in rows.iter().filter(|(_, text)| !text.trim().is_empty()) {
        typed.insert(key.clone(), json!(mm(app, &dimension_name(key), text)?));
    }
    if on_its_head {
        typed.insert("under".into(), json!(0.0));
    }
    Ok(Value::Object(typed))
}

/// What the rows say of the part, under the keys both commands take.
fn args(app: &SolveApp, k: &WeldPart, inputs: &[SelInput]) -> Result<Map<String, Value>, String> {
    let kind = k.kind().ok_or_else(|| tr_by_id("ui.weld_part.unavailable"))?;
    let mut p = Map::new();
    if let Some(row) = k.row() {
        p.insert("size".into(), json!(row.size));
        if k.on_its_head() {
            p.insert("typed".into(), typed_dims(app, &[], true)?);
        }
    } else {
        p.insert("typed".into(), typed_dims(app, &k.typed, k.on_its_head())?);
        if let Some(name) = k.typed_thread() {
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
    put_metal(&mut p, &app.session.doc, kind, &k.material, &k.wanted.1);
    // (a new part has its symbol unless asked otherwise)
    if k.no_symbol || k.editing.is_some() {
        p.insert("symbol".into(), json!(!k.no_symbol));
    }
    Ok(p)
}

/// One `weld.part.edit` for each of several parts, with what was changed and nothing else.
fn several_commands(app: &SolveApp, k: &WeldPart, s: &Several) -> Result<Vec<(String, Value)>, String> {
    let typed = s.length.changed().map(|text| mm(app, tr_by_id("Length"), text)).transpose()?;
    let mut all = Vec::new();
    let parts: Vec<Placed> = placed(app, &k.lib).into_iter().filter(|p| !p.among(&k.picked).is_empty()).collect();
    for part in &parts {
        let Some(kind) = k.lib.get(part.kind) else { continue };
        let mut p = Map::new();
        if let Some(rows) = &s.custom {
            p.insert("typed".into(), typed_dims(app, &rows.typed, kind.what == "screw" && rows.head == 1)?);
            // (without a name the part would keep that of the size it had)
            let thread = Some(rows.thread_name.trim()).filter(|name| !name.is_empty());
            p.insert("thread_name".into(), json!(thread.unwrap_or("typed")));
            if let Some(length) = part.length {
                p.insert("length".into(), json!(length));
            }
        } else if let Some(size) = s.size.changed().filter(|size| **size != part.size) {
            p.insert("size".into(), json!(size));
            let typed = app.session.doc.weld_parts.get(&part.component).map(|record| &record.typed);
            let on_its_head = kind.what == "screw" && typed.is_some_and(|typed| typed.get("under") == Some(&0.0));
            p.insert("typed".into(), typed_dims(app, &[], on_its_head)?);
            // The length it had, where the new size comes in it.
            let row = kind.sizes.iter().find(|row| row.size == *size);
            let kept = part.length.filter(|mm| row.is_none_or(|row| row.lengths.is_empty() || row.lengths.iter().any(|l| (l - mm).abs() < 1e-9)));
            let length = kept.or_else(|| row.and_then(|row| row.default_length.or_else(|| row.lengths.first().copied())));
            if let Some(length) = length.filter(|_| kind.long()) {
                p.insert("length".into(), json!(length));
            }
        }
        if let Some(length) = typed.filter(|v| part.length.is_none_or(|had| (had - v).abs() > 1e-9)) {
            p.insert("length".into(), json!(length));
        }
        if let Some(name) = s.material.changed().filter(|name| **name != part.material) {
            put_metal(&mut p, &app.session.doc, kind, name, &s.like);
        }
        if let Some(off) = s.no_symbol.changed().filter(|off| **off != part.no_symbol) {
            p.insert("symbol".into(), json!(!off));
        }
        if !p.is_empty() {
            p.insert("component".into(), json!(part.component));
            let own = part.among(&k.picked);
            if own.len() < part.at.len() {
                p.insert("occurrences".into(), json!(own));
            }
            all.push((EDIT.to_owned(), Value::Object(p)));
        }
    }
    // (nothing changed: the first part as it is, for a dialog needs a command to run)
    if all.is_empty()
        && let Some(first) = parts.first()
    {
        all.push((EDIT.to_owned(), json!({"component": first.component})));
    }
    Ok(all)
}

/// The command OK runs: the part placed, or of a part that stands already only what was changed.
pub fn commands(app: &SolveApp, k: &WeldPart, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    if let Some(several) = &k.several {
        return several_commands(app, k, several);
    }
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
        // (a part at a bare point has nothing to follow when a dimension changes)
        p.insert("sketch".into(), json!(true));
        return Ok(vec![(PLACE.into(), Value::Object(p))]);
    };
    // The four that make the part go together: each is read by the others.
    let shape = ["size", "typed", "thread_name", "length"];
    if shape.iter().all(|key| p.get(*key) == k.opened.get(*key)) {
        p.retain(|key, _| !shape.contains(&key.as_str()));
    } else if p.contains_key("size") {
        // (a listed size as it is listed: what was typed over it before goes)
        p.entry("typed").or_insert_with(|| json!({}));
    } else {
        // (without a name the part would keep that of the size it had)
        p.entry("thread_name").or_insert_with(|| json!("typed"));
    }
    p.retain(|key, v| shape.contains(&key.as_str()) || k.opened.get(key) != Some(&*v));
    // Some of its places: they become a part of their own, but not for no change.
    if !k.whole && !p.is_empty() {
        p.insert("occurrences".into(), json!(k.picked));
    }
    p.insert("component".into(), json!(component));
    Ok(vec![(EDIT.into(), Value::Object(p))])
}

/// The preview shows the parts alone: OK draws their points.
pub(crate) fn preview(commands: &mut [(String, Value)]) {
    for p in commands.iter_mut().filter_map(|(_, p)| p.as_object_mut()) {
        p.remove("sketch");
    }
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
        let want = json!({"kind": "stud_pt", "size": "M8", "length": 20.0, "layout": "single", "material": "Copper-plated Steel",
            "at": [[-20.0, 0.0, 0.0], [0.0, 0.0, 0.0]], "sketch": true});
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

    /// A listed screw welded on its head stays a listed one: it opens as it was placed, and goes back under its head.
    #[test]
    fn weld_part_panel_keeps_a_listed_screw_on_its_head() {
        let mut app = plate("mm");
        let (mut k, mut inputs) = panel(&app, "screw_weld", "M8");
        inputs[0].items = vec![click(0.0)];
        assert!(said(&app, &k, &inputs).get("typed").is_none(), "under its head");
        k.head = 1;
        let p = said(&app, &k, &inputs);
        assert_eq!((&p["size"], &p["typed"]), (&json!("M8"), &json!({"under": 0.0})), "{p}");
        assert_eq!(k.typed_mm(&app), BTreeMap::from([("under".to_owned(), 0.0)]), "the sketch");

        let component = app.session.execute(PLACE, &p).unwrap()["component"].as_u64().unwrap();
        let Some((Kind::WeldPart(mut k), inputs)) = for_component(&app, component) else { panic!("not the panel") };
        assert_eq!((k.size_name(), k.head), (Some("M8"), 1));
        assert_eq!(said(&app, &k, &inputs), json!({"component": component}));
        k.head = 0;
        let c = changes(&app, &k, &inputs);
        assert!(c.head == Some(0) && c.size.is_none(), "{c:?}");
        let p = said(&app, &k, &inputs);
        assert_eq!((&p["size"], &p["typed"]), (&json!("M8"), &json!({})), "{p}");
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

    /// Each kind stands under one of the group buttons, and each of its dimensions has a label.
    #[test]
    fn weld_part_panel_knows_every_kind_w912() {
        let app = plate("mm");
        let lib = library(&app);
        crate::i18n::install();
        for kind in lib.iter() {
            assert!(GROUPS.iter().any(|(id, _)| *id == kind.group), "{}", kind.id);
            assert_eq!(kind.processes.len(), 1, "{}: two processes need a row to choose by", kind.id);
            for key in kind.boxes() {
                let id = format!("ui.weld_part.dim.{key}");
                assert_ne!(tr_by_id(&id), id, "{}", kind.id);
            }
        }
    }

    /// A window that turns one row: a choice to the option of a name, a box to a text, a toggle over, a list to its row, a grid
    /// to the tile of a key.
    struct Hand<'t> {
        turn: Option<(&'t str, &'t str)>,
        seen: Vec<String>,
    }

    impl ToolBody for Hand<'_> {
        fn picks(&mut self, _: crate::dialogs::tool_body::Picks<'_>) {}

        fn fields(&mut self, fields: Vec<Field<'_>>) {
            use crate::tool_form::Element;
            for field in fields {
                self.seen.push(field.id.to_owned());
                let Some((_, to)) = self.turn.filter(|(id, _)| *id == field.id) else { continue };
                self.turn = None;
                match field.element {
                    Element::Choice { selected, options, typed, .. } => match (options.iter().position(|name| *name == to), typed) {
                        (Some(at), _) => *selected = at,
                        (None, Some(typed)) => (*selected, *typed.value) = (options.len(), to.to_owned()),
                        (None, None) => panic!("{} has no {to}: {options:?}", field.id),
                    },
                    Element::Expression { value, .. } => *value = to.to_owned(),
                    Element::Toggle(_, value) => *value = !*value,
                    Element::Action { clicked, .. } => *clicked = true,
                    Element::Content(Content::Filter { query, .. }) => *query = to.to_owned(),
                    Element::Accessory(Accessory::Tiles { tiles, chosen, .. }) => {
                        *chosen = Some(tiles.iter().position(|tile| tile.key == to).unwrap_or_else(|| panic!("no tile {to}")));
                    }
                    Element::Accessory(Accessory::Buttons { buttons, chosen, .. }) => {
                        *chosen = Some(buttons.iter().position(|(key, _)| *key == to).unwrap_or_else(|| panic!("no {to}: {buttons:?}")));
                    }
                    Element::Accessory(Accessory::Readouts { rows, chosen, .. }) => *chosen = rows.iter().position(|row| row.key == to),
                    _ => panic!("{}", field.id),
                }
            }
        }
    }

    /// Turns the row `id` to `to`; the rows the panel shows.
    fn turn(app: &mut SolveApp, k: &mut WeldPart, inputs: &mut Vec<SelInput>, id: &str, to: &str) -> Vec<String> {
        turned(app, k, inputs, id, to)
    }

    fn turned(app: &SolveApp, k: &mut WeldPart, inputs: &mut Vec<SelInput>, id: &str, to: &str) -> Vec<String> {
        let mut hand = Hand { turn: Some((id, to)), seen: Vec::new() };
        rows(app, &mut hand, k, inputs);
        assert!(hand.turn.is_none(), "no row {id}: {:?}", hand.seen);
        let mut hand = Hand { turn: None, seen: Vec::new() };
        rows(app, &mut hand, k, inputs);
        hand.seen
    }

    /// The panel as it opens for a new part: with the grid.
    fn grid(app: &SolveApp) -> (WeldPart, Vec<SelInput>) {
        let Some((Kind::WeldPart(k), inputs)) = start(app, PLACE) else { panic!("not the panel") };
        (*k, inputs)
    }

    /// The panel with the threaded stud taken, which it opens at.
    fn new_panel(app: &SolveApp) -> (WeldPart, Vec<SelInput>) {
        let (mut k, mut inputs) = grid(app);
        turned(app, &mut k, &mut inputs, "weld_part_tiles", "stud_fd");
        assert!(k.finding.is_none());
        (k, inputs)
    }

    /// Change part, and the tile `to` of the group `group`.
    fn change(app: &mut SolveApp, k: &mut WeldPart, inputs: &mut Vec<SelInput>, group: &str, to: &str) -> Vec<String> {
        turn(app, k, inputs, "weld_part_change", "");
        turn(app, k, inputs, "weld_part_group", group);
        turn(app, k, inputs, "weld_part_tiles", to)
    }

    /// The tiles there are after `search` was typed, by their kinds.
    fn searched(app: &SolveApp, search: &str) -> Vec<String> {
        let (mut k, mut inputs) = grid(app);
        turned(app, &mut k, &mut inputs, "weld_part_search", search);
        let f = k.finding.as_ref().unwrap();
        assert_eq!(f.group.is_none(), !search.is_empty(), "a search goes over all groups");
        f.parts.iter().filter(|part| part.has(&f.search.to_lowercase())).map(|part| k.lib[part.kind].id.clone()).collect()
    }

    /// Every kind but MD stands behind exactly one tile: its own, or that of its stud's shape. No two tiles look the same.
    #[test]
    fn weld_part_panel_has_one_tile_for_every_kind() {
        let app = plate("mm");
        let lib = library(&app);
        let parts = found(&lib);
        for (index, kind) in lib.iter().enumerate() {
            let tiles = parts.iter().filter(|part| part.kind == index || (part.shape.is_some() && part.shape == shape_of(kind)));
            assert_eq!(tiles.count(), usize::from(kind.id != NOT_OFFERED), "{}", kind.id);
        }
        let shapes: Vec<&str> = parts.iter().filter(|part| part.shape.is_some()).map(|part| part.name.as_str()).collect();
        assert_eq!(shapes, SHAPES.map(tr_by_id));
        assert_eq!(parts[0].standard, "ISO 13918", "what FD, PD, RD, PS and PT share");
        for (i, part) in parts.iter().enumerate() {
            let views = lib[part.kind].views();
            assert!(!views.is_empty(), "{} has no drawing", part.name);
            let same = parts.iter().skip(i + 1).find(|other| lib[other.kind].views() == views);
            assert!(same.is_none(), "{} looks like {}", part.name, same.unwrap().name);
        }
    }

    /// A part is found by its size, its standard, with or without the space, its group and its name, in any group.
    #[test]
    fn weld_part_panel_finds_by_size_standard_and_group() {
        let app = plate("mm");
        let lib = library(&app);
        assert_eq!(searched(&app, "").len(), found(&lib).len());
        for search in ["DIN 929", "din929"] {
            let hits = searched(&app, search);
            assert!(!hits.is_empty() && hits.iter().all(|id| lib.iter().any(|kind| kind.id == *id && kind.standard.contains("929"))), "{hits:?}");
        }
        let earth = searched(&app, "earth");
        assert!(lib.iter().filter(|kind| kind.group == "earthing").all(|kind| earth.contains(&kind.id)), "{earth:?}");
        let m8 = searched(&app, "m8");
        assert!(m8.iter().any(|id| id == "stud_fd") && m8.iter().any(|id| id == "nut_hexagon") && m8.len() < found(&lib).len(), "{m8:?}");
        assert_eq!(searched(&app, "stud M8 nonsense"), [""; 0]);
    }

    /// The size searched for is the one the part opens with; a search that finds nothing leaves the grid open.
    #[test]
    fn weld_part_panel_opens_with_the_size_searched_for() {
        let mut app = plate("mm");
        let (mut k, mut inputs) = grid(&app);
        let seen = turn(&mut app, &mut k, &mut inputs, "weld_part_search", "nothing");
        assert!(seen.iter().any(|id| id == "weld_part_none") && !seen.iter().any(|id| id == "weld_part_tiles"), "{seen:?}");
        turn(&mut app, &mut k, &mut inputs, "weld_part_search", "hexagon m6");
        turn(&mut app, &mut k, &mut inputs, "weld_part_tiles", "nut_hexagon");
        assert_eq!((k.kind_id(), k.size_name()), ("nut_hexagon", Some("M6")));
    }

    /// Change part and back again, by the button or by the same tile, keeps what was typed; another part keeps the arrangement.
    /// In the grid there are no rows of a part.
    #[test]
    fn weld_part_panel_keeps_what_was_typed_over_the_grid() {
        let mut app = plate("mm");
        let (k, _) = grid(&app);
        assert!(k.finding.as_ref().is_some_and(|f| !f.chosen), "nothing to go back to yet");
        let (mut k, mut inputs) = new_panel(&app);
        inputs[0].items = vec![click(-20.0)];
        turn(&mut app, &mut k, &mut inputs, "weld_part_length", "33.5");
        turn(&mut app, &mut k, &mut inputs, "weld_part_arrange", ARRANGE[ROW]);
        let set_up = said(&app, &k, &inputs);
        for (id, to) in [("weld_part_keep", ""), ("weld_part_tiles", "stud_fd")] {
            let seen = turn(&mut app, &mut k, &mut inputs, "weld_part_change", "");
            assert!(!seen.iter().any(|id| id == "weld_part_size" || id == "weld_part_sketch"), "{seen:?}");
            assert_eq!(said(&app, &k, &inputs), set_up, "in the grid");
            let seen = turn(&mut app, &mut k, &mut inputs, id, to);
            assert!(seen.iter().any(|id| id == "weld_part_size") && k.finding.is_none(), "{seen:?}");
            assert_eq!(said(&app, &k, &inputs), set_up, "{id}");
        }
        change(&mut app, &mut k, &mut inputs, "nut", "nut_hexagon");
        assert_eq!((k.kind_id(), k.arrange), ("nut_hexagon", ROW));
    }

    /// A placed part opens with its rows, no grid and no way to another part, by Edit and from the list. With none picked the
    /// grid is there again.
    #[test]
    fn weld_part_panel_edits_without_the_grid() {
        let mut app = plate("mm");
        let id = put(&mut app, "M8", -25.0, json!("single"));
        let (mut k, mut inputs) = grid(&app);
        let row = format!("weld_part_{id}");
        let seen = turn(&mut app, &mut k, &mut inputs, "weld_part_list", &row);
        assert!(k.finding.is_none() && k.editing == Some(id));
        assert!(seen.iter().any(|id| id == "weld_part_size"), "{seen:?}");
        assert!(!seen.iter().any(|id| id == "weld_part_tiles" || id == "weld_part_change" || id == "weld_part_welding"), "{seen:?}");
        turn(&mut app, &mut k, &mut inputs, "weld_part_list", &row);
        assert!(k.finding.is_some() && k.editing.is_none());
        let Some((Kind::WeldPart(k), _)) = for_component(&app, id) else { panic!("not the panel") };
        assert!(k.finding.is_none());
    }

    /// A group without a kind has no button, and a library without studs or with a group nobody knows still opens.
    #[test]
    fn weld_part_panel_takes_an_empty_group() {
        let app = plate("mm");
        let (mut k, mut inputs) = grid(&app);
        let mut lib: Vec<PartKind> = k.lib.iter().filter(|kind| kind.group == "nut").cloned().collect();
        lib[0].group = "of tomorrow".into();
        (k.lib, k.kind) = (Arc::new(lib), 1);
        find(&mut k, false);
        let (unknown, known) = (k.lib[0].clone(), k.lib[1].id.clone());
        turned(&app, &mut k, &mut inputs, "weld_part_search", &unknown.label);
        turned(&app, &mut k, &mut inputs, "weld_part_tiles", &unknown.id);
        assert_eq!(k.kind_id(), unknown.id);
        for (id, to) in [("weld_part_change", ""), ("weld_part_group", "nut"), ("weld_part_tiles", known.as_str())] {
            turned(&app, &mut k, &mut inputs, id, to);
        }
        assert_eq!(k.kind_id(), known);
    }

    /// Another process keeps the size, the length and the metal where the new kind comes in them. Its row stands low: after
    /// Arrange, right above Without weld symbol.
    #[test]
    fn weld_part_panel_keeps_the_size_over_another_process() {
        let mut app = plate("mm");
        let (mut k, mut inputs) = new_panel(&app);
        inputs[0].items = vec![click(-20.0)];
        turn(&mut app, &mut k, &mut inputs, "weld_part_size", "M6");
        turn(&mut app, &mut k, &mut inputs, "weld_part_material", "Stainless Steel");
        let of = |lib: &[PartKind], id: &str| {
            let kind = lib.iter().find(|kind| kind.id == id).unwrap();
            kind.sizes.iter().find(|row| row.size == "M6").unwrap().lengths.clone()
        };
        let (arc, tip) = (of(&k.lib, "stud_fd"), of(&k.lib, "stud_pt"));
        let both = *arc.iter().rfind(|mm| tip.contains(mm)).unwrap();
        length_to(&app.session.doc, &mut k, both);
        let seen = turn(&mut app, &mut k, &mut inputs, "weld_part_welding", WELDINGS[2]);
        let p = said(&app, &k, &inputs);
        assert_eq!([&p["kind"], &p["size"], &p["material"]], ["stud_pt", "M6", "Stainless Steel"]);
        assert_eq!(p["length"], json!(both));
        let at = |id: &str| seen.iter().position(|row| row == id).unwrap();
        assert!(at("weld_part_arrange") < at("weld_part_welding") && at("weld_part_welding") + 1 == at("weld_part_no_symbol"), "{seen:?}");
        turn(&mut app, &mut k, &mut inputs, "weld_part_length", "33.5");
        turn(&mut app, &mut k, &mut inputs, "weld_part_welding", WELDINGS[0]);
        assert_eq!((k.kind_id(), said(&app, &k, &inputs)["length"].as_f64()), ("stud_fd", Some(33.5)), "typed");
    }

    /// The tiles and rows of a stud reach each kind but MD and those with a tile of their own, and lead back to it, and a row changed keeps
    /// the others.
    #[test]
    fn weld_part_panel_shape_rows_reach_every_stud() {
        let mut app = plate("mm");
        let lib = library(&app);
        for kind in lib.iter().filter(|kind| kind.group == "stud" && kind.id != NOT_OFFERED) {
            let Some(rows) = stud_rows(&kind.id, [0; 3]) else {
                assert!(found(&lib).iter().any(|part| lib[part.kind].id == kind.id), "{} is not to be found", kind.id);
                continue;
            };
            assert_eq!(stud_id(rows), kind.id);
        }
        assert!(stud_rows(NOT_OFFERED, [0; 3]).is_none());
        let (mut k, mut inputs) = new_panel(&app);
        assert_eq!((k.kind_id(), k.size_name()), ("stud_fd", Some("M8")));
        turn(&mut app, &mut k, &mut inputs, "weld_part_welding", WELDINGS[2]);
        assert_eq!(k.kind_id(), "stud_pt");
        change(&mut app, &mut k, &mut inputs, "stud", "stud_ud");
        assert_eq!(k.kind_id(), "stud_ut", "still by tip ignition");
        let seen = change(&mut app, &mut k, &mut inputs, "stud", "stud_sd");
        assert_eq!(k.kind_id(), "stud_sd");
        assert!(!seen.iter().any(|id| id == "weld_part_welding" || id == "weld_part_thread_form"), "{seen:?}");
        change(&mut app, &mut k, &mut inputs, "stud", "stud_fir");
        assert_eq!(k.kind_id(), "stud_fir_tip");
        turn(&mut app, &mut k, &mut inputs, "weld_part_welding", WELDINGS[1]);
        assert_eq!(k.kind_id(), "stud_fir");
        change(&mut app, &mut k, &mut inputs, "stud", "stud_fd");
        assert_eq!(k.kind_id(), "stud_ps", "short cycle still");
        turn(&mut app, &mut k, &mut inputs, "weld_part_welding", WELDINGS[0]);
        turn(&mut app, &mut k, &mut inputs, "weld_part_thread_form", THREADS[2]);
        assert_eq!(k.kind_id(), "stud_rd");
    }

    /// A stud kind no row knows has a tile of its own among the studs. Two kinds of one name are two tiles.
    #[test]
    fn weld_part_panel_loses_no_kind() {
        let mut app = plate("mm");
        let (mut k, mut inputs) = new_panel(&app);
        let mut lib = k.lib.to_vec();
        for (from, id, label) in [("stud_fd", "stud_new", "Stud of tomorrow"), ("nut_square", "nut_a", "Twin"), ("nut_square", "nut_b", "Twin")] {
            let known = lib.iter().find(|kind| kind.id == from).unwrap().clone();
            lib.push(PartKind { id: id.into(), label: label.into(), ..known });
        }
        k.lib = Arc::new(lib);
        for (group, id) in [("stud", "stud_new"), ("stud", "stud_fd"), ("nut", "nut_a"), ("nut", "nut_b")] {
            change(&mut app, &mut k, &mut inputs, group, id);
            assert_eq!(k.kind_id(), id);
        }
    }

    /// A length and a metal typed into their own boxes, with no second row. A length that is listed is that one.
    #[test]
    fn weld_part_panel_takes_a_typed_length_and_metal() {
        let mut app = plate("mm");
        let (mut k, mut inputs) = new_panel(&app);
        inputs[0].items = vec![click(-20.0)];
        let seen = turn(&mut app, &mut k, &mut inputs, "weld_part_length", "33.5");
        assert_eq!(seen.iter().filter(|id| id.contains("length")).count(), 1, "{seen:?}");
        turn(&mut app, &mut k, &mut inputs, "weld_part_material", "S355");
        let p = said(&app, &k, &inputs);
        assert_eq!((&p["length"], &p["material"], &p["material_like"]), (&json!(33.5), &json!("S355"), &json!("Steel")), "{p}");
        let listed = k.lengths()[0];
        turn(&mut app, &mut k, &mut inputs, "weld_part_length", &listed.to_string());
        assert_eq!(k.listed_length, 0);
    }

    /// Wood and plastics are in no list, and a name typed that is no option leaves the metal there was.
    #[test]
    fn weld_part_panel_has_no_oak() {
        let mut app = plate("mm");
        let (mut k, mut inputs) = new_panel(&app);
        inputs[0].items = vec![click(-20.0)];
        let lib = library(&app);
        assert!(lib.iter().all(|kind| !metals(&app.session.doc, &lib, kind).iter().any(|name| name == "Oak" || name == "Glass")));
        // (brass is a metal, but no FD comes in it)
        for name in ["Oak", "glass", "Brass"] {
            turn(&mut app, &mut k, &mut inputs, "weld_part_material", name);
            let p = said(&app, &k, &inputs);
            assert_eq!((&p["material"], p.get("material_like")), (&json!("Steel"), None), "{name}");
        }
    }

    /// The metal picked is there again in the next panel and after a restart; a kind that does not come in it opens with its
    /// own, and going back brings the picked one again. Nothing is remembered without OK or from a part that is edited.
    #[test]
    fn weld_part_panel_remembers_the_metal() {
        let mut app = plate("mm");
        let (mut k, mut inputs) = new_panel(&app);
        turn(&mut app, &mut k, &mut inputs, "weld_part_material", "Stainless Steel");
        assert_eq!(new_panel(&app).0.material, "Steel", "no OK yet");
        remember(&mut app, &k);
        let mut again = SolveApp::new(Session::default(), Services::default());
        again.load_prefs(&app.prefs());
        for app in [&app, &again] {
            let (mut k, _) = new_panel(app);
            assert_eq!(k.material, "Stainless Steel");
            // (a kind that comes in brass alone)
            let mut lib = k.lib.to_vec();
            lib[1].materials = vec!["Brass".into()];
            k.lib = Arc::new(lib);
            choose(&app.session.doc, &mut k, 1);
            assert_eq!(k.material, "Brass");
            choose(&app.session.doc, &mut k, 0);
            assert_eq!(k.material, "Stainless Steel");
        }
        let made = json!({"kind": "stud_fd", "size": "M8", "at": [[-25, 0, 0]], "material": "Steel"});
        let component = app.session.execute(PLACE, &made).unwrap()["component"].as_u64().unwrap();
        let Some((Kind::WeldPart(k), _)) = for_component(&app, component) else { panic!("not the panel") };
        assert_eq!(k.material, "Steel", "its own");
        remember(&mut app, &k);
        assert_eq!(app.preferences.weld_part_material, "Stainless Steel");

        // a typed one, in another design
        let (mut k, mut inputs) = new_panel(&app);
        turn(&mut app, &mut k, &mut inputs, "weld_part_material", "S355");
        remember(&mut app, &k);
        again.load_prefs(&app.prefs());
        let (k, _) = new_panel(&again);
        assert_eq!((k.material.as_str(), k.wanted.1.as_str()), ("S355", "Stainless Steel"));
    }

    /// The box Without weld symbol stays as it was left at the last OK, after a restart too; a part that is edited shows its
    /// own and leaves that alone.
    #[test]
    fn weld_part_panel_remembers_no_symbol() {
        let mut app = plate("mm");
        let (mut k, mut inputs) = new_panel(&app);
        inputs[0].items = vec![click(-20.0)];
        assert!(said(&app, &k, &inputs).get("symbol").is_none());
        turn(&mut app, &mut k, &mut inputs, "weld_part_no_symbol", "");
        let p = said(&app, &k, &inputs);
        assert_eq!(p["symbol"], false);
        remember(&mut app, &k);
        let mut again = SolveApp::new(Session::default(), Services::default());
        again.load_prefs(&app.prefs());
        assert!(new_panel(&again).0.no_symbol && new_panel(&app).0.no_symbol);

        let bare = app.session.execute(PLACE, &p).unwrap()["component"].as_u64().unwrap();
        let mut shown = p.clone();
        shown["symbol"] = json!(true);
        shown["at"] = json!([[0, 0, 0]]);
        let marked = app.session.execute(PLACE, &shown).unwrap()["component"].as_u64().unwrap();
        for (component, off) in [(bare, true), (marked, false)] {
            let Some((Kind::WeldPart(mut k), mut inputs)) = for_component(&app, component) else { panic!("not the panel") };
            assert_eq!(k.no_symbol, off);
            assert_eq!(said(&app, &k, &inputs), json!({"component": component}));
            turn(&mut app, &mut k, &mut inputs, "weld_part_no_symbol", "");
            assert_eq!(said(&app, &k, &inputs), json!({"component": component, "symbol": off}));
            remember(&mut app, &k);
            assert!(app.preferences.weld_part_no_symbol);
        }
    }

    fn put(app: &mut SolveApp, size: &str, x: f64, layout: Value) -> u64 {
        let made = json!({"kind": "stud_fd", "size": size, "length": 25, "material": "Steel", "at": [[x, 0, 0]], "layout": layout});
        app.session.execute(PLACE, &made).unwrap()["component"].as_u64().unwrap()
    }

    fn places_of(app: &SolveApp, component: u64) -> Vec<u64> {
        app.session.doc.occurrences.iter().filter(|o| o.component == component).map(|o| o.id).collect()
    }

    /// OK on the panel is one step to undo, and that step brings the parts back as they were.
    fn ok_in_one_step(app: &mut SolveApp, k: WeldPart, inputs: Vec<SelInput>, check: impl FnOnce(&SolveApp)) {
        let (before, steps) = ((app.session.doc.parts.clone(), app.session.doc.weld_parts.clone()), app.session.undo.len());
        crate::dialogs::run_dialog(app, &crate::dialogs::Dialog::new(Kind::WeldPart(Box::new(k)), inputs)).unwrap();
        check(app);
        assert_eq!(app.session.undo.len(), steps + 1);
        app.run("edit.undo", json!({})).unwrap();
        assert!(app.session.doc.parts == before.0 && app.session.doc.weld_parts == before.1, "undone in one step");
    }

    /// The points of the only sketch, its origin not counted; `None` while there is none.
    fn drawn(app: &SolveApp) -> Option<usize> {
        let (doc, state) = (&app.session.doc, app.session.model.state());
        // (not those the parts themselves are made from)
        let own = |f: u64| doc.feature(f).is_some_and(|f| !doc.weld_parts.contains_key(&f.component));
        let sketches: Vec<_> = state.sketches.iter().filter(|ss| own(ss.feature)).collect();
        assert!(sketches.len() < 2);
        sketches.first().map(|ss| ss.sketch.points.iter().filter(|p| p.link.is_none() && p.id != "origin").count())
    }

    /// Two clicks on the bare plate, OK: one sketch with two points, in the same step to undo as the parts, while the preview runs
    /// without it. The panel opened again, with another kind and another size, goes on in that sketch.
    #[test]
    fn weld_part_panel_puts_all_bare_clicks_in_one_sketch() {
        let mut app = plate("mm");
        let (k, mut inputs) = panel(&app, "stud_pt", "M6");
        inputs[0].items = vec![click(-20.0), click(0.0)];
        let d = crate::dialogs::Dialog::new(Kind::WeldPart(Box::new(k.clone())), inputs.clone());
        assert!(crate::dialogs::preview_commands(&app, &d).unwrap().iter().all(|(_, p)| p.get("sketch").is_none()));
        assert_eq!(drawn(&app), None);
        ok_in_one_step(&mut app, k.clone(), inputs.clone(), |app| assert_eq!(drawn(app), Some(2)));
        assert_eq!(drawn(&app), None);
        crate::dialogs::run_dialog(&mut app, &d).unwrap();
        for (id, size, x, points) in [("stud_ut", "5", -30.0, 3), ("stud_pt", "M5", -10.0, 4)] {
            let (k, mut inputs) = panel(&app, id, size);
            inputs[0].items = vec![click(x)];
            crate::dialogs::run_dialog(&mut app, &crate::dialogs::Dialog::new(Kind::WeldPart(Box::new(k)), inputs)).unwrap();
            assert_eq!(drawn(&app), Some(points), "{id}");
        }
    }

    /// Two parts taken into the panel by their rows of the list are lit, show what they share, and get only what was changed,
    /// in one step. What was selected before is not touched.
    #[test]
    fn weld_part_panel_changes_several_at_once() {
        let mut app = plate("mm");
        let (a, b) = (put(&mut app, "M6", -25.0, json!("single")), put(&mut app, "M8", 0.0, json!("single")));
        app.session.selection = vec![Sel::Body { name: "Plate".into() }];
        let (mut k, mut inputs) = new_panel(&app);
        for id in [a, b] {
            turn(&mut app, &mut k, &mut inputs, "weld_part_list", &format!("weld_part_{id}"));
        }
        assert_eq!((k.picked.clone(), k.lit().len()), ([places_of(&app, a), places_of(&app, b)].concat(), 2));
        assert_eq!(app.session.selection.len(), 1);
        let several = k.several.as_ref().unwrap();
        assert_eq!((several.size.shared.as_deref(), several.length.shared.as_deref()), (None, Some("25 mm")));
        turn(&mut app, &mut k, &mut inputs, "weld_part_length", "33");
        let want = [a, b].map(|id| (EDIT.to_owned(), json!({"component": id, "length": 33.0})));
        assert_eq!(commands(&app, &k, &inputs).unwrap(), want);
        ok_in_one_step(&mut app, k.clone(), inputs.clone(), |app| {
            assert!([a, b].iter().all(|id| app.session.doc.parts[id].length == Some(33.0)));
        });
        turn(&mut app, &mut k, &mut inputs, "weld_part_all", "");
        assert_eq!(k.picked.len(), 2);
    }

    /// One stud of a row of three: its own row in the list takes it alone, and only it is changed, in one step. All three
    /// again: the plain edit.
    #[test]
    fn weld_part_panel_changes_one_of_a_row() {
        let mut app = plate("mm");
        let row = put(&mut app, "M8", -25.0, json!({"row": {"count": 3, "pitch": 15.0}}));
        let at = places_of(&app, row);
        let (mut k, mut inputs) = new_panel(&app);
        turn(&mut app, &mut k, &mut inputs, "weld_part_list", &format!("weld_part_{row}"));
        assert_eq!((&k.picked, k.whole), (&at, true));
        turn(&mut app, &mut k, &mut inputs, "weld_part_list", &format!("weld_part_place_{}", at[1]));
        assert_eq!((k.picked.as_slice(), k.lit().len()), (&at[1..2], 1));
        assert_eq!(said(&app, &k, &inputs), json!({"component": row}), "nothing changed, nothing split");
        turn(&mut app, &mut k, &mut inputs, "weld_part_length", "33");
        let p = said(&app, &k, &inputs);
        assert_eq!((&p["component"], &p["occurrences"], &p["length"]), (&json!(row), &json!([at[1]]), &json!(33.0)), "{p}");
        ok_in_one_step(&mut app, k.clone(), inputs.clone(), |app| {
            assert_eq!((app.session.doc.weld_parts.len(), places_of(app, row).len()), (2, 2));
            let lengths: Vec<_> = app.session.doc.weld_parts.keys().map(|id| app.session.doc.parts[id].length).collect();
            assert_eq!(lengths, [Some(25.0), Some(33.0)]);
        });
        turn(&mut app, &mut k, &mut inputs, "weld_part_list", &format!("weld_part_{row}"));
        assert!(k.whole && said(&app, &k, &inputs).get("occurrences").is_none());
    }

    /// Changes made and not confirmed go along to the parts picked next; a size waits while kinds are mixed, and the new part
    /// that was being set up comes back when nothing is picked.
    #[test]
    fn weld_part_panel_carries_changes_along() {
        let mut app = plate("mm");
        let (a, b) = (put(&mut app, "M8", -25.0, json!("single")), put(&mut app, "M8", 0.0, json!("single")));
        let plain = json!({"kind": "stud_ud", "at": [[-10, 10, 0]], "size": "10", "length": 50, "material": "Steel"});
        let c = app.session.execute(PLACE, &plain).unwrap()["component"].as_u64().unwrap();
        let (mut k, mut inputs) = new_panel(&app);
        inputs[0].items = vec![click(-20.0)];
        let list = |app: &mut SolveApp, k: &mut WeldPart, inputs: &mut Vec<SelInput>, id: u64| {
            turn(app, k, inputs, "weld_part_list", &format!("weld_part_{id}"));
        };
        list(&mut app, &mut k, &mut inputs, a);
        turn(&mut app, &mut k, &mut inputs, "weld_part_size", "M6");
        turn(&mut app, &mut k, &mut inputs, "weld_part_no_symbol", "");
        list(&mut app, &mut k, &mut inputs, b);
        let all = commands(&app, &k, &inputs).unwrap();
        assert!(all.len() == 2 && all.iter().all(|(_, p)| p["size"] == "M6" && p["symbol"] == false && p["length"] == 25.0), "{all:?}");
        list(&mut app, &mut k, &mut inputs, c);
        assert!(!k.kept.none(), "no size for two kinds");
        assert!(commands(&app, &k, &inputs).unwrap().iter().all(|(_, p)| p.get("size").is_none() && p["symbol"] == false));
        list(&mut app, &mut k, &mut inputs, c);
        list(&mut app, &mut k, &mut inputs, a);
        assert!(k.kept.none() && k.editing == Some(b));
        let p = said(&app, &k, &inputs);
        assert_eq!((&p["size"], &p["length"], &p["symbol"]), (&json!("M6"), &json!(25.0), &json!(false)), "{p}");
        list(&mut app, &mut k, &mut inputs, b);
        assert!(k.editing.is_none() && inputs[0].items == [click(-20.0)] && k.lit().is_empty());
    }
}
