//! Gears: the Gear Generator as a native command dialog (MODEL › CREATE › Gears).
//!
//! The drivetrain is drawn first, in ordinary sketches, with the app's own sketch tools: circles
//! are pitch circles, lines are shafts, points are bearings or a bevel's apex, and construction
//! curves are helpers. The dialog then makes one gear at a time (GEAR_UI_SPEC.md §1):
//!
//! 1. pick a type in the list (each with its icon) and press **New gear**, or just click the
//!    geometry: a pick with no gear waiting for it starts a gear of the chosen type;
//! 2. the status line says what to click next ("Gear B · Compound — click: shaft line"), and the
//!    gear's card ticks off its slots as the picks fill them (the slots, the checks on a pick and
//!    the gear count are the gear crate's: `solidcraft_gear::items`);
//! 3. a complete gear's card folds to one line with its teeth and module; clicking a card makes it
//!    the one picks go to and shows its own settings below the cards;
//! 4. the Links & Motion tab lists the links (meshes and shared shafts), the links the drawing
//!    suggests (accepted with one button), the driver and the ratio between any two gears; every
//!    link is drawn in the view between its gears (a hovered row lit), coloured by block;
//! 5. a block on the Gears tab puts gears under shared settings (module, shaft Ø, face width,
//!    helix, pressure angle, backlash, tooth chamfer): a block's shaft Ø bores its gears and
//!    makes a shaft along each of their axes, one body with its gears.
//!
//! OK makes the set with `gear.create {items, links, module_blocks, drive}` (one Gears feature);
//! editing the set (its timeline row or folder, Edit Gears, a gear body or component selected
//! with the Gears command, a double-click on a gear) reopens this dialog on it with its gears
//! restored, and OK updates it in place with `gear.update`. A set made before gear items (one
//! type read from a whole sketch, or rows with roles) opens as it is, with a button that turns
//! its circles into gears where that can be done.
//!
//! The preview is the gears' outline over the viewport (never their teeth: those are solved on
//! OK only), each gear's picked geometry in its own colour, each mesh's contact and the active
//! gear's side-A arrow (decision 4).

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_gear::blocks::BlockShaft;
use solidcraft_gear::items::{self as gi, ItemKind};

use crate::SolveApp;
use crate::dialogs::{Kind, OPS};
use crate::dialogs_gears_links::{GearItem, Link, Links};
use crate::dialogs_gears_quick::QuickGear;
use crate::selection::{AXES, BODIES, CURVES, EDGES, EXTERNAL_POINTS, FACES, POINTS, SKETCH_POINTS, SelInput};

/// Each gear item's colour: its dot on the card, its picked geometry and its outline in the view
/// (an item's index picks one, round the list).
pub(crate) const PALETTE: [egui::Color32; 6] = [
    egui::Color32::from_rgb(70, 140, 220),
    egui::Color32::from_rgb(230, 140, 50),
    egui::Color32::from_rgb(80, 170, 100),
    egui::Color32::from_rgb(190, 90, 170),
    egui::Color32::from_rgb(200, 180, 60),
    egui::Color32::from_rgb(120, 170, 190),
];

/// Item `i`'s colour.
pub(crate) fn item_color(i: usize) -> egui::Color32 {
    PALETTE[i % PALETTE.len()]
}

/// The types in the list, in its order, with their icons. Helical and herringbone teeth are not
/// types of their own: any gear takes them from its Teeth toggle (Straight / Helical /
/// Herringbone).
pub(crate) const TYPES: [(ItemKind, &str); 10] = [
    (ItemKind::Spur, "gear_spur"),
    (ItemKind::Internal, "gear_internal"),
    (ItemKind::Rack, "gear_rack"),
    (ItemKind::Compound, "gear_pair"),
    (ItemKind::Planetary, "gear_planetary"),
    (ItemKind::Bevel, "gear_bevel"),
    (ItemKind::Hypoid, "gear_hypoid"),
    (ItemKind::Worm, "gear_worm"),
    (ItemKind::CrossedHelical, "gear_crossed_helical"),
    (ItemKind::Shaft, "axis_through_cylinder"),
];

/// A type's icon.
pub(crate) fn icon_of(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Helical => "gear_helical",
        ItemKind::Herringbone => "gear_herringbone",
        _ => TYPES.iter().find(|t| t.0 == kind).map_or("gear_generator", |t| t.1),
    }
}

/// A set made before gear items (one type read from a sketch, or picked rows with roles): it
/// opens as it is; OK keeps it, with the output settings changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Legacy {
    /// What it is, in words ("Spur set read from sketch 'Pitch circles'").
    pub what: String,
    /// Whether its circles can be turned into gear items.
    pub convertible: bool,
}

/// A message shown on a gear's card (or above the cards): what is wrong and what to do.
#[derive(Clone, Debug, PartialEq)]
pub struct Msg {
    pub text: String,
    /// An error (nothing can be built) rather than a warning.
    pub error: bool,
}

/// What the dialog asks the app to do once its frame is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Open a sketch for editing (a gear's sketch that isn't fully defined); the dialog comes back
    /// when its editing ends.
    EditSketch(u64),
}

/// A sketch opened from the dialog: when its editing ends, the dialog comes back on it.
#[derive(Clone, Debug, PartialEq)]
pub struct AfterSketch {
    pub sketch: u64,
    /// The sketch has been seen open (its editing has started).
    pub opened: bool,
    /// The sketch's face was gone, so its redefinition was offered instead of the sketch: the
    /// dialog comes back once that closes.
    pub prompted: bool,
    /// The design the dialog was open in (`Session::document_id`): it comes back only there.
    pub document: String,
    /// The dialog's selection rows as they were (Geometry, Targets).
    pub inputs: Vec<Vec<Sel>>,
    pub dialog: Gear,
}

/// The Advanced section's rows: the defaults every gear takes (its `gear.create` key, label,
/// kind, hint, hover text).
pub(crate) const ADVANCED: [(&str, &str, ValueKind, &str, &str); 4] = [
    ("pressure_angle", "Pressure Angle", ValueKind::Angle, "20 deg", "Tooth flank angle. 20° is standard."),
    ("backlash", "Backlash", ValueKind::Length, "0", "Play between meshing teeth, taken from each tooth's thickness."),
    ("tip_round", "Tip Rounding", ValueKind::Unitless, "× module", "Round the tooth tips, as a fraction of the module."),
    ("xy_compensation", "XY Compensation", ValueKind::Length, "0", "Shrink (or grow) every tooth flank for a printer's over-extrusion."),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Gear {
    /// The sketch being edited when the dialog opened (it is finished and kept for Edit Sketch).
    pub sketch: Option<u64>,
    pub(super) quick: Option<Box<QuickGear>>,
    /// Editing this set (its timeline folder): OK updates it.
    pub group: Option<u64>,
    /// The set's request when editing: what the dialog is laid over.
    pub base: Map<String, Value>,
    /// An old set, opened as it is.
    pub legacy: Option<Legacy>,
    /// The gear items, the one picks go to, the type a new one is made as (an index into
    /// [`TYPES`]), and which of the active item's gears its settings show.
    pub items: Vec<GearItem>,
    pub active: Option<usize>,
    pub new_kind: usize,
    pub gear_tab: usize,
    /// The links between the items and the blocks.
    pub links: Links,
    /// The link row under the pointer (lit in the view with its two gears).
    pub link_hovered: Option<Link>,
    /// The item whose card is under the pointer (its geometry lights up).
    pub card_hovered: Option<usize>,
    /// Each item's gear count (worked out once a frame).
    pub gear_counts: Vec<usize>,
    /// The Add Link row: its two gears (indices into the gear list) and its kind (0 mesh, 1 shaft).
    pub link_add: (usize, usize, usize),
    /// The driving item·gear, its input rpm and torque.
    pub drive_item: Option<(usize, usize)>,
    pub rpm: String,
    pub torque: String,
    /// The two gears picked for the ratio calculator, and its last request and readout.
    pub ratio_pick: [Option<(usize, usize)>; 2],
    pub ratio: Option<(String, Result<Vec<String>, String>)>,
    pub assembly: bool,
    /// Teeth from the equations (fitted curves otherwise).
    pub equations: bool,
    /// The Advanced rows, by key, as typed (empty: the default).
    pub values: BTreeMap<String, String>,
    /// What the set does to the Targets bodies (an index into the dialogs' `OPS`), and whether its
    /// keep-out is cut from them (a housing) with what gap.
    pub operation: usize,
    pub cut_keep_out: bool,
    pub keep_out_gap: String,
    /// The saved set's Targets and the bodies its keep-out is cut from (`keep_out_cuts`, which
    /// may name others): kept as saved while the Targets stay as they were.
    pub saved_cuts: Option<(Vec<String>, Vec<String>)>,
    /// Why the last pick was refused, and the item it was for.
    pub refused: Option<(Option<usize>, String)>,
    /// The last request worked out and its summary or the reason it can't be built.
    pub calc: Option<(String, Result<Vec<String>, String>)>,
    /// What the engine and the dialog say of each item (by index), and of the set as a whole.
    pub item_msgs: Vec<Vec<Msg>>,
    pub set_msgs: Vec<Msg>,
    pub notes: Vec<String>,
    /// The results table's rows (one per gear).
    pub results: Vec<[String; 9]>,
    /// The outline drawn over the viewport, by item: polylines in the world.
    pub shape: Vec<(usize, Vec<[f64; 3]>)>,
    /// Each item's picked geometry in the world (a point is a polyline of one point).
    pub picked: Vec<(usize, Vec<[f64; 3]>, String)>,
    /// Each mesh's contact, in the world: a line or (two equal ends) a point.
    pub contacts: Vec<[[f64; 3]; 2]>,
    /// Each gear's side-A arrow (decision 4), in the world, by item.
    pub arrows: Vec<(usize, [[f64; 3]; 2])>,
    /// Whether the last reply gave the outlines and the suggestions itself.
    pub from_engine: (bool, bool),
    pub action: Option<Action>,
    /// What the engine says each gear is built with (side A, bore, hub), and the bore and hub
    /// circles the drawing suggests.
    pub built: Vec<Built>,
    pub details_suggested: Vec<DetailSuggested>,
    /// The housing cutout (`clearance_body`): one body holding the space the drivetrain needs to
    /// turn, with a seat of the bearing at every bearing point; off by default.
    pub cutout: Cutout,
    /// The set's tooth chamfer (`tooth_chamfer`): its size as typed (empty or 0: none) and its
    /// faces (0 both, 1 side A, 2 side B).
    pub chamfer: String,
    pub chamfer_faces: usize,
    /// The cutout's preview: the gears' swept envelopes as rings (drawn translucent) and each
    /// bearing seat as a ring in its gear's colour, in the world, by item.
    pub cutout_rings: Vec<(Option<usize>, Vec<[f64; 3]>)>,
    /// Where the form scrolls to on its next frame: the top (the dialog just opened), or the
    /// active gear's settings (a card just made active).
    pub scroll: Scroll,
    /// The set's request as the dialog first made it when opened on the set (Edit), its numbers as
    /// f64 and without `ui`: an OK with nothing changed since closes without running.
    pub original: Option<Value>,
    /// [`Gear::original`] was tried, on the first request made after opening: a saved set whose
    /// request couldn't be made then (a pick gone) has no baseline, rather than learning one from
    /// a request the user repaired.
    pub original_tried: bool,
    /// The tab the form shows (the row of icon tabs at its top).
    pub tab: Tab,
    /// The Tooth chamfer group is switched on (its size may still be empty: no chamfer).
    pub chamfer_open: bool,
    /// The engine's facts on the set as last worked out: (label, value, unit).
    pub facts: Vec<(String, f64, String)>,
    /// Each link and suggested link as drawn in the view, and each block's shafts.
    pub link_lines: Vec<LinkLine>,
    pub block_shafts: Vec<BlockShaft>,
    /// Each bore the set cuts, in the world: (item, centre, axis, Ø).
    pub bores: Vec<(usize, [f64; 3], [f64; 3], f64)>,
    /// What the dialog was last worked out from, and the `gear.calculate` running for it.
    pub seen: Option<Box<Seen>>,
    pub pending: Pending,
}

/// A link as drawn in the view: from one gear to the other (a mesh through its contact), its
/// label (the ratio, "shaft") where it goes, the block both its gears are in, and whether it is
/// only suggested or wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkLine {
    pub link: Link,
    pub points: Vec<[f64; 3]>,
    pub at: [f64; 3],
    pub label: String,
    pub block: Option<usize>,
    pub suggested: bool,
    pub error: bool,
}

/// Each block's colour: its links and shafts in the view, its dot on the Gears tab.
pub(crate) const BLOCK_PALETTE: [egui::Color32; 4] = [
    egui::Color32::from_rgb(40, 190, 200),
    egui::Color32::from_rgb(235, 90, 120),
    egui::Color32::from_rgb(150, 120, 230),
    egui::Color32::from_rgb(120, 200, 70),
];

/// Block `k`'s colour.
pub(crate) fn block_color(k: usize) -> egui::Color32 {
    BLOCK_PALETTE[k % BLOCK_PALETTE.len()]
}

/// The form's tabs, in the order of the tab row. Gears holds the cards and the selected gear's
/// size; Teeth and Shafts show the selected gear's tooth and shaft settings beside the set's own;
/// Motion the links, the drive and ratios; Housing the cutout and the output; Differential (only
/// while a ring gear carries one) the differential; Results what the set came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Gears,
    Teeth,
    Shafts,
    Motion,
    Housing,
    Differential,
    Results,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Gears, Tab::Teeth, Tab::Shafts, Tab::Motion, Tab::Housing, Tab::Differential, Tab::Results];

    /// Its name (the heading under the tab row, and its hover text's first line).
    pub fn label(self) -> &'static str {
        match self {
            Tab::Gears => "Gears",
            Tab::Teeth => "Teeth",
            Tab::Shafts => "Shafts & Bores",
            Tab::Motion => "Links & Motion",
            Tab::Housing => "Housing & Output",
            Tab::Differential => "Differential",
            Tab::Results => "Results",
        }
    }

    /// Its stable key: the tab's handle is `gear:tab:<key>`.
    pub fn key(self) -> &'static str {
        match self {
            Tab::Gears => "gears",
            Tab::Teeth => "teeth",
            Tab::Shafts => "shafts",
            Tab::Motion => "motion",
            Tab::Housing => "housing",
            Tab::Differential => "differential",
            Tab::Results => "results",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Tab::Gears => "gear_generator",
            Tab::Teeth => "gear_helical",
            Tab::Shafts => "gear_bearing_seat",
            Tab::Motion => "motion_link",
            Tab::Housing => "gear_housing_cutout",
            Tab::Differential => "gear_differential",
            Tab::Results => "list",
        }
    }

    /// What it holds (its hover text).
    pub fn tip(self) -> &'static str {
        match self {
            Tab::Gears => {
                "Gears: the type, New gear, a card per gear with its picks, the blocks (gears sharing a module, shaft Ø and more), and the selected gear's size and face."
            }
            Tab::Teeth => "Teeth: the selected gear's helix or spiral and profile shift, and the tooth form and chamfer of every gear.",
            Tab::Shafts => {
                "Shafts & Bores: the shafts (solid rods along an axis) the set makes and their bearing points; each gear's bore (the hole through it) and where it comes from; the selected gear's bore and hub."
            }
            Tab::Motion => {
                "Links & Motion: meshes and shared shafts (drawn in the view; hover a row to light it), the suggested links, the driver, rpm and torque, and the ratio between two gears."
            }
            Tab::Housing => "Housing & Output: the housing cutout with its bearing seats, the operation, Targets, keep-out and assembly.",
            Tab::Differential => "Differential: the differential carried by a ring gear (its style, pinions, module and half-shafts) and its facts.",
            Tab::Results => "Results: each gear's teeth, module, speed and torque, the planner's facts and notes, and every warning.",
        }
    }
}

/// The tabs shown: Differential only while a gear carries a differential (and the engine takes
/// one).
pub(crate) fn tabs(k: &Gear) -> Vec<Tab> {
    let diff = differential_supported() && k.items.iter().any(|it| it.diff.is_some());
    Tab::ALL.into_iter().filter(|t| *t != Tab::Differential || diff).collect()
}

/// The tab shown: the one chosen, or Gears when that one is gone (a differential switched off).
pub(crate) fn shown_tab(k: &Gear) -> Tab {
    if tabs(k).contains(&k.tab) { k.tab } else { Tab::Gears }
}

#[cfg(test)]
thread_local! {
    /// Tests: whether the engine takes a differential, in place of asking it.
    pub(crate) static DIFF_SUPPORTED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the engine takes an item's `differential` (its schema refuses keys it doesn't know):
/// the bevel and hypoid gears' Differential toggle and tab show only then.
pub fn differential_supported() -> bool {
    #[cfg(test)]
    if let Some(v) = DIFF_SUPPORTED.with(std::cell::Cell::get) {
        return v;
    }
    static KNOWN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *KNOWN.get_or_init(|| {
        serde_json::from_value::<solidcraft_engine::schema::gear::GearItemParams>(json!({"type": "hypoid", "differential": {"style": "open"}}))
            .is_ok()
    })
}

/// The gear items a differential can ride on: bevel and hypoid pairs (in the ring gear).
pub(crate) fn takes_differential(kind: ItemKind) -> bool {
    matches!(kind, ItemKind::Bevel | ItemKind::Hypoid)
}

/// The item the Differential tab shows: the selected gear when it carries one, else the first
/// that does.
pub(crate) fn diff_item(k: &Gear) -> Option<usize> {
    let has = |i: usize| k.items.get(i).is_some_and(|it| it.diff.is_some());
    k.active.filter(|a| has(*a)).or_else(|| (0..k.items.len()).find(|i| has(*i)))
}

/// The engine's facts of a calculate reply.
pub(crate) fn facts_of(r: &Value) -> Vec<(String, f64, String)> {
    r.get("facts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some((f.get("label")?.as_str()?.to_string(), f.get("value")?.as_f64()?, f.get("unit").and_then(Value::as_str).unwrap_or("").to_string()))
        })
        .collect()
}

/// Where the form scrolls to on its next frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scroll {
    #[default]
    None,
    Top,
    Settings,
}

/// A request as compared for "nothing changed": numbers as f64, `ui`, `group` and `reset` left out.
pub(crate) fn comparable(v: &Value) -> Value {
    fn norm(v: &Value) -> Value {
        match v {
            Value::Number(n) => n.as_f64().map_or(Value::Null, |f| json!(f)),
            Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
            Value::Object(o) => Value::Object(
                o.iter()
                    .filter(|(k, v)| !matches!(k.as_str(), "ui" | "group" | "reset") && !v.is_null())
                    .map(|(k, v)| (k.clone(), norm(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    norm(v)
}

/// `tooth_chamfer.faces` by the dialog's choice: Both, Side A, Side B.
pub const CHAMFER_FACES: [&str; 3] = ["both", "a", "b"];

/// A fix a refusal names ("These would work: module 1.5 (…), Gear B with 11 teeth (…)"), as one
/// click on the card: the module on the gears, or a gear's tooth count.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    Module(f64),
    Teeth { item: usize, gear: usize, teeth: u32 },
}

impl Fix {
    pub fn label(&self, k: &Gear) -> String {
        match self {
            Fix::Module(m) => format!("Use module {}", fmt(*m)),
            Fix::Teeth { item, gear, teeth } => format!("Use {teeth} teeth on {}", k.gear_name((*item, *gear))),
        }
    }
}

/// The fixes a message suggests, in its order (at most four).
pub(crate) fn fixes_in(k: &Gear, text: &str) -> Vec<Fix> {
    let Some(at) = text.find("These would work:") else { return Vec::new() };
    let mut out = Vec::new();
    let rest = &text[at + "These would work:".len()..];
    // The ideas, split at the commas outside brackets.
    let (mut depth, mut start, mut parts) = (0i32, 0usize, Vec::new());
    for (k2, c) in rest.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&rest[start..k2]);
                start = k2 + 1;
            }
            _ => {}
        }
    }
    parts.push(&rest[start..]);
    for p in parts {
        let p = p.trim();
        if let Some(m) = p.strip_prefix("module ").and_then(|r| r.split_whitespace().next()).and_then(|v| v.parse::<f64>().ok()) {
            out.push(Fix::Module(m));
        } else if let Some(w) = p.find(" with ") {
            let who = p[..w].trim().trim_start_matches("Gear ").trim();
            let teeth = p[w + 6..].split_whitespace().next().and_then(|v| v.parse::<u32>().ok());
            let gear = (0..k.items.len())
                .flat_map(|i| (0..k.gear_counts.get(i).copied().unwrap_or(1).max(1)).map(move |g| (i, g)))
                .find(|r| k.gear_name(*r).replace(' ', "") == who.replace(' ', ""));
            if let (Some((item, gear)), Some(teeth)) = (gear, teeth) {
                out.push(Fix::Teeth { item, gear, teeth });
            }
        }
        if out.len() == 4 {
            break;
        }
    }
    out
}

/// Applies a fix: the module typed on item `on`'s gears (its mates follow), or the tooth count.
pub(crate) fn apply_fix(k: &mut Gear, on: usize, fix: &Fix, inputs: &[SelInput]) {
    match fix {
        Fix::Module(m) => {
            let n = k.gear_counts.get(on).copied().unwrap_or(1).max(1);
            if let Some(it) = k.items.get_mut(on) {
                for s in it.settings_mut(n).iter_mut() {
                    s.by_teeth = false;
                    s.module = format!("{} mm", fmt(*m));
                }
            }
        }
        Fix::Teeth { item, gear, teeth } => {
            let n = k.gear_counts.get(*item).copied().unwrap_or(1).max(1);
            if let Some(s) = k.items.get_mut(*item).and_then(|it| it.settings_mut(n).get_mut(*gear)) {
                s.by_teeth = true;
                s.teeth = teeth.to_string();
            }
        }
    }
    k.calc = None;
    let _ = inputs;
}

/// The housing cutout's settings as typed (empty: the default).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cutout {
    pub on: bool,
    /// An index into `hub::BEARINGS`; one past the last: a custom size.
    pub bearing: usize,
    pub od: String,
    pub width: String,
    pub bore: String,
    pub radial: String,
    pub axial: String,
    pub fit: String,
    pub run_on: String,
}

impl Cutout {
    /// The bearing chosen: its name, bore, OD and width (a custom one as typed, 0 where empty).
    pub fn bearing_size(&self, app: &SolveApp) -> Option<(String, f64, f64, f64)> {
        match solidcraft_gear::hub::BEARINGS.get(self.bearing) {
            Some(b) => Some((b.0.to_string(), b.1, b.2, b.3)),
            None => {
                let n = |t: &str| number(app, t, ValueKind::Length, "bearing").ok().flatten();
                Some(("custom".into(), n(&self.bore).unwrap_or(0.0), n(&self.od)?, n(&self.width)?))
            }
        }
    }

    /// The `clearance_body` parameters: the bearing only when `points` (the bearing points
    /// picked) is over 0, since a bearing with no seat makes nothing (the 608 a cutout starts
    /// with is no choice of the user's).
    fn params(&self, app: &SolveApp, points: usize) -> Result<Value, String> {
        let mut c = Map::new();
        for (key, text, what) in [
            ("radial", &self.radial, "Radial gap"),
            ("axial", &self.axial, "Axial gap"),
            ("bearing_fit", &self.fit, "Seat fit"),
            ("shaft_extension", &self.run_on, "Shaft run-on"),
        ] {
            if let Some(v) = number(app, text, ValueKind::Length, what)? {
                c.insert(key.into(), json!(v));
            }
        }
        match solidcraft_gear::hub::BEARINGS.get(self.bearing) {
            _ if points == 0 => {}
            Some(b) => {
                c.insert("bearing".into(), json!(b.0));
            }
            None => {
                let od = number(app, &self.od, ValueKind::Length, "Bearing OD")?.ok_or("Housing cutout: type the custom bearing's OD and width")?;
                let width = number(app, &self.width, ValueKind::Length, "Bearing width")?.ok_or("Housing cutout: type the custom bearing's width")?;
                let mut b = json!({"od": od, "width": width});
                if let Some(bore) = number(app, &self.bore, ValueKind::Length, "Bearing bore")? {
                    b["bore"] = json!(bore);
                }
                c.insert("bearing".into(), b);
            }
        }
        Ok(Value::Object(c))
    }

    /// The settings a set's `clearance_body` was made with.
    fn of(v: Option<&Value>) -> Cutout {
        let mut c = Cutout { bearing: default_bearing(), ..Cutout::default() };
        let Some(v) = v.filter(|v| v.is_object()) else { return c };
        c.on = true;
        let mm = |k: &str| v.get(k).and_then(Value::as_f64).map(|x| shown(x, ValueKind::Length)).unwrap_or_default();
        (c.radial, c.axial, c.fit, c.run_on) = (mm("radial"), mm("axial"), mm("bearing_fit"), mm("shaft_extension"));
        match v.get("bearing") {
            Some(Value::String(n)) => c.bearing = solidcraft_gear::hub::BEARINGS.iter().position(|b| b.0 == n.as_str()).unwrap_or(c.bearing),
            Some(b @ Value::Object(_)) => {
                c.bearing = solidcraft_gear::hub::BEARINGS.len();
                let b_mm = |k: &str| b.get(k).and_then(Value::as_f64).map(|x| shown(x, ValueKind::Length)).unwrap_or_default();
                (c.od, c.width, c.bore) = (b_mm("od"), b_mm("width"), b_mm("bore"));
            }
            _ => {}
        }
        c
    }
}

/// The bearing a new cutout starts with: a 608.
fn default_bearing() -> usize {
    solidcraft_gear::hub::BEARINGS.iter().position(|b| b.0 == "608").unwrap_or(0)
}

/// One gear as the engine plans it (`gear.calculate`'s `gears[]`): its side A (unit, world) and
/// its bore and hub diameters (mm).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Built {
    pub item: usize,
    pub gear: usize,
    pub side_a: Option<[f64; 3]>,
    pub bore: Option<f64>,
    pub hub: Option<f64>,
}

/// A bore or hub circle the drawing suggests for a gear (`detail_suggestions[]`): a circle
/// concentric with its pitch circle, inside it, that nothing picks.
#[derive(Clone, Debug, PartialEq)]
pub struct DetailSuggested {
    pub item: usize,
    pub gear: usize,
    pub hub: bool,
    pub sel: Sel,
    pub diameter: f64,
}

/// `gear.calculate`'s per-gear side A, bore and hub.
pub(crate) fn built_of(r: &Value) -> Vec<Built> {
    let p3 = |v: Option<&Value>| -> Option<[f64; 3]> {
        let a = v?.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    };
    r.get("gears")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| {
            Some(Built {
                item: g.get("item").and_then(crate::dialogs_gears_links::item_index)?,
                gear: g.get("gear").and_then(Value::as_u64).unwrap_or(0) as usize,
                side_a: p3(g.get("side_a")),
                bore: g.get("bore").and_then(Value::as_f64),
                hub: g.get("hub").and_then(Value::as_f64),
            })
        })
        .collect()
}

/// `gear.calculate`'s `detail_suggestions`.
pub(crate) fn details_suggested_of(r: &Value) -> Vec<DetailSuggested> {
    r.get("detail_suggestions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|d| {
            Some(DetailSuggested {
                item: d.get("item").and_then(crate::dialogs_gears_links::item_index)?,
                gear: d.get("gear").and_then(Value::as_u64).unwrap_or(0) as usize,
                hub: d.get("slot").and_then(Value::as_str) == Some("hub"),
                sel: Sel::SketchCurve { id: d.get("curve")?.as_str()?.to_string(), sketch: Some(d.get("sketch")?.as_u64()?) },
                diameter: d.get("diameter").and_then(Value::as_f64)?,
            })
        })
        .collect()
}

/// The drawing's bore and hub circles taken by themselves (the sketch defines the details): every
/// circle the engine suggests for a gear made in this dialog, unless taken out by hand. True when
/// one was taken (the set is worked out again).
pub(crate) fn auto_details(app: &SolveApp, k: &mut Gear, inputs: &mut [SelInput]) -> bool {
    let mut took = false;
    for d in k.details_suggested.clone() {
        let Some(it) = k.items.get_mut(d.item) else { continue };
        if !it.auto_details || it.dropped.contains(&d.sel) {
            continue;
        }
        took |= matches!(it.take_detail(app, &d.sel), Some(Ok(())));
    }
    if took {
        k.calc = None;
        if let (Some(a), Some(input)) = (k.active.filter(|a| *a < k.items.len()), inputs.first_mut()) {
            input.items = k.items[a].all_picks();
        }
    }
    took
}

/// A bore or hub circle taken out by hand (its × on the card): kept out from then on.
pub(crate) fn drop_detail(k: &mut Gear, item: usize, sel: &Sel, inputs: &mut [SelInput]) {
    let Some(it) = k.items.get_mut(item) else { return };
    it.details.retain(|(s, _)| s != sel);
    if !it.dropped.contains(sel) {
        it.dropped.push(sel.clone());
    }
    k.calc = None;
    if k.active == Some(item)
        && let Some(input) = inputs.first_mut()
    {
        input.items = k.items[item].all_picks();
    }
}

/// A suggested bore or hub circle taken (its Use button): into its gear's item.
pub(crate) fn use_detail(app: &SolveApp, k: &mut Gear, d: &DetailSuggested, inputs: &mut [SelInput]) {
    let Some(it) = k.items.get_mut(d.item) else { return };
    if let Some(Err(e)) = it.take_detail(app, &d.sel) {
        k.refused = Some((Some(d.item), e));
    }
    k.calc = None;
    if k.active == Some(d.item)
        && let Some(input) = inputs.first_mut()
    {
        input.items = k.items[d.item].all_picks();
    }
}

impl Gear {
    pub fn title(&self) -> &'static str {
        "GEARS"
    }

    /// No kernel preview: the teeth are solved on OK only (the viewport shows the outline).
    pub fn previews(&self) -> bool {
        false
    }

    /// OK computes the set beside the window, the dialog saying so until it is in: a
    /// drivetrain's teeth take seconds, and the window keeps drawing meanwhile.
    pub fn computes_off_thread(&self) -> bool {
        true
    }

    /// The type a new gear is made as.
    pub fn new_type(&self) -> ItemKind {
        TYPES.get(self.new_kind).map_or(ItemKind::Spur, |t| t.0)
    }

    /// Every gear of every item, in order: (item, gear).
    pub fn all_gears(&self) -> Vec<(usize, usize)> {
        self.gear_counts.iter().enumerate().flat_map(|(i, n)| (0..*n).map(move |g| (i, g))).collect()
    }

    /// A gear's short name: "A" for an item of one gear, "B2" for a compound's second, "C sun"
    /// for a planetary set's sun.
    pub fn gear_name(&self, (item, gear): (usize, usize)) -> String {
        let id = crate::dialogs_gears_links::item_id(item);
        let n = self.gear_counts.get(item).copied().unwrap_or(1);
        match self.items.get(item).map(|it| it.kind).and_then(|k| crate::dialogs_gears_items::gear_part(k, gear)) {
            Some(part) => format!("{id} {part}"),
            None if n <= 1 => id,
            None => format!("{id}{}", gear + 1),
        }
    }
}

fn new(sketch: Option<u64>) -> Gear {
    Gear {
        sketch,
        quick: None,
        group: None,
        base: Map::new(),
        legacy: None,
        items: Vec::new(),
        active: None,
        new_kind: 0,
        gear_tab: 0,
        links: Links::default(),
        link_hovered: None,
        card_hovered: None,
        gear_counts: Vec::new(),
        link_add: (0, 0, 1),
        drive_item: None,
        rpm: String::new(),
        torque: String::new(),
        ratio_pick: [None; 2],
        ratio: None,
        assembly: true,
        equations: false,
        values: BTreeMap::new(),
        operation: 0,
        cut_keep_out: false,
        saved_cuts: None,
        keep_out_gap: String::new(),
        refused: None,
        calc: None,
        item_msgs: Vec::new(),
        set_msgs: Vec::new(),
        notes: Vec::new(),
        results: Vec::new(),
        shape: Vec::new(),
        picked: Vec::new(),
        contacts: Vec::new(),
        arrows: Vec::new(),
        from_engine: (false, false),
        action: None,
        built: Vec::new(),
        details_suggested: Vec::new(),
        cutout: Cutout { bearing: default_bearing(), ..Cutout::default() },
        chamfer: String::new(),
        chamfer_faces: 0,
        cutout_rings: Vec::new(),
        scroll: Scroll::Top,
        original: None,
        original_tried: false,
        tab: Tab::Gears,
        chamfer_open: false,
        facts: Vec::new(),
        link_lines: Vec::new(),
        block_shafts: Vec::new(),
        bores: Vec::new(),
        seen: None,
        pending: Pending::default(),
    }
}

/// What the Geometry input picks: sketch curves, the points of every shown sketch (with their
/// sketch: `POINTS` offers them, `EXTERNAL_POINTS` names their sketch), model edges, faces and
/// axes. Points are offered before curves, so a bearing point or a bevel's apex wins over the
/// line it lies on ([`takes_point_hit`] keeps only points on a line).
pub(crate) const GEOMETRY: crate::selection::Accept = CURVES | POINTS | EXTERNAL_POINTS | SKETCH_POINTS | EDGES | FACES | AXES;

/// Whether a click on sketch point `id` of `sketch` is a pick for the Gears dialog: only a point
/// on a line of its sketch (a bearing point, a line's end such as a bevel's apex) is, so a circle's
/// centre or a free point under the pointer doesn't take a click meant for a curve.
pub(crate) fn takes_point_hit(s: &solidcraft_engine::Session, sketch: u64, id: &str) -> bool {
    use solidcraft_engine::geom::prelude::*;
    use solidcraft_engine::sketch::CurveKind;
    let st = crate::open_meshing::session_world(s);
    let Some(ss) = st.sketch(sketch) else { return false };
    let sk = &ss.sketch;
    let Some(i) = sk.point_index(id) else { return false };
    let Some(p) = sk.point(i) else { return false };
    sk.curves.iter().any(|c| match c.kind {
        CurveKind::Line { a, b } => {
            if a == i || b == i {
                return true;
            }
            let (Some(pa), Some(pb)) = (sk.point(a), sk.point(b)) else { return false };
            let len = pa.dist(pb);
            len > 1e-9 && cad_values::Seg2::Line { a: pa, b: pb }.distance_to(p) <= 1e-6 * (1.0 + len)
        }
        _ => false,
    })
}

/// The pick input (sketch circles, lines and points, 3D ones too, model edges, faces and axes:
/// the active gear's picks) and the bodies the set's operation and keep-out act on.
fn inputs() -> Vec<SelInput> {
    vec![SelInput::new("Geometry", GEOMETRY, true), SelInput::new("Targets", BODIES, true)]
}

/// The dialog for `gear.create`.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id != "gear.create" {
        return None;
    }
    // A set selected (one of its bodies, its feature, a component or occurrence of its
    // assembly): the dialog on that set.
    if let Some(set) = selected_set(app) {
        let mut inputs = inputs();
        inputs[1].items = targets_of(&set);
        return Some((Kind::Gears(Box::new(for_set(&set))), inputs));
    }
    let g = match app.gear_after_sketch.as_ref().filter(|after| after.document == app.session.document_id) {
        Some(after) => Gear { calc: None, action: None, ..after.dialog.clone() },
        None => {
            let mut g = new(app.session.active_sketch);
            // Keep the default sketch workflow in designs with a drawing to work from.
            let has_sketch = app.session.doc.features.iter().any(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. }));
            if g.sketch.is_none() && !has_sketch && app.session.selection.is_empty() {
                g.quick = Some(Box::default());
            }
            g
        }
    };
    Some((Kind::Gears(Box::new(g)), inputs()))
}

/// The gear set the selection or the timeline's picked folder stands for, if any.
fn selected_set(app: &SolveApp) -> Option<solidcraft_engine::schema::gear::GearSet> {
    if let Some(set) = solidcraft_engine::gear_selected_set(&app.session) {
        return Some(set);
    }
    let sets = solidcraft_engine::gear_sets(&app.session);
    // A gear's component active (a double-click on it used to activate it) and nothing else
    // picked: that gear's set.
    if app.session.active_component != 0 && app.session.selection.is_empty() && app.tree.picked_timeline_groups.is_empty() {
        let st = crate::open_meshing::session_world(&app.session);
        if let Some(set) = sets.iter().find(|s| s.bodies.iter().any(|b| st.body(b).is_some_and(|x| x.component == app.session.active_component))) {
            return Some(set.clone());
        }
    }
    // A set's timeline folder or feature picked in the timeline (not a model selection).
    app.tree.picked_timeline_groups.iter().find_map(|id| sets.iter().find(|set| owns(set, *id)).cloned())
}

/// Whether a timeline folder or feature is a gear set (Edit Gears opens the dialog on it).
pub fn is_set(app: &SolveApp, group: u64) -> bool {
    solidcraft_engine::gear_sets(&app.session).iter().any(|set| owns(set, group))
}

/// The gear set a feature belongs to: the set's own folder or Gears feature, or a feature the set
/// made (a gear's body, inside its folder).
pub fn set_of_feature(app: &SolveApp, id: u64) -> Option<u64> {
    let sets = solidcraft_engine::gear_sets(&app.session);
    // A feature in a set's timeline folder (the assembly's body transfers, joints' features).
    let folder = |set: &solidcraft_engine::schema::gear::GearSet| {
        app.session.doc.timeline_groups.iter().any(|g| (g.id == set.group || Some(g.id) == set.feature) && g.features.contains(&id))
    };
    sets.into_iter().find(|set| owns(set, id) || set.features.contains(&id) || folder(set)).map(|set| set.group)
}

/// A double-click on a body in the view (on its face `face`: its index and the point clicked): a
/// gear of a set opens the Gears dialog on that set (in an assembly set the gear is a component,
/// which a double-click would otherwise activate). A face a feature outside the set made (a fillet
/// on a gear) is left to that feature's editor. True when it opened the set.
pub fn double_click_body(app: &mut SolveApp, body: &str, face: Option<(usize, solidcore_record::Vec3)>) -> bool {
    let Some(set) = solidcraft_engine::gear_sets(&app.session).into_iter().find(|set| set.bodies.iter().any(|b| b == body)) else { return false };
    if let Some((index, point)) = face
        && let Some(made_by) = crate::dialogs::feature_of_face(&app.session, body, index, point)
        && set_of_feature(app, made_by) != Some(set.group)
    {
        return false;
    }
    if let Err(why) = open_set(app, set.group) {
        app.set_status(why, true);
    }
    true
}

/// Whether `id` is the set's timeline folder or its Gears feature (the two ids differ).
fn owns(set: &solidcraft_engine::schema::gear::GearSet, id: u64) -> bool {
    set.group == id || set.feature == Some(id)
}

fn targets_of(set: &solidcraft_engine::schema::gear::GearSet) -> Vec<Sel> {
    set.request
        .get("targets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| Sel::Body { name: name.to_string() })
        .collect()
}

/// Opens the dialog on the gear set of a timeline folder, its Gears feature or a feature it made.
pub fn open_set(app: &mut SolveApp, group: u64) -> Result<(), String> {
    let sets = solidcraft_engine::gear_sets(&app.session);
    let set = sets.iter().find(|set| owns(set, group) || set.features.contains(&group)).ok_or_else(|| "That is not a gear set".to_string())?;
    let mut g = for_set(set);
    // A gear whose pick is gone opens active, so the status line asks for its replacement.
    g.active = g.items.iter().position(|it| !it.missing(app).is_empty());
    // The Geometry input holds the active gear's picks (as [`make_active`] does), so the first
    // sync keeps the picks that still read; with no gear active it is empty.
    let geometry = g.active.and_then(|a| g.items.get(a)).map(GearItem::all_picks).unwrap_or_default();
    let targets = targets_of(set);
    crate::dialogs::cancel(app);
    app.dialog = None;
    app.start("gear.create");
    match app.dialog.as_mut() {
        Some(d) if matches!(d.kind, Kind::Gears(_)) => {
            d.kind = Kind::Gears(Box::new(g));
            if let Some(input) = d.inputs.get_mut(1) {
                input.items = targets;
            }
            if let Some(input) = d.inputs.first_mut() {
                input.items = geometry;
            }
            d.active = 0;
            Ok(())
        }
        _ => Err("The Gears dialog could not open (finish what is open first)".into()),
    }
}

/// A number as a field shows it.
pub(crate) fn fmt(v: f64) -> String {
    let r = (v * 1e4).round() / 1e4;
    let s = format!("{r:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A saved value as a field shows it again for editing: [`fmt`]'s four decimals where they read
/// back as the value, else every digit it needs ("0.00004"), so an edit of another field doesn't
/// send it rounded.
pub(crate) fn fmt_edit(v: f64) -> String {
    let s = fmt(v);
    match s.parse::<f64>() {
        Ok(r) if (r - v).abs() <= 1e-12 * v.abs().max(1.0) => s,
        _ => v.to_string(),
    }
}

fn shown(v: f64, kind: ValueKind) -> String {
    match kind {
        ValueKind::Length => format!("{} mm", fmt_edit(v)),
        ValueKind::Angle => format!("{} deg", fmt_edit(v)),
        _ => fmt_edit(v),
    }
}

/// The dialog on a set, with what it was made with: its items, links, blocks, drive and output
/// settings; a set made before gear items opens as it is ([`Legacy`]).
pub fn for_set(set: &solidcraft_engine::schema::gear::GearSet) -> Gear {
    let mut r = set.request.as_object().cloned().unwrap_or_default();
    let ui = r.remove("ui");
    crate::dialogs_gears_items::positional_ids(&mut r);
    let mut g = new(set.sketch);
    g.group = Some(set.group);
    if let Some(q) = QuickGear::restored(&set.request) {
        g.quick = Some(Box::new(q));
        g.original = Some(comparable(&set.request));
        g.base = r;
        return g;
    }
    g.assembly = r.get("assembly").and_then(Value::as_bool) == Some(true);
    g.equations = r.get("tooth_curves").and_then(Value::as_str) == Some("equations");
    for (key, _, kind, _, _) in ADVANCED {
        if let Some(v) = r.get(key).and_then(Value::as_f64) {
            g.values.insert(key.to_string(), shown(v, kind));
        }
    }
    g.operation = r.get("operation").and_then(Value::as_str).and_then(|o| OPS.iter().position(|x| *x == o)).unwrap_or(0);
    g.cut_keep_out = r.get("keep_out_cuts").and_then(Value::as_array).is_some_and(|a| !a.is_empty());
    let names = |key: &str| -> Vec<String> {
        r.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
    };
    g.saved_cuts = g.cut_keep_out.then(|| (names("targets"), names("keep_out_cuts")));
    g.cutout = Cutout::of(r.get("clearance_body"));
    if let Some(c) = r.get("tooth_chamfer") {
        g.chamfer = c.get("size").and_then(Value::as_f64).filter(|v| *v > 0.0).map(|v| shown(v, ValueKind::Length)).unwrap_or_default();
        g.chamfer_faces = CHAMFER_FACES.iter().position(|f| Some(*f) == c.get("faces").and_then(Value::as_str)).unwrap_or(0);
    }
    g.chamfer_open = !g.chamfer.is_empty();
    g.keep_out_gap = r.get("keep_out_gap").and_then(Value::as_f64).map(|v| shown(v, ValueKind::Length)).unwrap_or_default();
    if r.get("items").is_some_and(Value::is_array) {
        g.items = crate::dialogs_gears_items::items_of(&r, ui.as_ref(), &mut g.links);
        if let Some(d) = r.get("drive") {
            let item = d.get("item").and_then(crate::dialogs_gears_links::item_index);
            g.drive_item = item.map(|i| (i, d.get("gear").and_then(Value::as_u64).unwrap_or(0) as usize));
            g.rpm = d.get("rpm").and_then(Value::as_f64).map(fmt).unwrap_or_default();
            g.torque = d.get("torque").and_then(Value::as_f64).map(fmt).unwrap_or_default();
        }
        // The type list starts on the first gear's type.
        g.new_kind = g.items.first().and_then(|it| TYPES.iter().position(|t| t.0 == it.kind)).unwrap_or(0);
    } else {
        g.legacy = Some(legacy_of(&r));
    }
    g.base = r;
    g
}

/// What an old set is, in words, and whether its circles can be made gear items.
fn legacy_of(r: &Map<String, Value>) -> Legacy {
    let ty = r.get("type").and_then(Value::as_str).unwrap_or("spur");
    let label = solidcraft_gear::plan::Kind::ALL.iter().find(|k| k.name() == ty).map_or_else(|| ty.replace('_', " "), |k| k.label().to_string());
    let rows = r.get("selection").and_then(Value::as_array).map_or(0, Vec::len);
    let what = if rows > 0 { format!("{label} set from {rows} picked rows") } else { format!("{label} set read from one sketch") };
    let convertible = rows > 0 || matches!(ty, "spur" | "helical" | "herringbone" | "pair" | "internal" | "planetary" | "train");
    Legacy { what, convertible }
}

/// An old set's circles made gear items (each circle a gear of the set's tooth style; a ring set
/// a Ring Gear item, a planetary set a Planetary item), so it can be edited the new way. Returns
/// how many gears were made, or why none could be.
pub fn convert_legacy(app: &SolveApp, k: &mut Gear) -> Result<usize, String> {
    let r = &k.base;
    let ty = r.get("type").and_then(Value::as_str).unwrap_or("spur");
    let helix = r.get("helix_angle").and_then(Value::as_f64).unwrap_or(0.0);
    let style = match ty {
        "helical" => ItemKind::Helical,
        "herringbone" => ItemKind::Herringbone,
        _ if r.get("herringbone").and_then(Value::as_bool) == Some(true) => ItemKind::Herringbone,
        _ if helix.abs() > 1e-9 => ItemKind::Helical,
        _ => ItemKind::Spur,
    };
    // The circles: the picked rows that are gears, else every circle of the set's sketch.
    let mut circles: Vec<(Sel, ItemKind)> = Vec::new();
    if let Some(rows) = r.get("selection").and_then(Value::as_array) {
        for row in rows {
            let (Some(sketch), Some(curve)) = (row.get("sketch").and_then(Value::as_u64), row.get("curve").and_then(Value::as_str)) else { continue };
            let kind = match row.get("role").and_then(Value::as_str).unwrap_or("auto") {
                "auto" | "spur" => style,
                "helical" => ItemKind::Helical,
                "herringbone" => ItemKind::Herringbone,
                "internal" => ItemKind::Internal,
                _ => continue,
            };
            circles.push((Sel::SketchCurve { id: curve.to_string(), sketch: Some(sketch) }, kind));
        }
    } else if let Some(sketch) = r.get("sketch").and_then(Value::as_u64).or(k.sketch) {
        let gs = solidcraft_engine::gear_sketch(&app.session, sketch).map_err(|e| e.to_string())?;
        circles = gs.circles.iter().map(|(id, _)| (Sel::SketchCurve { id: id.clone(), sketch: Some(sketch) }, style)).collect();
    }
    let circles: Vec<(Sel, ItemKind, f64)> = circles
        .into_iter()
        .filter_map(|(s, kind)| match thing_of(app, &s)? {
            gi::Thing::Circle { radius, .. } => Some((s, kind, radius)),
            _ => None,
        })
        .collect();
    if circles.is_empty() {
        return Err("No circles found to turn into gears: make the gears again with New gear".into());
    }
    let mut items: Vec<GearItem> = Vec::new();
    match ty {
        // One set round one centre: the largest circle is the ring.
        "planetary" | "internal" => {
            let mut sorted = circles.clone();
            sorted.sort_by(|a, b| b.2.total_cmp(&a.2));
            let kind = if ty == "planetary" { ItemKind::Planetary } else { ItemKind::Internal };
            let mut it = GearItem::new(kind);
            for (s, _, _) in &sorted {
                if it.refusal(app, s, &[]).is_none() {
                    it.picks.push(s.clone());
                }
            }
            items.push(it);
        }
        _ => {
            for (s, kind, _) in circles {
                items.push(GearItem { picks: vec![s], ..GearItem::new(kind) });
            }
        }
    }
    let n = items.len();
    k.links = Links::default();
    k.items = items;
    k.legacy = None;
    k.active = None;
    k.calc = None;
    Ok(n)
}

/// The gear crate's world description of `sel` (see [`thing_of`]), for a projected copy the
/// geometry it was projected from.
fn source_of(app: &SolveApp, sel: &Sel) -> Option<Sel> {
    use solidcraft_engine::sketch::LinkSource;
    let state = crate::open_meshing::session_world(&app.session);
    let mut at = sel.clone();
    let mut found = None;
    for _ in 0..4 {
        let (sketch, id, curve) = match &at {
            Sel::SketchCurve { id, sketch } => (sketch.or(app.session.active_sketch)?, id.clone(), true),
            Sel::ExternalSketchCurve { sketch, id } => (*sketch, id.clone(), true),
            Sel::ExternalSketchPoint { sketch, id } => (*sketch, id.clone(), false),
            Sel::SketchPoint { id } => (app.session.active_sketch?, id.clone(), false),
            _ => break,
        };
        let Some(ss) = state.sketch(sketch) else { break };
        let link = if curve {
            ss.sketch.curves.iter().find(|c| c.id == id).and_then(|c| c.link.clone())
        } else {
            ss.sketch.points.iter().find(|p| p.id == id).and_then(|p| p.link.clone())
        };
        let Some(link) = link.and_then(|l| ss.sketch.link(&l)) else { break };
        let next = match &link.source {
            LinkSource::SketchCurve { sketch, curve } => Sel::SketchCurve { id: curve.clone(), sketch: Some(*sketch) },
            LinkSource::SketchPoint { sketch, point } => Sel::ExternalSketchPoint { sketch: *sketch, id: point.clone() },
            _ => break,
        };
        found = Some(next.clone());
        at = next;
    }
    found
}

/// `sel` as a `selection` locator (for the items' components).
pub(crate) fn locate(app: &SolveApp, sel: &Sel) -> Option<Value> {
    let src = source_of(app, sel);
    let x = src.as_ref().unwrap_or(sel);
    let v = |p: cad_values::Vec3| json!([p.x, p.y, p.z]);
    match x {
        Sel::SketchCurve { id, sketch } => {
            let sk = sketch.or(app.session.active_sketch).or_else(|| crate::dialogs::picks_sketch(app, std::slice::from_ref(x), None))?;
            Some(json!({"sketch": sk, "curve": id}))
        }
        Sel::ExternalSketchCurve { sketch, id } => Some(json!({"sketch": sketch, "curve": id})),
        Sel::ExternalSketchPoint { sketch, id } => Some(json!({"sketch": sketch, "point": id})),
        Sel::SketchPoint { id } => Some(json!({"sketch": app.session.active_sketch?, "point": id})),
        Sel::Edge { point, .. } => Some(json!({"edge": v(*point)})),
        Sel::Face { point, .. } => Some(json!({"face": v(*point)})),
        Sel::Axis { name } => Some(json!({"axis": name})),
        _ => None,
    }
}

/// What `sel` is in the world, as the gear crate's items take it ([`gi::Thing`]): a sketch
/// circle or arc (its plane's normal as side A), line (a construction line keeps its flag: the
/// item checks refuse it where it can't be a shaft) or point; a 3D sketch's arc, line or point as
/// the engine reads it; a round model edge as its circle; a straight edge, a round face or an axis
/// as its line (`dialogs::axis_of`). A projected copy is what it was projected from. `None`:
/// nothing a gear item can take.
pub(crate) fn thing_of(app: &SolveApp, sel: &Sel) -> Option<gi::Thing> {
    use solidcraft_engine::geom::prelude::*;
    use solidcraft_engine::sketch::CurveKind;
    use solidcraft_gear::items::Thing;
    let src = source_of(app, sel);
    let sel = src.as_ref().unwrap_or(sel);
    let v = |p: cad_values::Vec3| [p.x, p.y, p.z];
    let in_sketch = |sketch: u64, id: &str, curve: bool| -> Option<Thing> {
        let st = crate::open_meshing::session_world(&app.session);
        let ss = st.sketch(sketch)?;
        let sk = &ss.sketch;
        let w = |i: usize| sk.point(i).map(|p| v(ss.plane.to_world(p)));
        let flat = if curve { sk.curves.iter().find(|c| c.id == id).map(Some) } else { sk.point_index(id).map(|_| None) };
        let thing = match flat {
            Some(None) => Thing::point(w(sk.point_index(id)?)?),
            Some(Some(c)) => match c.kind {
                CurveKind::Circle { c: ci, r } => Thing::circle(w(ci)?, v(ss.plane.normal()), r),
                CurveKind::Arc { c: ci, a, .. } => Thing::circle(w(ci)?, v(ss.plane.normal()), sk.point(a)?.dist(sk.point(ci)?)),
                CurveKind::Line { a, b } => Thing::Line { a: w(a)?, b: w(b)?, construction: c.construction, ids: Default::default() },
                _ => return None,
            },
            // A 3D sketch's curve or point, as the engine reads it.
            None => {
                let gs = solidcraft_engine::gear_sketch(&app.session, sketch).ok()?;
                match gs.things.iter().find(|(k, _)| k == id)?.1 {
                    solidcraft_gear::drivetrain::Thing::Circle(c) => Thing::circle(c.c, c.n, c.r),
                    solidcraft_gear::drivetrain::Thing::Line(l) => Thing::line(l.a, l.b),
                    solidcraft_gear::drivetrain::Thing::Point(p) => Thing::point(p),
                }
            }
        };
        Some(thing.with_ids(Some(sketch), id))
    };
    let line = |entity: String| -> Option<Thing> {
        let (o, d) = crate::dialogs::axis_of(app, sel)?;
        Some(Thing::line(v(o), v(o + d)).with_ids(None, &entity))
    };
    match sel {
        Sel::SketchCurve { id, sketch } => {
            let sk = sketch.or(app.session.active_sketch).or_else(|| crate::dialogs::picks_sketch(app, std::slice::from_ref(sel), None))?;
            in_sketch(sk, id, true)
        }
        Sel::ExternalSketchCurve { sketch, id } => in_sketch(*sketch, id, true),
        Sel::ExternalSketchPoint { sketch, id } => in_sketch(*sketch, id, false),
        Sel::SketchPoint { id } => in_sketch(app.session.active_sketch?, id, false),
        Sel::Edge { body, index, .. } => match crate::dialogs::edge_circle(&app.session, body, *index) {
            Some((c, n, r)) => Some(Thing::circle(v(c), v(n), r).with_ids(None, &format!("edge {body} {index}"))),
            None => line(format!("edge {body} {index}")),
        },
        Sel::Face { body, index, .. } => line(format!("face {body} {index}")),
        Sel::Axis { name } => line(format!("axis {name}")),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Picks: they go to the active gear, or start a gear of the chosen type.
// ---------------------------------------------------------------------------------------------

/// A new gear of the chosen type, made the active one: picks go to it (the Geometry input is
/// emptied for its picks).
pub(crate) fn new_gear(k: &mut Gear, inputs: &mut [SelInput]) {
    k.quick = None;
    k.items.push(GearItem::new(k.new_type()));
    let i = k.items.len() - 1;
    k.active = Some(i);
    k.gear_tab = 0;
    k.refused = None;
    k.scroll = Scroll::Settings;
    if let Some(input) = inputs.first_mut() {
        input.items.clear();
    }
}

/// Item `i` made the active one: its picks are the Geometry input's.
pub(crate) fn make_active(k: &mut Gear, i: usize, inputs: &mut [SelInput]) {
    if i >= k.items.len() {
        return;
    }
    if k.active != Some(i) {
        k.gear_tab = 0;
        k.scroll = Scroll::Settings;
    }
    k.active = Some(i);
    k.refused = None;
    if let Some(input) = inputs.first_mut() {
        input.items = k.items[i].all_picks();
    }
}

/// Item `i` taken out, with its links; the others renumbered.
pub(crate) fn remove_item(k: &mut Gear, i: usize, inputs: &mut [SelInput]) {
    if i >= k.items.len() {
        return;
    }
    k.items.remove(i);
    k.links.remove_item(i);
    let shift = |a: usize| if a > i { a - 1 } else { a };
    k.active = k.active.filter(|a| *a != i).map(shift);
    k.drive_item = k.drive_item.filter(|(d, _)| *d != i).map(|(d, g)| (shift(d), g));
    k.ratio_pick = k.ratio_pick.map(|p| p.filter(|(d, _)| *d != i).map(|(d, g)| (shift(d), g)));
    k.refused = None;
    if let Some(input) = inputs.first_mut() {
        input.items = k.active.map(|a| k.items[a].all_picks()).unwrap_or_default();
    }
}

/// The Geometry input's picks laid onto the gears (once a frame, while picks go to it): one taken
/// out again leaves its gear; a new one fills the active gear's next slot, or, when the active
/// gear is complete (or there is none) and it doesn't fit there, starts a new gear of the chosen
/// type. A pick that fits nowhere is refused with the reason ([`gi::validate_slot`]). Afterwards
/// the input holds the active gear's picks.
pub(crate) fn sync_picks(app: &SolveApp, k: &mut Gear, inputs: &mut [SelInput]) {
    let Some(input) = inputs.first_mut() else { return };
    let current: Vec<Sel> = k.active.and_then(|a| k.items.get(a)).map(GearItem::all_picks).unwrap_or_default();
    if let Some(a) = k.active.filter(|a| *a < k.items.len()) {
        // (A pick that no longer reads stays: the card names it until it is re-picked.)
        k.items[a].picks.retain(|p| input.items.contains(p) || thing_of(app, p).is_none());
        k.items[a].details.retain(|(p, _)| input.items.contains(p) || thing_of(app, p).is_none());
    }
    let fresh: Vec<Sel> = input.items.iter().filter(|s| !current.contains(s)).cloned().collect();
    for sel in fresh {
        take_pick(app, k, sel);
    }
    input.items = k.active.and_then(|a| k.items.get(a)).map(GearItem::all_picks).unwrap_or_default();
}

fn take_pick(app: &SolveApp, k: &mut Gear, sel: Sel) {
    let others = |k: &Gear, skip: Option<usize>| -> Vec<(usize, GearItem)> {
        k.items.iter().enumerate().filter(|(i, _)| Some(*i) != skip).map(|(i, it)| (i, it.clone())).collect()
    };
    let mut why_active = None;
    // A small circle drawn inside one of the active gear's pitch circles, on its centre: its
    // bore (the smaller) or hub circle.
    if let Some(a) = k.active.filter(|a| *a < k.items.len())
        && !k.items.iter().any(|it| it.all_picks().contains(&sel))
        && let Some(done) = k.items[a].take_detail(app, &sel)
    {
        k.refused = done.err().map(|e| (Some(a), e));
        return;
    }
    if let Some(a) = k.active.filter(|a| *a < k.items.len()) {
        let list = others(k, Some(a));
        let refs: Vec<(usize, &GearItem)> = list.iter().map(|(i, it)| (*i, it)).collect();
        match k.items[a].refusal(app, &sel, &refs) {
            None => {
                k.items[a].take(app, sel);
                k.refused = None;
                return;
            }
            Some(why) if !k.items[a].complete(app) => {
                k.refused = Some((Some(a), why));
                return;
            }
            Some(why) => why_active = Some(why),
        }
    }
    // The active gear is complete (or there is none): the pick starts a new gear of the type
    // chosen in the list.
    let fresh = GearItem::new(k.new_type());
    let list = others(k, None);
    let refs: Vec<(usize, &GearItem)> = list.iter().map(|(i, it)| (*i, it)).collect();
    match fresh.refusal(app, &sel, &refs) {
        None => {
            k.items.push(GearItem { picks: vec![sel], ..fresh });
            let i = k.items.len() - 1;
            k.active = Some(i);
            k.gear_tab = 0;
            k.refused = None;
        }
        Some(why) => {
            let text = match why_active {
                // Used elsewhere: say so once.
                Some(w) if w.starts_with("already used") => w,
                Some(w) => format!("{w}; it doesn't start a new {} gear either: {why}", k.new_type().label()),
                None => format!("A {} gear can't start with that: {why}", k.new_type().label()),
            };
            k.refused = Some((k.active, text));
        }
    }
}

/// What the status line says to do next.
pub(crate) fn next_step(app: &SolveApp, k: &Gear) -> (String, bool) {
    if let Some((_, why)) = &k.refused {
        return (format!("That pick doesn't fit: {why}"), true);
    }
    if k.legacy.is_some() {
        return ("This set was made with the earlier Gears dialog. OK keeps it; Convert turns its circles into gears.".into(), false);
    }
    let Some(a) = k.active.filter(|a| *a < k.items.len()) else {
        return match k.items.len() {
            0 => (format!("Press New gear (or click a circle in the view) to start a {} gear", k.new_type().label()), false),
            _ => ("Click a gear's card to change it, or New gear for another".into(), false),
        };
    };
    let it = &k.items[a];
    let name = format!("Gear {} · {}", crate::dialogs_gears_links::item_id(a), it.label());
    if let Some(gone) = it.missing(app).first() {
        return (format!("{name} — its {gone} is missing: click its replacement in the view"), true);
    }
    match it.next_slot(app) {
        Some(next) => (format!("{name} — click: {next}"), false),
        None => match it.optional_slot(app) {
            // A bevel side view without its contact line: sized by its gears' settings.
            Some(more) if it.kind == ItemKind::Bevel && more == "contact line" => (
                format!(
                    "{name} is complete — sized by its gears' teeth and module ({} teeth each at module {} until you set them under Gear {} on the Gears tab); or click its contact line to size it from the drawing",
                    gi::SIDE_VIEW_TEETH,
                    gi::SIDE_VIEW_MODULE,
                    crate::dialogs_gears_links::item_id(a)
                ),
                false,
            ),
            Some(more) => (format!("{name} is complete — optional: {more}; or New gear for the next one"), false),
            None => (format!("{name} is complete — New gear for the next one"), false),
        },
    }
}

// ---------------------------------------------------------------------------------------------
// The request
// ---------------------------------------------------------------------------------------------

/// The keys the dialog owns: on an update, one it leaves out is taken away (back to auto), and so
/// are the old single-set keys once the set is made of gear items.
fn owned() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = ADVANCED.iter().map(|a| a.0).collect();
    keys.extend([
        "assembly",
        "tooth_curves",
        "clearance_body",
        "tooth_chamfer",
        "operation",
        "targets",
        "keep_out_cuts",
        "keep_out_gap",
        "assembly_driver",
        "items",
        "links",
        "module_blocks",
        "drive",
        "ui",
        // The old single-set keys (a set made before gear items, converted).
        "type",
        "sketch",
        "selection",
        "picks",
        "module",
        "teeth",
        "teeth2",
        "helix_angle",
        "herringbone",
        "face_width",
        "profile_shift",
        "profile_shift2",
        "bore",
        "bore2",
        "hub_diameter",
        "hub_length",
        "spiral_angle",
        "shaft_angle",
        "starts",
        "planets",
        "shafts",
        "differential",
    ]);
    keys
}

/// A typed value as a number (`None` when empty).
fn number(app: &SolveApp, text: &str, kind: ValueKind, what: &str) -> Result<Option<f64>, String> {
    let t = text.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    let v = app.session.doc.eval(t, kind).map_err(|e| format!("{what}: {e}: type a number, or leave it empty"))?;
    Ok(Some(if matches!(kind, ValueKind::Angle) { v.to_degrees() } else { v }))
}

/// The output settings (operation, targets, keep-out, assembly, the Advanced defaults).
fn output(app: &SolveApp, k: &Gear, inputs: &[SelInput], p: &mut Map<String, Value>) -> Result<(), String> {
    for (key, label, kind, _, _) in ADVANCED {
        if let Some(v) = number(app, k.values.get(key).map(String::as_str).unwrap_or(""), kind, label)? {
            p.insert(key.into(), json!(v));
        }
    }
    p.insert("assembly".into(), json!(k.assembly));
    if k.cutout.on {
        let points: usize = k.items.iter().map(|it| it.bearing_points(app)).sum();
        p.insert("clearance_body".into(), k.cutout.params(app, points)?);
    }
    if let Some(size) = number(app, &k.chamfer, ValueKind::Length, "Tooth chamfer")?.filter(|v| *v != 0.0) {
        let mut c = json!({"size": size});
        if k.chamfer_faces != 0 {
            c["faces"] = json!(CHAMFER_FACES[k.chamfer_faces.min(2)]);
        }
        p.insert("tooth_chamfer".into(), c);
    }
    if k.equations {
        p.insert("tooth_curves".into(), json!("equations"));
    }
    let targets: Vec<String> = inputs
        .get(1)
        .map(|i| i.items.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter_map(|x| match x {
            Sel::Body { name } => Some(name.clone()),
            _ => None,
        })
        .collect();
    p.insert("operation".into(), json!(OPS.get(k.operation).copied().unwrap_or("new")));
    if targets.is_empty() {
        if k.operation != 0 {
            return Err("Join, Cut and Intersect act on the Targets: pick the bodies (Housing & Output tab › Targets)".into());
        }
        if k.cut_keep_out {
            return Err("Cut keep-out from Targets needs the housing bodies: pick them under Housing & Output › Targets.".into());
        }
    } else {
        p.insert("targets".into(), json!(targets));
        if k.cut_keep_out {
            // The saved recipients while the Targets are as saved; else the Targets.
            let cuts = match &k.saved_cuts {
                Some((saved, cuts)) if *saved == targets => cuts.clone(),
                _ => targets.clone(),
            };
            p.insert("keep_out_cuts".into(), json!(cuts));
            if let Some(gap) = number(app, &k.keep_out_gap, ValueKind::Length, "Keep-out gap")? {
                p.insert("keep_out_gap".into(), json!(gap));
            }
        }
    }
    Ok(())
}

/// The parameters that make the set as the dialog holds it (the whole of it, when editing: the
/// set's request with the dialog's keys laid over it).
pub(crate) fn request(app: &SolveApp, k: &Gear, inputs: &[SelInput]) -> Result<Value, String> {
    if let Some(q) = &k.quick {
        let next = q.request(app)?;
        if k.group.is_none() {
            return Ok(next);
        }
        let mut whole = k.base.clone();
        for key in ["only", "bore", "face_width", "worm_diameter", "worm_length"] {
            // These fields can become absent when switching which member is built.
            whole.remove(key);
        }
        if let Some(fields) = next.as_object() {
            whole.extend(fields.clone());
        }
        return Ok(Value::Object(whole));
    }
    let mut p = Map::new();
    if k.legacy.is_some() {
        // An old set: kept as it was (its sketch and type), with the settings the dialog shows as
        // the dialog has them: one it leaves out (a chamfer cleared, the cutout off) is taken away.
        let mut whole = k.base.clone();
        let shown = ["operation", "targets", "keep_out_cuts", "keep_out_gap", "assembly", "tooth_curves", "clearance_body", "tooth_chamfer"];
        for key in shown.into_iter().chain(ADVANCED.iter().map(|a| a.0)) {
            whole.remove(key);
        }
        output(app, k, inputs, &mut p)?;
        whole.extend(p);
        return Ok(Value::Object(whole));
    }
    if k.items.is_empty() {
        return Err("Add a gear: pick a type, press New gear and click the sketch pieces it lists".into());
    }
    p.extend(crate::dialogs_gears_links::items_request(app, &k.items, &k.links)?);
    // The circles each gear keeps out: taken out by hand, and (a gear that doesn't take them by
    // itself) those offered and left. Edit takes any other circle the drawing gets later.
    let dropped: Vec<Value> = k
        .items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let mut out = it.dropped.clone();
            if !it.auto_details {
                for d in k.details_suggested.iter().filter(|d| d.item == i) {
                    if !out.contains(&d.sel) {
                        out.push(d.sel.clone());
                    }
                }
            }
            serde_json::to_value(out).unwrap_or(Value::Null)
        })
        .collect();
    if let Some(ui) = p.get_mut("ui").and_then(Value::as_object_mut) {
        ui.insert("gear_dropped".into(), Value::Array(dropped));
    }
    if let Some((item, gear)) = k.drive_item.filter(|(i, _)| *i < k.items.len()) {
        let mut drive = json!({"item": crate::dialogs_gears_links::item_id(item), "gear": gear});
        if let Some(rpm) = number(app, &k.rpm, ValueKind::Unitless, "Input rpm")? {
            drive["rpm"] = json!(rpm);
        }
        if let Some(t) = number(app, &k.torque, ValueKind::Unitless, "Input torque")? {
            drive["torque"] = json!(t);
        }
        p.insert("drive".into(), drive);
    }
    output(app, k, inputs, &mut p)?;
    if k.group.is_none() {
        p.retain(|_, v| !v.is_null());
        return Ok(Value::Object(p));
    }
    let mut whole = k.base.clone();
    for key in owned() {
        whole.remove(key);
    }
    for (key, v) in p {
        if !v.is_null() {
            whole.insert(key, v);
        }
    }
    Ok(Value::Object(whole))
}

pub fn commands(app: &SolveApp, k: &Gear, inputs: &[SelInput], _extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let mut p = request(app, k, inputs)?;
    // Edit, OK with nothing changed: nothing to run (the design stays as it was, unchanged).
    if k.group.is_some() && k.original.as_ref() == Some(&comparable(&p)) {
        return Ok(Vec::new());
    }
    Ok(vec![match k.group {
        Some(group) => {
            p["group"] = json!(group);
            p["reset"] = json!(true);
            ("gear.update".to_string(), p)
        }
        None => ("gear.create".to_string(), p),
    }])
}

// ---------------------------------------------------------------------------------------------
// What the engine says
// ---------------------------------------------------------------------------------------------

/// A ratio as a link shows it ("2.00").
pub(crate) fn fmt_ratio(r: f64) -> String {
    format!("{r:.2}")
}

/// A length in mm as the design shows it (its units and length precision, no unit name).
pub(crate) fn len_of(app: &SolveApp) -> impl Fn(f64) -> String + use<> {
    let (units, decimals) = (app.session.doc.units.clone(), app.preferences.length_decimals);
    move |v| crate::prefs::length_number(v, &units, decimals)
}

/// A gear clicked for the ratio calculator: the second of the two when one is picked, else a
/// new first one (clicking a picked one again takes it out).
#[cfg(test)]
pub(crate) fn pick_for_ratio(k: &mut Gear, gear: (usize, usize)) {
    k.ratio_pick = match k.ratio_pick {
        [Some(a), None] if a == gear => [None, None],
        [Some(a), None] => [Some(a), Some(gear)],
        [Some(a), Some(b)] if a == gear => [Some(b), None],
        [Some(a), Some(b)] if b == gear => [Some(a), None],
        _ => [Some(gear), None],
    };
}

/// A gear as `gear.ratio` names it: {item, gear}.
pub(crate) fn gear_ref(g: (usize, usize)) -> Value {
    json!({"item": crate::dialogs_gears_links::item_id(g.0), "gear": g.1})
}

/// `gear.ratio`'s reply as the readout's lines: the ratio (b's speed over a's) and the
/// direction, the path of meshes and shared shafts, the efficiency, and a rack's travel per
/// turn (`len` shows a length in the design's units). Read: `ratio`, `direction` ("same" |
/// "opposite"), `path` (steps {from, to, from_gear?, to_gear?}), `efficiency` (0–1), `mm_per_rev`.
pub(crate) fn ratio_lines(r: &Value, len: &dyn Fn(f64) -> String) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let tr = solidcraft_ui_text::tr_label;
    if let Some(x) = r.get("ratio").and_then(Value::as_f64) {
        let dir = match r.get("direction").and_then(Value::as_str) {
            Some("same") => format!(", {}", tr("same direction")),
            Some("opposite") => format!(", {}", tr("opposite direction")),
            _ => String::new(),
        };
        out.push((tr("Ratio").to_string(), format!("{} : 1{dir}", fmt_ratio(if dir.is_empty() { x } else { x.abs() }))));
        // A slow-down (a 20 : 1 worm reads 0.05 : 1): said as the reduction people expect.
        if x.abs() < 1.0
            && let Some(red) = r.get("reduction").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 1.0)
        {
            out.push((tr("Reduction").to_string(), format!("{} : 1", fmt_ratio(red))));
        }
    }
    // A gear {item, gear} as the dialog names it ("A", "B2"), else the body's name.
    let gear_or = |g: Option<&Value>, body: Option<&Value>| -> Option<String> {
        match g
            .and_then(|g| Some((g.get("item").and_then(crate::dialogs_gears_links::item_index)?, g.get("gear").and_then(Value::as_u64).unwrap_or(0))))
        {
            Some((item, gear)) => Some(crate::dialogs_gears_links::short_name(item, gear as usize)),
            None => body.and_then(Value::as_str).map(str::to_string),
        }
    };
    let steps = r.get("path").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut path: Vec<String> = steps.first().and_then(|s| gear_or(s.get("from_gear"), s.get("from"))).into_iter().collect();
    path.extend(steps.iter().filter_map(|s| gear_or(s.get("to_gear"), s.get("to"))));
    if !path.is_empty() {
        out.push((tr("Path").to_string(), path.join(" → ")));
    }
    if let Some(e) = r.get("efficiency").and_then(Value::as_f64) {
        out.push((tr("Efficiency").to_string(), format!("{} %", fmt((e * 1000.0).round() / 10.0))));
    }
    if let Some(mm) = r.get("mm_per_rev").and_then(Value::as_f64) {
        out.push((tr("Rack travel").to_string(), format!("{} / rev", len(mm))));
    }
    out
}

/// `gear.ratio`'s parameters for two bodies selected in the model, when both are gears of one
/// Gears feature: {group, a, b} with the two bodies' names (the quick readout shows the ratio).
pub(crate) fn ratio_bodies(session: &solidcraft_engine::Session, selection: &[Sel]) -> Option<Value> {
    let [Sel::Body { name: a }, Sel::Body { name: b }] = selection else { return None };
    let set = solidcraft_engine::gear_sets(session).into_iter().find(|s| s.bodies.contains(a) && s.bodies.contains(b))?;
    Some(json!({"group": set.feature.unwrap_or(set.group), "a": a, "b": b}))
}

/// The results table's rows from `gear.calculate`'s `gears` (§6): gear, z, m, Ø pitch, ratio
/// from the driver, rpm, torque, contact ratio, warnings.
pub(crate) fn results_of(r: &Value, len: &dyn Fn(f64) -> String) -> Vec<[String; 9]> {
    let f = |v: Option<f64>| v.map(fmt).unwrap_or_default();
    crate::dialogs_gears_links::gear_replies(r)
        .into_iter()
        .map(|g| {
            [
                format!("{}·{}", g.item + 1, g.gear + 1),
                if g.teeth > 0 { g.teeth.to_string() } else { String::new() },
                f((g.module > 0.0).then_some(g.module)),
                if g.pitch_d > 0.0 { len(g.pitch_d) } else { String::new() },
                g.ratio.map(fmt_ratio).unwrap_or_default(),
                f(g.rpm),
                f(g.torque),
                f(g.contact_ratio),
                g.warnings.join("; "),
            ]
        })
        .collect()
}

/// The facts worth showing: what the set came to.
fn summary(r: &Value) -> Vec<String> {
    let mut out: Vec<String> = r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|w| format!("⚠ {w}")).collect();
    out.dedup();
    out
}

/// What the status says of a reply: the set's warnings, or what is wrong with it (the engine's
/// refusal, or its `error` when it answers without building).
pub(crate) fn status_of(r: Result<Value, impl std::fmt::Display>) -> Result<Vec<String>, String> {
    let r = r.map_err(|e| e.to_string())?;
    match r.get("error").and_then(Value::as_str) {
        Some(e) => Err(e.to_string()),
        None => Ok(summary(&r)),
    }
}

/// The reply's `notes` (plain sentences about the set).
pub(crate) fn notes_of(r: &Value) -> Vec<String> {
    r.get("notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

/// A message as the dialog says it: the engine's "Item B" is "Gear B" here.
pub(crate) fn worded(text: &str) -> String {
    // Only "Item B" / "item B" (an item's letter after it): "item B has no gear 2" stays readable.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("tem ") {
        let head = &rest[..at];
        let next = rest[at + 4..].chars().next();
        let lead = (head.ends_with('I') || head.ends_with('i')) && !head[..head.len() - 1].chars().next_back().is_some_and(char::is_alphanumeric);
        if lead && next.is_some_and(|c| c.is_ascii_uppercase()) {
            out.push_str(&head[..head.len() - 1]);
            out.push_str("Gear ");
        } else {
            out.push_str(&rest[..at + 4]);
        }
        rest = &rest[at + 4..];
    }
    out.push_str(rest);
    out
}

/// The item a message is about ("Gear B: …", "Item B · Compound: …", "item B …"), and the
/// message without that name in front.
/// An engine message without its "invalid parameters for `cmd`: " lead.
pub(crate) fn plain_message(text: &str) -> String {
    match text.strip_prefix("invalid parameters for `").and_then(|r| r.split_once("`: ")) {
        Some((_, rest)) => rest.to_string(),
        None => text.to_string(),
    }
}

pub(crate) fn about_item(text: &str) -> Option<(usize, String)> {
    about_item_in(text, usize::MAX)
}

/// [`about_item`] among `count` items: "Gear F2" (item F's gear 2, where there is no item F2)
/// is about item F.
pub(crate) fn about_item_in(text: &str, count: usize) -> Option<(usize, String)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let at = words.iter().position(|w| matches!(*w, "Gear" | "Item" | "gear" | "item"))?;
    if at > 2 {
        return None;
    }
    let id = words.get(at + 1)?.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let i = gi::item_number(id).filter(|i| *i < count).or_else(|| gi::item_number(id.trim_end_matches(|c: char| c.is_ascii_digit())))?;
    // The rest, after "Gear B:" or "Gear B · Compound:".
    let rest = match text.find(':') {
        Some(c) if c < 40 => text[c + 1..].trim().to_string(),
        _ => text.to_string(),
    };
    Some((i, worded(&rest)))
}

/// An engine message split into what it says of each gear: a refusal of several stages comes as
/// one line ("Gear E1: …; Gear F1: …"), each part starting with the gear it names; a part that
/// names none ("at this 160° shaft angle …") stays with the one before it.
pub(crate) fn by_gear(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split("; ") {
        let named = part.split_whitespace().next().is_some_and(|w| matches!(w, "Gear" | "Item")) && about_item(part).is_some();
        match out.last_mut() {
            Some(last) if !named => {
                last.push_str("; ");
                last.push_str(part);
            }
            _ => out.push(part.to_string()),
        }
    }
    out
}

/// Puts an engine message where it belongs: each gear's part ([`by_gear`]) on the card of the
/// item it names (`per`, one list per item), the rest with the set's (`set_msgs`); each once.
pub(crate) fn place(per: &mut [Vec<Msg>], set_msgs: &mut Vec<Msg>, text: &str, error: bool) {
    // (The engine's "invalid parameters for `gear.calculate`: " is for scripts, not for people.)
    let text = plain_message(text);
    let msg = |t: String| Msg { text: t, error };
    for text in by_gear(&text) {
        match about_item_in(&text, per.len()) {
            Some((i, rest)) if i < per.len() => {
                if !per[i].iter().any(|m| m.text == rest) {
                    per[i].push(msg(rest));
                }
            }
            _ => {
                let t = worded(&text);
                if !set_msgs.iter().any(|m: &Msg| m.text == t) {
                    set_msgs.push(msg(t));
                }
            }
        }
    }
}

/// Works out the set (`gear.calculate`, once per change) and what is said of each gear: the
/// engine's per-gear warnings, its refusal (on the gear it names), a setting that doesn't read;
/// then the preview (outline, picked geometry, contacts, side-A arrows), the suggested links and
/// the ratio readout.
/// What the dialog's request, preview and messages are worked out from: while none of it
/// changes (nor the design), [`refresh`] has nothing to do.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    revision: u64,
    items: Vec<GearItem>,
    links: Links,
    values: BTreeMap<String, String>,
    chamfer: (String, usize),
    drive: (Option<(usize, usize)>, String, String),
    ratio_pick: [Option<(usize, usize)>; 2],
    cutout: Cutout,
    output: (usize, bool, String, bool, bool),
    legacy: bool,
    details_suggested: Vec<DetailSuggested>,
    inputs: Vec<SelInput>,
}

impl Seen {
    fn of(app: &SolveApp, k: &Gear, inputs: &[SelInput]) -> Seen {
        Seen {
            revision: app.session.revision,
            items: k.items.clone(),
            links: k.links.clone(),
            values: k.values.clone(),
            chamfer: (k.chamfer.clone(), k.chamfer_faces),
            drive: (k.drive_item, k.rpm.clone(), k.torque.clone()),
            ratio_pick: k.ratio_pick,
            cutout: k.cutout.clone(),
            output: (k.operation, k.cut_keep_out, k.keep_out_gap.clone(), k.assembly, k.equations),
            legacy: k.legacy.is_some(),
            details_suggested: k.details_suggested.clone(),
            inputs: inputs.to_vec(),
        }
    }
}

/// A `gear.calculate` run off the interface's thread: its request's key and, once it is done,
/// its reply. The dialog keeps showing the last reply meanwhile.
#[derive(Default)]
struct Calculating {
    key: String,
    reply: Option<Result<Value, String>>,
}

/// The `gear.calculate` running for the dialog, if any (compared equal always: it is no part of
/// what the dialog holds).
#[derive(Clone, Default)]
pub struct Pending(Option<std::sync::Arc<std::sync::Mutex<Calculating>>>);

impl PartialEq for Pending {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Pending(running)" } else { "Pending" })
    }
}

impl Pending {
    /// Whether a run is still going.
    fn running(&self) -> bool {
        self.0.as_ref().is_some_and(|c| c.lock().map(|c| c.reply.is_none()).unwrap_or(false))
    }
    /// `gear.calculate` of `p` started on a copy of the session (`key`: what it is for); `ctx`
    /// repaints once it is done.
    #[cfg(not(target_arch = "wasm32"))]
    fn start(&mut self, mut session: solidcraft_engine::Session, p: Value, key: String, ctx: Option<egui::Context>) {
        let calc = std::sync::Arc::new(std::sync::Mutex::new(Calculating { key, reply: None }));
        let done = calc.clone();
        let spawned = std::thread::Builder::new().name("gear calculate".into()).spawn(move || {
            let r = session.execute("gear.calculate", &p).map_err(|e| e.to_string());
            if let Ok(mut c) = done.lock() {
                c.reply = Some(r);
            }
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        self.0 = spawned.is_ok().then_some(calc);
    }
    /// The reply of the run once it is done (and the run forgotten): its key and reply.
    fn take(&mut self) -> Option<(String, Result<Value, String>)> {
        let done = {
            let c = self.0.as_ref()?.lock().ok()?;
            c.reply.clone().map(|r| (c.key.clone(), r))
        };
        if done.is_some() {
            self.0 = None;
        }
        done
    }
}

/// `gear.calculate`'s reply (for the request keyed `key`) taken in: the outlines, the links'
/// notes, the facts, the results, the contacts and what each gear is built with.
fn take_reply(k: &mut Gear, key: String, r: Result<Value, String>, len: &dyn Fn(f64) -> String) {
    k.from_engine = r
        .as_ref()
        .map_or((false, false), |r| (r.get("outlines").is_some_and(|o| o.as_array().is_some_and(|a| !a.is_empty())), r.get("suggestions").is_some()));
    k.shape = r.as_ref().map(outlines_of).unwrap_or_default();
    if let Ok(r) = r.as_ref() {
        k.links.note(r);
    }
    k.notes = r.as_ref().map(notes_of).unwrap_or_default();
    k.facts = r.as_ref().map(facts_of).unwrap_or_default();
    k.results = r.as_ref().map(|r| results_of(r, len)).unwrap_or_default();
    k.contacts = r.as_ref().map(contacts_of).unwrap_or_default();
    k.built = r.as_ref().map(built_of).unwrap_or_default();
    k.details_suggested = r.as_ref().map(details_suggested_of).unwrap_or_default();
    k.calc = Some((key, status_of(r)));
}

/// What a `gear.calculate` run is for: the request, at the design's revision.
fn key_of(app: &SolveApp, p: &Value) -> String {
    format!("{}@{}", p, app.session.revision)
}

/// The dialog worked out again where what it is worked out from changed ([`Seen`]) or a
/// `gear.calculate` came back: the request, its reply, the messages and the preview.
#[cfg(test)]
pub(crate) fn refresh(app: &mut SolveApp, k: &mut Gear, inputs: &[SelInput]) {
    refresh_in(app, k, inputs, None);
}

/// [`refresh`], with `gear.calculate` run off the interface's thread where the app runs work so
/// (`ctx` repaints when it is done); tests and the web build run it here.
pub(crate) fn refresh_in(app: &mut SolveApp, k: &mut Gear, inputs: &[SelInput], ctx: Option<&egui::Context>) {
    let len = len_of(app);
    let arrived = k.pending.take();
    let seen = Seen::of(app, k, inputs);
    if arrived.is_none() && k.seen.as_deref() == Some(&seen) {
        return;
    }
    // A reply for a request the draft no longer makes (a gear removed since) is dropped: its
    // results are by the old gears' places. The current request is worked out next.
    if let Some((key, r)) = arrived
        && request(app, k, inputs).is_ok_and(|p| key_of(app, &p) == key)
    {
        take_reply(k, key, r, &len);
    }
    k.gear_counts = k.items.iter().map(|it| it.gear_count(app)).collect();
    let asked = request(app, k, inputs);
    if k.group.is_some() && !k.original_tried {
        k.original_tried = true;
        if let (None, Ok(p)) = (&k.original, &asked) {
            k.original = Some(comparable(p));
        }
    }
    match &asked {
        Ok(p) => {
            let key = key_of(app, p);
            if k.calc.as_ref().is_none_or(|(c, _)| *c != key) && !k.pending.running() {
                #[cfg(not(target_arch = "wasm32"))]
                let off = app.apply_off_thread.is_some();
                #[cfg(target_arch = "wasm32")]
                let off = false;
                if off {
                    #[cfg(not(target_arch = "wasm32"))]
                    k.pending.start(app.session.scratch(), p.clone(), key, ctx.cloned());
                } else {
                    let r = app.session.execute("gear.calculate", p).map_err(|e| e.to_string());
                    take_reply(k, key, r, &len);
                }
            }
        }
        Err(_) => {
            k.calc = None;
            k.from_engine = (false, false);
        }
    }
    let _ = ctx;
    // (Seen again: a reply taken in changes what the request is laid over.)
    k.seen = Some(Box::new(Seen::of(app, k, inputs)));
    // What is said of each gear, and of the set.
    let mut per: Vec<Vec<Msg>> = vec![Vec::new(); k.items.len()];
    let mut set_msgs = Vec::new();
    let mut put = |text: &str, error: bool| place(&mut per, &mut set_msgs, text, error);
    if let Err(e) = &asked
        && !k.items.is_empty()
        && !e.contains("still needs")
        && !e.contains("is missing (")
    {
        put(e, true);
    }
    match k.calc.as_ref().map(|c| &c.1) {
        Some(Err(e)) => put(e, true),
        Some(Ok(lines)) => {
            for l in lines {
                put(l.trim_start_matches("⚠ "), false);
            }
        }
        None => {}
    }
    for r in k.links.replies() {
        for w in &r.warnings {
            if r.item < per.len() && !per[r.item].iter().any(|m| m.text == *w) {
                per[r.item].push(Msg { text: worded(w), error: false });
            }
        }
    }
    // A message several gears share (one sketch that isn't fully defined): said once, above the
    // cards, naming the gears.
    let mut shared: Vec<(String, bool, Vec<usize>)> = Vec::new();
    for (i, msgs) in per.iter().enumerate() {
        for m in msgs {
            match shared.iter_mut().find(|s| s.0 == m.text) {
                Some(s) => s.2.push(i),
                None => shared.push((m.text.clone(), m.error, vec![i])),
            }
        }
    }
    for (text, error, gears) in shared.into_iter().filter(|s| s.2.len() > 1) {
        for i in &gears {
            per[*i].retain(|m| m.text != text);
        }
        let names: Vec<String> = gears.iter().map(|i| crate::dialogs_gears_links::item_id(*i)).collect();
        set_msgs.push(Msg { text: format!("Gears {}: {text}", names.join(", ")), error });
    }
    k.item_msgs = per;
    k.set_msgs = set_msgs;
    // The preview: the outline from the picked geometry where the engine drew none, each item's
    // picked geometry, each gear's side-A arrow, the links the drawing suggests.
    // (Always the items' own outline, coloured by item: the engine's outlines are numbered by
    // body, which a compound shares, so their colours wouldn't match the cards.)
    if !k.from_engine.1 {
        let local = local_suggestions(app, k);
        k.links.suggest(local);
    }
    let preview = items_preview(app, k);
    k.shape = preview.lines;
    if k.contacts.is_empty() || asked.is_err() {
        k.contacts = preview.contacts;
    }
    k.arrows = preview.arrows;
    k.link_lines = preview.links;
    k.block_shafts = preview.shafts;
    k.bores = preview.bores;
    k.picked = picked_geometry(app, k);
    k.cutout_rings = if k.cutout.on { cutout_preview(app, k) } else { Vec::new() };
    // A collision between two gears the drawing suggests linking: the suggestion says what to do,
    // so the collision isn't said as well (until the suggestion is dismissed by a link).
    let suggested: Vec<(usize, usize)> = k.links.suggested().iter().map(|s| (s.a.min(s.b), s.a.max(s.b))).collect();
    let resolved = |text: &str| -> bool {
        if !text.contains("collide") {
            return false;
        }
        let ids = gears_named(text);
        ids.iter().any(|a| ids.iter().any(|b| a < b && suggested.contains(&(*a, *b))))
    };
    for msgs in &mut k.item_msgs {
        msgs.retain(|m| !resolved(&m.text));
    }
    k.set_msgs.retain(|m| !resolved(&m.text));
    // Two pitch circles in one plane a little apart with no link: they won't mesh; say so.
    for (i, j, gap) in near_misses(app, k) {
        let text = format!(
            "Gears {} and {} are {} mm apart, so they won't mesh. Make the circles Tangent in the sketch, or leave them unlinked.",
            crate::dialogs_gears_links::item_id(i),
            crate::dialogs_gears_links::item_id(j),
            fmt((gap * 10.0).round() / 10.0)
        );
        if let Some(m) = k.item_msgs.get_mut(j) {
            m.push(Msg { text, error: false });
        }
    }
    // The ratio between the two gears picked (`gear.ratio`), once per change.
    match (&asked, k.ratio_pick) {
        (Ok(p), [Some(a), Some(b)]) if a != b => {
            let q = json!({"request": p, "a": gear_ref(a), "b": gear_ref(b)});
            let key = format!("{q}@{}", app.session.revision);
            if k.ratio.as_ref().is_none_or(|(c, _)| *c != key) {
                let r = app.session.execute("gear.ratio", &q);
                let lines = r.map_err(|e| e.to_string()).and_then(|r| match r.get("error").and_then(Value::as_str) {
                    Some(e) => Err(worded(e)),
                    None => Ok(ratio_lines(&r, &len).into_iter().map(|(l, v)| format!("{l}\t{v}")).collect()),
                });
                k.ratio = Some((key, lines));
            }
        }
        (Err(e), [Some(_), Some(_)]) => k.ratio = Some((String::new(), Err(worded(e)))),
        _ => k.ratio = None,
    }
}

/// The items a message names ("Gear D gear 1 and Gear E gear 1 collide", "Gear B1"): their indices.
fn gears_named(text: &str) -> Vec<usize> {
    let words: Vec<&str> = text.split_whitespace().collect();
    words
        .windows(2)
        .filter(|w| matches!(w[0], "Gear" | "Item" | "gear" | "item"))
        .filter_map(|w| {
            let id: String = w[1].chars().take_while(char::is_ascii_alphanumeric).collect();
            (id.chars().next().is_some_and(|c| c.is_ascii_uppercase())).then(|| gi::item_number(&id)).flatten()
        })
        .collect()
}

/// Pairs of single gears whose pitch circles lie in one plane a little apart (within two modules
/// of touching, or a fifth of their radii) and aren't linked: (first, second, the gap in mm).
fn near_misses(app: &SolveApp, k: &Gear) -> Vec<(usize, usize, f64)> {
    let geoms: Vec<Vec<gi::GearGeom>> =
        k.items.iter().enumerate().map(|(i, it)| gi::gear_geoms(&it.crate_item(app, &crate::dialogs_gears_links::item_id(i)))).collect();
    let links = k.links.all();
    let linked = |a: usize, b: usize| {
        links.iter().any(|l| (l.0 == a && l.2 == b) || (l.0 == b && l.2 == a))
            || k.links.suggested().iter().any(|s| (s.a == a && s.b == b) || (s.a == b && s.b == a))
    };
    let module = |i: usize| k.links.replies().iter().find(|r| r.item == i).map(|r| r.module).filter(|m| *m > 0.0).unwrap_or(2.0);
    let mut out = Vec::new();
    for i in 0..geoms.len() {
        for j in i + 1..geoms.len() {
            let (Some(a), Some(b)) = (geoms[i].first(), geoms[j].first()) else { continue };
            let (Some(ra), Some(rb), Some(n)) = (a.radius, b.radius, unit(a.axis)) else { continue };
            if a.ring || b.ring || unit(b.axis).is_none_or(|m| (n[0] * m[0] + n[1] * m[1] + n[2] * m[2]).abs() < 1.0 - 1e-6) || linked(i, j) {
                continue;
            }
            let d = [0, 1, 2].map(|q| b.centre[q] - a.centre[q]);
            let off_plane = d[0] * n[0] + d[1] * n[1] + d[2] * n[2];
            let gap = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - ra - rb;
            if off_plane.abs() < 1e-6 && gap > 0.05 && gap <= (2.0 * module(i).max(module(j))).max(0.2 * (ra + rb)) {
                out.push((i, j, gap));
            }
        }
    }
    out
}

/// The links the drawing suggests between the items (the gear crate's `suggest_links`, decision
/// 3), for a reply that names none.
fn local_suggestions(app: &SolveApp, k: &Gear) -> Vec<crate::dialogs_gears_links::Suggested> {
    let items: Vec<gi::GearItem> = k.items.iter().enumerate().map(|(i, it)| it.crate_item(app, &crate::dialogs_gears_links::item_id(i))).collect();
    gi::suggest_links(&items)
        .into_iter()
        .map(|s| crate::dialogs_gears_links::Suggested {
            a: s.a.item,
            a_gear: s.a.gear,
            b: s.b.item,
            b_gear: s.b.gear,
            kind: s.kind.name().to_string(),
        })
        .collect()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (l > 1e-12).then(|| v.map(|x| x / l))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn len(v: [f64; 3]) -> f64 {
    dot(v, v).sqrt()
}

/// One end of a gear's tip circle in the preview ([`items_preview`]): its outline line, its gear,
/// where it is (`h` along `axis` from `centre`; `out` +1 on side A, -1 on side B), its tip
/// radius and the gear's face span along its axis.
struct TipEnd {
    line: usize,
    item: usize,
    gear: usize,
    centre: [f64; 3],
    axis: [f64; 3],
    h: f64,
    out: f64,
    tip: f64,
    ring: bool,
    span: (f64, f64),
}

/// A circle in the world: 49 points round `centre` square to `axis`.
fn ring_points(centre: [f64; 3], axis: [f64; 3], r: f64, h: f64) -> Vec<[f64; 3]> {
    let Some(ax) = unit(axis) else { return Vec::new() };
    let x = unit(cross(ax, if ax[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] })).unwrap_or([1.0, 0.0, 0.0]);
    let y = cross(ax, x);
    (0..=48)
        .map(|q| {
            let a = std::f64::consts::TAU * f64::from(q) / 48.0;
            [0, 1, 2].map(|j| centre[j] + r * (a.cos() * x[j] + a.sin() * y[j]) + h * ax[j])
        })
        .collect()
}

/// Each item's picked geometry in the world, to draw in its colour: a circle as its ring, a line
/// as itself, a point as a single point.
fn picked_geometry(app: &SolveApp, k: &Gear) -> Vec<(usize, Vec<[f64; 3]>, String)> {
    let mut out = Vec::new();
    for (i, it) in k.items.iter().enumerate() {
        let things = it.things(app);
        let slots = gi::assign(it.kind, &things).unwrap_or_default();
        let layouts = gi::slots(it.kind);
        for (n, t) in things.into_iter().enumerate() {
            let what = slots.get(n).and_then(|s| layouts.get(s.layout)?.get(s.slot)).map_or("", |s| s.what);
            let label = format!("{} · {what}", crate::dialogs_gears_links::item_id(i));
            match t {
                gi::Thing::Circle { centre, normal, radius, .. } => out.push((i, ring_points(centre, normal, radius, 0.0), label)),
                gi::Thing::Line { a, b, .. } => out.push((i, vec![a, b], label)),
                gi::Thing::Point { p, .. } => out.push((i, vec![p], label)),
            }
        }
        // Its bore and hub circles ("A · bore").
        for (_, hub, t, _) in it.detail_things(app) {
            if let gi::Thing::Circle { centre, normal, radius, .. } = t {
                out.push((
                    i,
                    ring_points(centre, normal, radius, 0.0),
                    format!("{} · {}", crate::dialogs_gears_links::item_id(i), if hub { "hub" } else { "bore" }),
                ));
            }
        }
    }
    out
}

/// The housing cutout's preview: each gear's swept envelope (its tip circle plus the radial gap,
/// past its faces by the axial gap) as two rings to fill translucent, and each bearing point's
/// seat (the bearing's OD plus the fit, its width across) as rings round its shaft line in its
/// gear's colour.
fn cutout_preview(app: &SolveApp, k: &Gear) -> Vec<(Option<usize>, Vec<[f64; 3]>)> {
    let gap = |t: &str, d: f64| number(app, t, ValueKind::Length, "").ok().flatten().unwrap_or(d);
    let (radial, axial, fit) = (gap(&k.cutout.radial, 0.5), gap(&k.cutout.axial, 0.5), gap(&k.cutout.fit, 0.0));
    let replies = k.links.replies();
    let mut out = Vec::new();
    for (i, it) in k.items.iter().enumerate() {
        let ci = it.crate_item(app, &crate::dialogs_gears_links::item_id(i));
        for (g, geo) in gi::gear_geoms(&ci).iter().enumerate() {
            let (Some(r), Some(ax)) = (geo.radius, unit(geo.axis)) else { continue };
            let m = replies.iter().find(|x| (x.item, x.gear) == (i, g)).map(|x| x.module).filter(|m| *m > 0.0).unwrap_or(1.0);
            let (fa, fb) = gi::face_extent(&ci.settings(g), m);
            let reach = if geo.ring { r + 2.5 * m } else { r + m } + radial;
            out.push((None, ring_points(geo.centre, ax, reach, fa + axial)));
            out.push((None, ring_points(geo.centre, ax, reach, -fb - axial)));
        }
        // Its bearing points' seats, round its shaft line.
        let Some((_, od, width)) = k.cutout.bearing_size(app).map(|b| (b.1, b.2, b.3)) else { continue };
        let things = it.things(app);
        let Some(dir) = things.iter().find_map(|t| match t {
            gi::Thing::Line { a, b, .. } => unit([b[0] - a[0], b[1] - a[1], b[2] - a[2]]),
            _ => None,
        }) else {
            continue;
        };
        for t in &things {
            if let gi::Thing::Point { p, .. } = t {
                for h in [-width / 2.0, 0.0, width / 2.0] {
                    out.push((Some(i), ring_points(*p, dir, (od + fit) / 2.0, h)));
                }
            }
        }
    }
    out
}

/// The items' outline drawn while the dialog is open, from their picked geometry and what the
/// engine worked out (the plan gives no 2D preview): each gear's pitch circle at both faces
/// (decision 4: side A along its axis, side B against it) with four lines between, its tip and
/// root circles once its module is known; each mesh link's contact; each gear's side-A arrow.
/// The block shaft gear (`item`, `gear`) is on, with its id ("S1"), where one is made (not a
/// shaft line already there).
pub(crate) fn shaft_of(shafts: &[BlockShaft], item: usize, gear: usize) -> Option<(String, &BlockShaft)> {
    shafts
        .iter()
        .zip(solidcraft_gear::blocks::shaft_ids(shafts))
        .find(|(s, id)| id.is_some() && s.gears.contains(&gi::GearRef::new(item, gear)))
        .and_then(|(s, id)| Some((id?, s)))
}

/// Gear (`item`, `gear`)'s bore (the hole through it): its Ø where one is cut, and where it comes
/// from in words: on a made shaft "fused to shaft S1" (no bore: one body) or, bored by the
/// engine, "free on shaft S1"; else its own Ø, its block's Bore only Ø, or Auto (a drawn bore
/// circle, a shaft line, else none).
pub(crate) fn bore_of(app: &SolveApp, k: &Gear, shafts: &[BlockShaft], item: usize, gear: usize) -> (Option<f64>, String) {
    let built = k.built.iter().find(|b| (b.item, b.gear) == (item, gear)).and_then(|b| b.bore);
    if let Some((id, _)) = shaft_of(shafts, item, gear) {
        return match built {
            Some(d) => (Some(d), format!("free on shaft {id}")),
            None => (None, format!("fused to shaft {id}: one body, no bore")),
        };
    }
    let Some(it) = k.items.get(item) else { return (None, String::new()) };
    if !gi::takes_details(it.kind) {
        return (built, "its own type's".to_string());
    }
    let s = it.typed(gear);
    match s.bore {
        2 => (number(app, &s.bore_d, ValueKind::Length, "Bore").ok().flatten().or(built), "its own".to_string()),
        1 => (None, "none: solid (its own)".to_string()),
        _ => {
            let block = k.links.block_of(item).map(|b| (b, &k.links.blocks()[b])).filter(|(_, b)| b.shaft_mode == 1);
            match block.and_then(|(b, bl)| Some((bl.title(b), number(app, &bl.shaft_d, ValueKind::Length, "Bore").ok().flatten()?))) {
                Some((title, d)) => (Some(built.unwrap_or(d)), format!("{title} (Bore only)")),
                None => (built, if built.is_some() { "auto: its bore circle or shaft line".to_string() } else { "none (auto)".to_string() }),
            }
        }
    }
}

/// What [`items_preview`] draws: the outline by item, each mesh's contact, each gear's side-A
/// arrow by item, each link's line and each block's shafts.
struct Preview {
    lines: Vec<(usize, Vec<[f64; 3]>)>,
    contacts: Vec<[[f64; 3]; 2]>,
    arrows: Vec<(usize, [[f64; 3]; 2])>,
    links: Vec<LinkLine>,
    shafts: Vec<BlockShaft>,
    bores: Vec<(usize, [f64; 3], [f64; 3], f64)>,
}

fn items_preview(app: &SolveApp, k: &Gear) -> Preview {
    let at = |c: [f64; 3], d: [f64; 3], s: f64| [0, 1, 2].map(|i| c[i] + d[i] * s);
    let replies = k.links.replies();
    let blocks = k.links.crate_blocks(app);
    let crate_items: Vec<gi::GearItem> =
        k.items.iter().enumerate().map(|(i, it)| it.crate_item(app, &crate::dialogs_gears_links::item_id(i))).collect();
    // Each gear where it will be built: sized with its block's settings, as the engine sizes it
    // (a side view's bevel pair at its block's module).
    let sized = solidcraft_gear::blocks::with_blocks(&crate_items, &blocks);
    let geoms: Vec<(gi::GearItem, Vec<gi::GearGeom>)> = crate_items.into_iter().zip(&sized).map(|(ci, s)| (ci, gi::gear_geoms(s))).collect();
    let (mut lines, mut contacts, mut arrows) = (Vec::new(), Vec::new(), Vec::new());
    let mut faces = BTreeMap::new();
    let mut tip_ends: Vec<TipEnd> = Vec::new();
    for (i, (ci, gs)) in geoms.iter().enumerate() {
        for (g, geo) in gs.iter().enumerate() {
            // (A member's settings with its block's filled in: its face, as it will be built.)
            let s = match solidcraft_gear::blocks::block_of(&blocks, i) {
                Some(b) => solidcraft_gear::blocks::block_settings(&blocks[b].settings, ci.kind, &ci.settings(g)),
                None => ci.settings(g),
            };
            let reply = replies.iter().find(|r| (r.item, r.gear) == (i, g));
            let m = reply.map(|r| r.module).filter(|m| *m > 0.0).or(gi::resolve_module(&blocks, i, &s).module).unwrap_or(1.0);
            let (fa, fb) = gi::face_extent(&s, m);
            faces.insert((i, g), (fa, fb));
            let Some(ax) = unit(geo.axis) else { continue };
            let reach = geo.radius.unwrap_or(5.0 * m);
            // Side A as the engine says it (its side_a), else the axis read from the picks.
            let side = k.built.iter().find(|b| (b.item, b.gear) == (i, g)).and_then(|b| b.side_a).and_then(unit).unwrap_or(ax);
            arrows.push((i, [geo.centre, at(geo.centre, side, (0.6 * reach).max(fa + 2.0 * m))]));
            let ax = side;
            let Some(r) = geo.radius else {
                // A rack or a worm: its line.
                if let Some((a, b)) = geo.line {
                    lines.push((i, vec![a, b]));
                }
                continue;
            };
            lines.push((i, ring_points(geo.centre, ax, r, fa)));
            lines.push((i, ring_points(geo.centre, ax, r, -fb)));
            if reply.is_some() {
                let shift = reply.and_then(|r| r.profile_shift).unwrap_or(0.0) * m;
                let (tip, root) = if geo.ring { (r - m + shift, r + 1.25 * m + shift) } else { (r + m + shift, r - 1.25 * m + shift) };
                for d in [tip, root] {
                    if d > 0.0 {
                        if d == tip {
                            tip_ends.push(TipEnd {
                                line: lines.len(),
                                item: i,
                                gear: g,
                                centre: geo.centre,
                                axis: ax,
                                h: fa,
                                out: 1.0,
                                tip,
                                ring: geo.ring,
                                span: (-fb, fa),
                            });
                            tip_ends.push(TipEnd {
                                line: lines.len() + 1,
                                item: i,
                                gear: g,
                                centre: geo.centre,
                                axis: ax,
                                h: -fb,
                                out: -1.0,
                                tip,
                                ring: geo.ring,
                                span: (-fb, fa),
                            });
                        }
                        lines.push((i, ring_points(geo.centre, ax, d, fa)));
                        lines.push((i, ring_points(geo.centre, ax, d, -fb)));
                    }
                }
            }
            let x = unit(cross(ax, if ax[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] })).unwrap_or([1.0, 0.0, 0.0]);
            let y = cross(ax, x);
            for q in 0..4 {
                let a = std::f64::consts::FRAC_PI_2 * f64::from(q);
                let p = [0, 1, 2].map(|j| geo.centre[j] + r * (a.cos() * x[j] + a.sin() * y[j]));
                lines.push((i, vec![at(p, ax, fa), at(p, ax, -fb)]));
            }
        }
    }
    // The tooth chamfer (the set's, a block's on its gears), as the build cuts it: on each
    // chamfered end the tip circle steps in by the size, and a second circle the size back from
    // the face, joined by short slanted lines.
    let size = number(app, &k.chamfer, ValueKind::Length, "Tooth chamfer").ok().flatten().filter(|c| *c > 0.0 && c.is_finite());
    let chamfers = solidcraft_gear::blocks::chamfer_groups(k.items.len(), &blocks, size);
    {
        for (n, e) in tip_ends.iter().enumerate() {
            let Some(c) = chamfers.iter().find(|(_, on)| on.contains(&e.item)).map(|x| x.0) else { continue };
            let side_ok = match k.chamfer_faces {
                1 => e.out > 0.0,
                2 => e.out < 0.0,
                _ => true,
            };
            let takes = matches!(
                geoms.get(e.item).map(|g| g.0.kind),
                Some(ItemKind::Spur | ItemKind::Helical | ItemKind::Herringbone | ItemKind::Compound | ItemKind::Internal | ItemKind::Rack)
            );
            if !side_ok || !takes {
                continue;
            }
            // An end against another layer of its compound that reaches past this tip: buried.
            let end = at(e.centre, e.axis, e.h);
            let buried = tip_ends.iter().enumerate().any(|(j, o)| {
                if j == n || o.item != e.item || o.gear == e.gear || o.out < 0.0 {
                    return false;
                }
                let t = dot(sub(end, o.centre), o.axis);
                let foot = at(o.centre, o.axis, t);
                len(sub(end, foot)) <= 1e-6 * (1.0 + o.tip) && t >= o.span.0 - 1e-6 && t <= o.span.1 + 1e-6 && o.tip > e.tip - c - 1e-9
            });
            if buried {
                continue;
            }
            let inner = if e.ring { e.tip + c } else { e.tip - c };
            if inner <= 0.0 {
                continue;
            }
            lines[e.line] = (e.item, ring_points(e.centre, e.axis, inner, e.h));
            let back = e.h - e.out * c;
            lines.push((e.item, ring_points(e.centre, e.axis, e.tip, back)));
            let x = unit(cross(e.axis, if e.axis[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] })).unwrap_or([1.0, 0.0, 0.0]);
            let y = cross(e.axis, x);
            for q in 0..8 {
                let a = std::f64::consts::FRAC_PI_4 * f64::from(q);
                let dir = [0, 1, 2].map(|j| a.cos() * x[j] + a.sin() * y[j]);
                lines.push((e.item, vec![at(at(e.centre, dir, inner), e.axis, e.h), at(at(e.centre, dir, e.tip), e.axis, back)]));
            }
        }
    }
    // Each mesh link's contact: where the two pitch circles touch, across the faces. Each link
    // (and suggested link) drawn from one gear to the other, through the contact of a mesh.
    let block_of = |i: usize| k.links.block_of(i);
    let suggested = k.links.suggested().iter().map(|s| ((s.a, s.a_gear, s.b, s.b_gear, if s.kind == "shaft" { "shaft" } else { "mesh" }), true));
    let mut links = Vec::new();
    for (l, only_suggested) in k.links.all().into_iter().map(|l| (l, false)).chain(suggested) {
        let (a, ag, b, bg, kind) = l;
        let (Some(ga), Some(gb)) = (geoms.get(a).and_then(|g| g.1.get(ag)), geoms.get(b).and_then(|g| g.1.get(bg))) else { continue };
        let mid = [0, 1, 2].map(|j| 0.5 * (ga.centre[j] + gb.centre[j]));
        let (mut points, mut label_at) = (vec![ga.centre, gb.centre], mid);
        if kind == "mesh" {
            let (base, other) = if gb.ring { (gb, ga) } else { (ga, gb) };
            if let (Some(r), Some(_), Some(dir), Some(ax)) =
                (base.radius, other.radius, unit([0, 1, 2].map(|j| other.centre[j] - base.centre[j])), unit(ga.axis))
            {
                let p = at(base.centre, dir, r);
                if !only_suggested {
                    let (fa, fb) = faces.get(&(a, ag)).copied().unwrap_or((0.0, 0.0));
                    contacts.push([at(p, ax, fa), at(p, ax, -fb)]);
                }
                points = vec![ga.centre, p, gb.centre];
                label_at = p;
            }
        }
        let note = k.links.note_of(&l);
        let error = note.is_some_and(|n| n.error.is_some());
        let label = match note.and_then(|n| n.ratio) {
            _ if only_suggested => format!("{} · suggested", if kind == "shaft" { "same shaft" } else { "mesh" }),
            _ if error => "⚠ see Links".to_string(),
            Some(r) if kind == "mesh" => format!("{} : 1", fmt_ratio(r.abs())),
            _ if kind == "shaft" => "same shaft".to_string(),
            _ => "mesh".to_string(),
        };
        let block = block_of(a).filter(|x| Some(*x) == block_of(b));
        links.push(LinkLine { link: l, points, at: label_at, label, block, suggested: only_suggested, error });
    }
    let items: Vec<gi::GearItem> = geoms.iter().map(|g| g.0.clone()).collect();
    // With the dialog's links, as the engine plans them: a gear they turn at another speed is
    // free on its block's shaft.
    let item_links: Vec<gi::ItemLink> = k
        .links
        .all()
        .into_iter()
        .filter_map(|(a, ag, b, bg, kind)| {
            Some(gi::ItemLink { a: gi::GearRef::new(a, ag), b: gi::GearRef::new(b, bg), kind: gi::LinkKind::parse(kind)? })
        })
        .collect();
    let shafts = solidcraft_gear::blocks::block_shafts_linked(&items, &item_links, &blocks);
    // Each bore cut (a gear fused to its shaft has none).
    let mut bores = Vec::new();
    for (i, (_, gs)) in geoms.iter().enumerate() {
        for (g, geo) in gs.iter().enumerate() {
            if let (Some(d), Some(ax)) = (bore_of(app, k, &shafts, i, g).0, unit(geo.axis)) {
                bores.push((i, geo.centre, ax, d));
            }
        }
    }
    Preview { lines, contacts, arrows, links, shafts, bores }
}

/// Each gear's outline `gear.calculate` gives (`outlines`): pitch, tip and root circles at its
/// back and front faces with four lines between the pitch circles; a bevel's pitch cone from
/// its heel to its toe (towards its apex). By the outline's `item` (else its `index`).
fn outlines_of(r: &Value) -> Vec<(usize, Vec<[f64; 3]>)> {
    let p3 = |v: Option<&Value>| -> Option<[f64; 3]> {
        let a = v?.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    };
    let mut out = Vec::new();
    for o in r.get("outlines").and_then(Value::as_array).into_iter().flatten() {
        let (Some(c), Some(ax)) = (p3(o.get("center")), p3(o.get("axis"))) else { continue };
        let num = |k: &str| o.get(k).and_then(Value::as_f64);
        let member = o
            .get("item")
            .and_then(crate::dialogs_gears_links::item_index)
            .or_else(|| o.get("index").and_then(Value::as_u64).map(|i| i as usize))
            .unwrap_or(0);
        let Some(z) = unit(ax) else { continue };
        let x0 = if z[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let Some(x) = unit(cross(cross(z, x0), z)) else { continue };
        let y = cross(z, x);
        let at = |r: f64, a: f64, h: f64| [0, 1, 2].map(|i| c[i] + r * (a.cos() * x[i] + a.sin() * y[i]) + h * z[i]);
        let ring = |r: f64, h: f64| (0..=48).map(|i| at(r, std::f64::consts::TAU * f64::from(i) / 48.0, h)).collect::<Vec<_>>();
        let fw = num("face_width").unwrap_or(0.0);
        let pitch = num("pitch_diameter").unwrap_or(0.0) / 2.0;
        let toe = num("toe_pitch_diameter").map(|d| d / 2.0);
        let apex = p3(o.get("apex"));
        let (h1, r1) = match (toe, apex) {
            (Some(t), Some(a)) => {
                let along = [0, 1, 2].map(|i| a[i] - c[i]).iter().zip(z).map(|(d, zz)| d * zz).sum::<f64>();
                (along * (1.0 - t / pitch.max(1e-9)), t)
            }
            _ => (fw, pitch),
        };
        for key in ["tip_diameter", "root_diameter"] {
            if let Some(d) = num(key) {
                out.push((member, ring(d / 2.0, 0.0)));
                if toe.is_none() {
                    out.push((member, ring(d / 2.0, fw)));
                }
            }
        }
        out.push((member, ring(pitch, 0.0)));
        out.push((member, ring(r1, h1)));
        for q in 0..4 {
            let a = std::f64::consts::FRAC_PI_2 * f64::from(q);
            out.push((member, vec![at(pitch, a, 0.0), at(r1, a, h1)]));
        }
    }
    out
}

/// Each mesh's contact `gear.calculate` gives (`contacts`: {a, b} in the world; a point when they
/// are the same).
fn contacts_of(r: &Value) -> Vec<[[f64; 3]; 2]> {
    let p3 = |v: &Value| -> Option<[f64; 3]> {
        let a = v.as_array()?;
        Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?])
    };
    r.get("contacts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| Some([p3(c.get("a")?)?, p3(c.get("b").unwrap_or(c.get("a")?))?]))
        .collect()
}

/// What is drawn over the viewport while the dialog is open: the outline in each gear's colour,
/// each gear's picked geometry (thicker; the hovered card's thickest), each mesh's contact, each
/// link from gear to gear with its ratio (in its block's colour; a hovered Links row lit, the
/// suggested ones dashed), each block's shafts, and the active gear's side-A arrows.
pub fn overlay(painter: &egui::Painter, proj: &crate::viewport::Proj, k: &Gear) {
    let to = |p: &[f64; 3]| proj.to_screen(cad_values::Vec3::new(p[0], p[1], p[2]));
    // The gears lit: the hovered card's, or both of a hovered link's.
    let hovered = k.link_hovered;
    let lit_item = |i: usize| k.card_hovered == Some(i) || hovered.is_some_and(|l| l.0 == i || l.2 == i);
    let any_lit = k.card_hovered.is_some() || hovered.is_some();
    for (item, line) in &k.shape {
        let pts: Vec<egui::Pos2> = line.iter().filter_map(to).collect();
        if pts.len() == line.len() && pts.len() >= 2 {
            let color = if any_lit && !lit_item(*item) { item_color(*item).gamma_multiply(0.35) } else { item_color(*item) };
            painter.add(egui::Shape::line(pts, egui::Stroke::new(if line.len() == 2 { 1.0 } else { 1.4 }, color)));
        }
    }
    let mut placed: Vec<egui::Rect> = Vec::new();
    for (item, line, label) in &k.picked {
        let width = if lit_item(*item) {
            5.0
        } else if k.active == Some(*item) {
            3.0
        } else {
            2.2
        };
        let color = item_color(*item);
        let pts: Vec<egui::Pos2> = line.iter().filter_map(to).collect();
        if pts.len() != line.len() || pts.is_empty() {
            continue;
        }
        match pts.as_slice() {
            [p] => {
                painter.circle_filled(*p, width + 2.0, color);
            }
            _ => {
                painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(width, color)));
            }
        }
        // Which gear and which of its slots this sketch piece is ("B · shaft line"), by its
        // highest point on screen (a line: its middle). With many gears, only the active or
        // hovered one's, so the labels don't pile up.
        if k.items.len() > 4 && k.active != Some(*item) && !lit_item(*item) {
            continue;
        }
        let at =
            if pts.len() == 2 { pts[0] + (pts[1] - pts[0]) * 0.5 } else { pts.iter().copied().fold(pts[0], |a, p| if p.y < a.y { p } else { a }) };
        let font = egui::FontId::proportional(11.0);
        let g = painter.layout_no_wrap(label.clone(), font, color);
        let mut r = egui::Align2::CENTER_BOTTOM.anchor_size(at - egui::vec2(0.0, 4.0), g.size()).expand2(egui::vec2(4.0, 1.0));
        // (Labels that would overlap are stacked upwards.)
        for _ in 0..8 {
            if !placed.iter().any(|p: &egui::Rect| p.intersects(r)) {
                break;
            }
            r = r.translate(egui::vec2(0.0, -(r.height() + 2.0)));
        }
        placed.push(r);
        painter.rect_filled(r, 3.0, egui::Color32::from_black_alpha(170));
        painter.galley(r.min + egui::vec2(4.0, 1.0), g, color);
    }
    // The housing cutout: the swept envelopes filled translucent, the seats in their gears' colours.
    for (item, line) in &k.cutout_rings {
        let pts: Vec<egui::Pos2> = line.iter().filter_map(to).collect();
        if pts.len() != line.len() || pts.len() < 3 {
            continue;
        }
        match item {
            None => {
                let grey = egui::Color32::from_rgba_unmultiplied(170, 180, 195, 38);
                painter.add(egui::Shape::convex_polygon(pts.clone(), grey, egui::Stroke::NONE));
                painter.add(egui::Shape::line(pts, egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(170, 180, 195, 120))));
            }
            Some(i) => {
                painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0, item_color(*i))));
            }
        }
    }
    // Each mesh's contact: highlighted.
    let contact = egui::Color32::from_rgb(255, 210, 40);
    for [a, b] in &k.contacts {
        if let (Some(pa), Some(pb)) = (to(a), to(b)) {
            if solidcraft_kernel::services::forms_view_queries::pixel_distance(pa.into(), pb.into()) < 1.0 {
                painter.circle_filled(pa, 4.0, contact);
            } else {
                painter.line_segment([pa, pb], egui::Stroke::new(3.0, contact));
            }
        }
    }
    // Each block's shafts: a bar along the axis in the block's colour, its Ø and block named.
    let font = egui::FontId::proportional(11.0);
    let tag = |at: egui::Pos2, text: String, color: egui::Color32| {
        let g = painter.layout_no_wrap(text, font.clone(), color);
        let r = egui::Align2::CENTER_CENTER.anchor_size(at, g.size()).expand2(egui::vec2(4.0, 1.0));
        painter.rect_filled(r, 3.0, egui::Color32::from_black_alpha(170));
        painter.galley(r.min + egui::vec2(4.0, 1.0), g, color);
    };
    for (sh, id) in k.block_shafts.iter().zip(solidcraft_gear::blocks::shaft_ids(&k.block_shafts)) {
        let (Some(pa), Some(pb)) = (to(&sh.a), to(&sh.b)) else { continue };
        let color = block_color(sh.block);
        painter.line_segment([pa, pb], egui::Stroke::new(7.0, color.gamma_multiply(0.45)));
        painter.line_segment([pa, pb], egui::Stroke::new(1.5, color));
        let name = match id {
            Some(id) => format!("Shaft {id}"),
            None => sh.existing.map(|i| format!("Shaft line of {}", crate::dialogs_gears_links::item_id(i))).unwrap_or_default(),
        };
        tag(pb, format!("{name} Ø{}", fmt(sh.diameter)), color);
    }
    // Each bore cut (only where one is): a dashed white ring at the gear's centre plane.
    let bore_ink = egui::Color32::from_rgb(235, 235, 240);
    let few = k.bores.len() <= 6;
    for (item, centre, axis, d) in &k.bores {
        let ring: Vec<egui::Pos2> = ring_points(*centre, *axis, d / 2.0, 0.0).iter().filter_map(to).collect();
        if ring.len() < 3 {
            continue;
        }
        painter.extend(egui::Shape::dashed_line(&ring, egui::Stroke::new(1.5, bore_ink), 3.0, 3.0));
        if few || lit_item(*item) || k.active == Some(*item) {
            let top = ring.iter().copied().fold(ring[0], |a, p| if p.y < a.y { p } else { a });
            tag(top + egui::vec2(0.0, -10.0), format!("Bore Ø{}", fmt(*d)), bore_ink);
        }
    }
    // Each link from gear to gear: in its block's colour (grey across blocks), dashed while only
    // suggested, red when wrong; the hovered row's thick and bright, with its label.
    let plain = egui::Color32::from_rgb(200, 205, 215);
    let labelled = k.link_lines.len() <= 8;
    for l in &k.link_lines {
        let pts: Vec<egui::Pos2> = l.points.iter().filter_map(to).collect();
        if pts.len() != l.points.len() || pts.len() < 2 {
            continue;
        }
        let on = hovered == Some(l.link) && !l.suggested;
        let color = if on {
            egui::Color32::from_rgb(255, 210, 40)
        } else if l.error {
            egui::Color32::from_rgb(230, 70, 60)
        } else {
            l.block.map_or(plain, block_color)
        };
        let color = if hovered.is_some() && !on { color.gamma_multiply(0.45) } else { color };
        let stroke = egui::Stroke::new(
            if on {
                4.0
            } else if l.suggested {
                1.2
            } else {
                2.0
            },
            color,
        );
        if l.suggested {
            painter.extend(egui::Shape::dashed_line(&pts, stroke, 6.0, 4.0));
        } else {
            painter.add(egui::Shape::line(pts.clone(), stroke));
        }
        for p in [pts[0], pts[pts.len() - 1]] {
            painter.circle_filled(p, if on { 4.0 } else { 2.5 }, color);
        }
        if (on || (labelled && !l.suggested))
            && let Some(at) = to(&l.at)
        {
            tag(at + egui::vec2(0.0, -12.0), l.label.clone(), color);
        }
    }
    // The active gear's side A (decision 4): an arrow from its centre along its axis, marked "A".
    let side_a = egui::Color32::from_rgb(60, 200, 120);
    for (item, [a, b]) in &k.arrows {
        if k.active != Some(*item) && !lit_item(*item) {
            continue;
        }
        let Some((pa, pb)) = to(a).zip(to(b)) else { continue };
        let len = solidcraft_kernel::services::forms_view_queries::pixel_distance(pa.into(), pb.into());
        if len > 2.0 {
            painter.arrow(pa, pb - pa, egui::Stroke::new(2.0, side_a));
            // The "A" 8 points beyond the arrow's tip.
            painter.text(pb + (pb - pa) * (8.0 / len), egui::Align2::CENTER_CENTER, "A", egui::FontId::proportional(12.0), side_a);
        }
    }
}

/// Once a frame: what a Gear dialog asked for, and the dialog back on a sketch opened from it
/// once its editing ends.
pub fn tick(app: &mut SolveApp) {
    let asked = match app.dialog.as_mut() {
        Some(d) => match &mut d.kind {
            Kind::Gears(g) => g.action.take().map(|a| (a, g.clone())),
            _ => None,
        },
        None => None,
    };
    if let Some((Action::EditSketch(sketch), g)) = asked {
        let inputs = app.dialog.as_ref().map(|d| d.inputs.iter().map(|i| i.items.clone()).collect()).unwrap_or_default();
        crate::dialogs::cancel(app);
        app.dialog = None;
        let document = app.session.document_id.clone();
        app.gear_after_sketch = Some(AfterSketch { sketch, opened: false, prompted: false, document, inputs, dialog: *g });
        app.edit_sketch(sketch);
        return;
    }
    // The dialog back once the sketch opened from it is finished, in the design it was open in
    // (another design's frames leave it waiting).
    let Some(after) = app.gear_after_sketch.as_mut() else { return };
    if after.document != app.session.document_id {
        return;
    }
    if matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Gears(_))) {
        app.gear_after_sketch = None;
        return;
    }
    if app.session.active_sketch == Some(after.sketch) {
        after.opened = true;
        return;
    }
    if app.tree.redefine == Some(after.sketch) {
        after.prompted = true;
        return;
    }
    if (after.opened || after.prompted) && app.session.active_sketch.is_none() && app.dialog.is_none() && app.tool.is_none() {
        let inputs = std::mem::take(&mut after.inputs);
        app.start("gear.create");
        // Both selection rows as they were, before the form syncs its picks.
        if let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, Kind::Gears(_))) {
            for (input, items) in d.inputs.iter_mut().zip(inputs) {
                input.items = items;
            }
        }
        app.gear_after_sketch = None;
    }
}

#[cfg(test)]
#[path = "dialogs_gears_tests.rs"]
mod tests;
