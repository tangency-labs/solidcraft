//! Sheet metal dialogs: Flange (base from profiles, edge flanges from picked edges, contour from
//! open sketch lines; the picks decide which), Tab (profiles on a face of a sheet join it), Hem, Unfold and Refold, Convert to Sheet Metal,
//! Sheet Metal Rules (the rule manager) and Create Flat Pattern (a flat view of the part with
//! its bend lines, the bend table and DXF export).

use crate::dialogs::put;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::tool_form::{Accessory, Content, Control, Field, Report};
use cad_geom::det::DetMath;
use cad_values::{Vec2, Vec3};
use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::hardware_catalog::{HardwareKind, hardware_size, hardware_sizes_of};
use solidcraft_engine::doc::sheet::SheetRule;
use solidcraft_engine::doc::{CornerJoinKind, FeatureKind, FoldSide, ModelState, ProfileSel, SheetEdgeName};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::io::{DxfExportProfile, DxfLinetype, DxfRole, DxfRoleStyle};
use solidcraft_ui_intent::form::{CardDelete, Quantity};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, edge_sel, edge_sel_on, face_sel, profile_indices};
use crate::selection::{AXES, BODIES, CURVES, EDGES, FACES, PLANAR_FACES, PROFILES, SelInput, SelectionExt as _, items, point_value as pt};
use solidcraft_theme::Tokens;

const PERFORATION_PATTERNS: [&str; 2] = ["staggered", "square"];
const PERFORATION_LABELS: [&str; 2] = ["ui.perforate_staggered", "ui.perforate_square"];

/// The kinds of press-in hardware the dialog offers, in the table's order, and their labels.
const HARDWARE_KINDS: [HardwareKind; 4] = [HardwareKind::Nut, HardwareKind::FlushNut, HardwareKind::Stud, HardwareKind::Standoff];
const HARDWARE_LABELS: [&str; 4] = ["ui.hardware_kind_nut", "ui.hardware_kind_flush_nut", "ui.hardware_kind_stud", "ui.hardware_kind_standoff"];
/// What the Hardware dialog passes on to the command's own keys, and the keys it keeps to itself.
const HARDWARE_OWN_KEYS: [&str; 5] = ["single_point", "flip", "position_exprs", "all_points", "diameter_for"];

const CORNER_KINDS: [CornerJoinKind; 3] = [CornerJoinKind::Butt, CornerJoinKind::PartialOverlap, CornerJoinKind::FullOverlap];

/// The id of the Jog window's "Measure" row (how the offset is measured). Its own id (#28027):
/// the bare label "Measure" is the Measure command's. A language that has no text for the row
/// yet shows its word for Measure, as it did before, not the English one.
pub(crate) fn jog_measure_label() -> &'static str {
    const OWN: &str = "ui.sheet_jog.measure";
    let untranslated = solidcraft_ui_text::tr_by_id(OWN) == solidcraft_ui_text::Locale::for_language("en").text(OWN);
    if untranslated && solidcraft_ui_text::language() != "en" { "ui.measure" } else { OWN }
}

const FOLD_POSITIONS: [&str; 4] = ["centerline", "start", "end", "mould"];
const FOLD_POSITION_LABELS: [&str; 4] = ["Centerline", "Start of Bend", "End of Bend", "Outside Mould Line"];
const JOG_MEASURES: [&str; 3] = ["outside", "inside", "faces"];
const JOG_MEASURE_LABELS: [&str; 3] = ["Outside", "Inside", "Faces"];
const JOG_POSITIONS: [&str; 3] = ["start", "middle", "end"];
const JOG_POSITION_LABELS: [&str; 3] = ["Start of Jog", "Middle of Jog", "End of Jog"];
/// The flange types' messages, by the type's index (Base, Edge, Contour).
const FLANGE_TYPES: [&str; 3] = ["sheet.flange_type_base", "sheet.flange_type_edge", "sheet.flange_type_contour"];
const CONTOUR_ORIENTATIONS: [&str; 3] = ["ui.center", "sheet.flange.side_1", "sheet.flange.side_2"];
const CONTOUR_ORIENTATION_VALUES: [&str; 3] = ["center", "side1", "side2"];
const CONTOUR_DIRECTIONS: [&str; 2] = ["ui.one_side", "ui.symmetric"];
const POSITIONS: [&str; 5] = ["inside", "outside", "middle", "material_outside", "tangent"];
const POSITION_LABELS: [&str; 5] = ["Inside", "Outside", "Middle", "Material Outside", "Tangent to Edge"];
/// Where an edge flange's height is measured from (`height_from`; the first is the default).
const HEIGHT_FROM: [&str; 3] = ["outer", "inner", "tangent"];
const HEIGHT_FROM_LABELS: [&str; 3] = ["Outer Sharp", "Inner Sharp", "Tangent"];
/// Rule fields the manager edits (parameter name, label). The 90° value comes last, so the others
/// keep their places; it is drawn in place of the K Factor row when the rule unfolds by bend
/// deduction or allowance.
pub(crate) const RULE_FIELDS: [(&str, &str); 9] = [
    ("thickness", "Thickness"),
    ("k_factor", "K Factor"),
    ("bend_radius", "Bend Radius"),
    ("relief_width", "Relief Width"),
    ("relief_depth", "Relief Depth"),
    ("corner_relief", "Corner Relief"),
    ("hem_gap", "Hem Gap"),
    ("gap", "Flange Gap"),
    ("unfold_value", "Bend Deduction at 90°"),
];
/// Where the manager's rule gets its K-factor (the rule's `unfold_method`) and their labels.
pub(crate) const UNFOLD_METHODS: [&str; 3] = ["k_factor", "deduction", "allowance"];
const UNFOLD_METHOD_LABELS: [&str; 3] = ["K Factor", "Bend Deduction", "Bend Allowance"];
/// The 90° value's label, by the unfold method (none for the K-factor).
const UNFOLD_VALUE_LABELS: [&str; 3] = ["", "Bend Deduction at 90°", "Bend Allowance at 90°"];
/// The corner relief shapes the manager offers (the rule's `corner_relief_shape`) and their labels.
pub(crate) const RELIEF_SHAPES: [&str; 4] = ["notch", "round", "rectangular", "tear"];
const RELIEF_SHAPE_LABELS: [&str; 4] = ["Notch", "Round", "Rectangular", "Tear"];
/// The bend relief shapes the manager offers (the rule's `bend_relief_shape`) and their labels.
pub(crate) const BEND_RELIEF_SHAPES: [&str; 3] = ["rectangular", "obround", "tear"];
const BEND_RELIEF_SHAPE_LABELS: [&str; 3] = ["Rectangular", "Obround", "Tear"];
/// How the manager's rule reads bend angles in the DXF bend notes (the rule's `angle_display`)
/// and their labels.
pub(crate) const ANGLE_DISPLAYS: [&str; 2] = ["bend", "included"];
const ANGLE_DISPLAY_LABELS: [&str; 2] = ["Bend", "Included"];
/// The manager's unfold choice for a rule's `unfold_method` (the K-factor for an unknown one).
pub(crate) fn unfold_index(method: &str) -> usize {
    let method = solidcraft_engine::doc::sheet::UnfoldMethod::parse(method).unwrap_or_default();
    UNFOLD_METHODS.iter().position(|m| *m == method.name()).unwrap_or(0)
}
/// Switching the manager's Unfold choice keeps the part as it is, whichever way it goes, so the
/// user starts from the equivalent and types their chart's value over it, with no error before
/// they have typed:
/// - K Factor to Bend Deduction or Bend Allowance: the 90° field gets the value the K Factor field
///   gives now. A value left there by an earlier choice is replaced unless it already says that
///   K-factor for the new choice (so a typed `3.2 mm` comes back as typed).
/// - Deduction to allowance, or back: the value is converted.
/// - A chart choice to K Factor: the K Factor field gets the K-factor the 90° value works out to.
///
/// `main` holds the rule's fields in `RULE_FIELDS` order (thickness, K Factor, bend radius, …) and
/// `extra` the 90° value. `Thickness` in the bend radius is the rule's thickness, as the rule
/// itself reads it. A field that does not evaluate leaves everything as typed.
pub(crate) fn switch_unfold(doc: &solidcraft_engine::doc::Document, main: &mut [String], extra: &mut [String], from: usize, to: usize) {
    use solidcraft_engine::doc::{expr::Kind as Ek, sheet::UnfoldMethod};
    /// Two K-factors that give the same flat pattern to well under a nanometre.
    const SAME_K: f64 = 1e-9;
    let method = |i: usize| UNFOLD_METHODS.get(i).and_then(|m| UnfoldMethod::parse(m));
    let length = |text: &str| crate::length_input::eval(doc, text, Ek::Length).ok().filter(|v| v.is_finite());
    let (Some(from), Some(to), Some(field)) = (method(from), method(to), extra.first_mut()) else { return };
    let Some(thickness) = main.first().and_then(|t| length(t)) else { return };
    let Some(radius) = crate::sheet_rule_library::radius_mm(main, doc, thickness).filter(|r| r.is_finite()) else { return };
    let typed_k = main.get(1).and_then(|t| doc.eval(t, Ek::Unitless).ok()).filter(|k| k.is_finite());
    let chart_k = |chart: UnfoldMethod, field: &str| length(field).and_then(|v| chart.k_factor(v, thickness, radius)).filter(|k| k.is_finite());
    match (from, to) {
        (UnfoldMethod::KFactor, chart) => {
            let Some(k) = typed_k else { return };
            let says_k = chart_k(chart, field).is_some_and(|have| (have - k).abs() < SAME_K);
            if !says_k && let Some(value) = chart.value(k, thickness, radius).filter(|v| v.is_finite()) {
                *field = crate::length_input::precise(doc, value);
            }
        }
        (chart, UnfoldMethod::KFactor) => {
            // A value outside 0 to 1 is the rule's own error to report: the K Factor field stays.
            let Some(k) = chart_k(chart, field).filter(|k| (0.0..=1.0).contains(k)) else { return };
            if typed_k.is_none_or(|have| (have - k).abs() >= SAME_K)
                && let Some(k_field) = main.get_mut(1)
            {
                let text = format!("{k:.12}");
                let text = text.trim_end_matches('0').trim_end_matches('.');
                *k_field = if text.is_empty() { "0".into() } else { text.into() };
            }
        }
        (chart, other) => {
            if let Some(value) = chart_k(chart, field).and_then(|k| other.value(k, thickness, radius)).filter(|v| v.is_finite()) {
                *field = crate::length_input::precise(doc, value);
            }
        }
    }
}
/// The corner relief shapes an edge flange offers: the rule's (index 0, nothing of its own), then
/// the shapes of `RELIEF_SHAPES` in order.
/// Which way a further bend turns, against the bend before it.
const BEND_WAY_LABELS: [&str; 2] = ["Same way", "Other way"];
const FLANGE_RELIEF_LABELS: [&str; 5] = ["Rule", "Notch", "Round", "Rectangular", "Tear"];
/// The bend relief shapes an edge flange offers: the rule's (index 0, nothing of its own), then
/// the shapes of `BEND_RELIEF_SHAPES` in order.
const FLANGE_BEND_RELIEF_LABELS: [&str; 4] = ["Rule", "Rectangular", "Obround", "Tear"];

/// The DXF profile chosen in the Flat Pattern panel: the file, and what reading it gave (the
/// reader's message when the file cannot be used). Export DXF passes the file to
/// `sheet.export_dxf` as its `profile`, and the command reads it again.
#[derive(Clone, Debug)]
pub struct DxfProfileChoice {
    pub path: String,
    pub read: Result<DxfExportProfile, String>,
}

impl DxfProfileChoice {
    pub(crate) fn open(path: String) -> Self {
        let read = solidcraft_engine::io::vfs::read(&path, solidcraft_engine::io::MAX_DXF_PROFILE_BYTES)
            .map_err(|e| e.to_string())
            .and_then(|bytes| DxfExportProfile::read(&bytes).map_err(|e| e.to_string()));
        Self { path, read }
    }

    /// The profile's own name, or its file's name when it has none or cannot be read.
    fn shown(&self) -> &str {
        match &self.read {
            Ok(profile) if !profile.name().is_empty() => profile.name(),
            _ => self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path),
        }
    }
}

/// The message of each role of a DXF profile.
fn dxf_role_label(role: DxfRole) -> &'static str {
    match role {
        DxfRole::Outline => "sheet.dxf_profile.role.outline",
        DxfRole::Cut => "sheet.dxf_profile.role.cut",
        DxfRole::CutText => "sheet.dxf_profile.role.cut_text",
        DxfRole::Etch => "sheet.dxf_profile.role.etch",
        DxfRole::BendUp => "sheet.dxf_profile.role.bend_up",
        DxfRole::BendDown => "sheet.dxf_profile.role.bend_down",
        DxfRole::BendNotes => "sheet.dxf_profile.role.bend_notes",
        DxfRole::Pockets => "sheet.dxf_profile.role.pockets",
        DxfRole::Perforation => "sheet.dxf_profile.role.perforation",
        DxfRole::Roll => "sheet.dxf_profile.role.roll",
        DxfRole::FormUp => "sheet.dxf_profile.role.form_up",
        DxfRole::FormDown => "sheet.dxf_profile.role.form_down",
    }
}

/// The roles `profile` writes otherwise than the standard layers do, each with how it is written
/// (`None`: left out of the file).
pub(crate) fn dxf_profile_changes(profile: &DxfExportProfile) -> Vec<(DxfRole, Option<&DxfRoleStyle>)> {
    let standard = DxfExportProfile::neutral();
    DxfRole::ALL
        .iter()
        .copied()
        .filter_map(|role| {
            let style = profile.role(role)?;
            (standard.role(role) != Some(style)).then_some((role, style.on.then_some(style)))
        })
        .collect()
}

/// The Flat Pattern panel's DXF profile rows: the chosen profile, the buttons that choose a file
/// or go back to the standard layers, and why a profile cannot be used. What a profile changes
/// is listed by `dxf_profile_change_rows`, below the export buttons.
/// True when the profile was dropped here: what the last export said no longer applies.
fn dxf_profile_rows(app: &mut SolveApp, host: &mut impl ToolBody, profile: &mut Option<DxfProfileChoice>) -> bool {
    let mut choose = false;
    let mut dropped = false;
    let label = tr!("sheet.dxf_profile.label");
    let shown = profile.as_ref().map(DxfProfileChoice::shown);
    let value = Field::value("sheet_dxf_profile", label, shown.unwrap_or(tr!("sheet.dxf_profile.none")));
    let value = match profile.as_ref() {
        Some(choice) => value.with_help(choice.path.as_str()),
        None => value,
    };
    let mut fields = vec![
        value,
        Field::action("sheet_dxf_profile_choose", tr!("sheet.dxf_profile.choose"), true, &mut choose).with_help(tr!("sheet.dxf_profile.hint")),
    ];
    if profile.is_some() {
        fields.push(Field::action("sheet_dxf_profile_clear", tr!("sheet.dxf_profile.clear"), true, &mut dropped));
    }
    render(host, fields);
    if choose {
        app.pick_file(label, &["json"], |app, path| {
            if let Some(path) = path {
                choose_dxf_profile(app, path);
            }
        });
    }
    if dropped {
        *profile = None;
    }
    if let Some(DxfProfileChoice { read: Err(e), .. }) = profile.as_ref() {
        let rows = [Report::Error(tr!("sheet.dxf_profile.error", error = e.as_str()).to_string())];
        render(host, [Field::content("sheet_dxf_profile_error", Content::Report(&rows))]);
    }
    dropped
}

/// What the chosen profile changes, one row for each role it writes otherwise than the standard
/// layers do. A foldable section drawn below the export buttons: however long the list, it never
/// pushes Export DXF… out of reach.
fn dxf_profile_change_rows(host: &mut impl ToolBody, profile: Option<&DxfProfileChoice>) {
    use solidcraft_ui_text::tr;
    let Some(DxfProfileChoice { read: Ok(read), .. }) = profile else { return };
    let changes = dxf_profile_changes(read);
    if changes.is_empty() {
        render(host, [Field::hint("sheet_dxf_profile_same", tr!("sheet.dxf_profile.same"))]);
        return;
    }
    let values: Vec<_> = changes
        .into_iter()
        .map(|(role, style)| {
            let text = match style {
                Some(style) => {
                    let linetype = tr(match style.linetype {
                        DxfLinetype::Continuous => msg!("sheet.dxf_profile.linetype.continuous"),
                        DxfLinetype::Dashed => msg!("sheet.dxf_profile.linetype.dashed"),
                        DxfLinetype::Hidden => msg!("sheet.dxf_profile.linetype.hidden"),
                    });
                    tr!("sheet.dxf_profile.style", layer = style.layer.as_str(), color = &style.color.to_string(), linetype = linetype)
                }
                None => tr!("sheet.dxf_profile.off").to_string(),
            };
            // The value wraps: a long layer name is never cut short.
            (dxf_role_label(role), text)
        })
        .collect();
    let children = values.iter().map(|(id, text)| Field::value(id, solidcraft_ui_text::tr_by_id(id), text)).collect();
    render(
        host,
        [Field::accessory(
            "dxf_profile_changes",
            Accessory::CountedSection { label: tr!("sheet.dxf_profile.changes"), expanded: true, count: values.len(), children },
        )],
    );
}

/// The chosen profile's file for an export, read again first: the file may have been edited since
/// it was chosen, and the panel shows what is exported. `None`: no profile, the standard layers.
/// An error is the message for a profile that cannot be used: nothing is exported with the
/// standard layers for a cutter that expects its own.
fn dxf_profile_checked(profile: &mut Option<DxfProfileChoice>) -> Result<Option<&str>, String> {
    if let Some(choice) = profile.as_mut() {
        *choice = DxfProfileChoice::open(std::mem::take(&mut choice.path));
    }
    match profile.as_ref() {
        Some(DxfProfileChoice { read: Err(_), .. }) => Err(tr!("sheet.dxf_profile.fix_first").to_string()),
        choice => Ok(choice.map(|c| c.path.as_str())),
    }
}

/// The file picked for the Flat Pattern panel's DXF profile: read now, so the panel shows what
/// it changes or why it cannot be used before anything is exported.
pub(crate) fn choose_dxf_profile(app: &mut SolveApp, path: String) {
    if let Some(d) = app.dialog.as_mut()
        && let Kind::Sheet(Sm::FlatPattern { profile, status, .. }) = &mut d.kind
    {
        *profile = Some(DxfProfileChoice::open(path));
        // What the last export said was about the profile before this one.
        *status = None;
    }
}

/// Choices for one export. They are never saved in Preferences or in the design.
#[derive(Clone, Copy, Debug)]
pub struct DxfExportOptions {
    units: usize,
    bend_lines: bool,
    markings: bool,
    /// Set from the flat-pattern panel's Hardware notes option (#17752); off elsewhere.
    hardware_notes: bool,
}

impl Default for DxfExportOptions {
    fn default() -> Self {
        Self { units: 0, bend_lines: true, markings: true, hardware_notes: false }
    }
}

impl DxfExportOptions {
    /// The choices as `sheet.export_dxf` takes them.
    fn write(self, params: &mut Value) {
        params["units"] = json!(if self.units == 1 { "inches" } else { "mm" });
        params["bend_lines"] = json!(self.bend_lines);
        params["markings"] = json!(self.markings);
        if self.hardware_notes {
            params["hardware_notes"] = json!(true);
        }
    }
}

/// The junction reliefs a segment offers (`sheet.flange`'s `segments[].relief.shape`) and their
/// labels. Index 0 is no relief, which the dialog writes as no `relief` key at all.
const SEGMENT_RELIEFS: [&str; 6] = ["", "notch", "straight", "rectangular", "obround", "tear"];
const SEGMENT_RELIEF_LABELS: [&str; 5] = ["None", "Straight", "Rectangular", "Obround", "Tear"];

/// One stretch of a picked edge in the Flange dialog: `from`…`to` as fractions of the stretch the
/// sheet still has of the edge, and the stretch's own angle, height and side (text, as typed).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SegmentRow {
    /// A stretch keeps its field identities when another stretch is removed.
    id: u64,
    pub from: String,
    pub to: String,
    pub angle: String,
    pub height: String,
    /// The stretch's own side where it has one: `Some(true)` turns its bend the other way than the
    /// sheet's top face (as the feature's `flip` does), `Some(false)` turns it toward that face,
    /// and `None` follows the feature's `flip`. An explicit `false` under a flipped feature stays
    /// explicit, as the design wrote it.
    pub flip: Option<bool>,
    /// Whether its `from` and `to` are the dialog's own equal stretches rather than the design's:
    /// adding another stretch redistributes these, and a restored list never does.
    pub equal: bool,
    /// The relief this stretch asks for at the junction after it: the shape's index into
    /// `SEGMENT_RELIEFS` (0: none, written as no `relief` at all), and its own width and depth (as
    /// typed; empty follows the rule). Kept on the segment whose end is the junction.
    pub relief: Option<(usize, String, String)>,
}

/// An edge flange's corner controls, identified by source rims rather than viewport picks.
#[derive(Clone, Debug, PartialEq)]
pub struct FlangeCorner {
    /// Covering and covered source rims, in that order.
    pub sources: [SheetEdgeName; 2],
    /// The selected entry in `CORNER_KINDS`.
    pub kind: usize,
    /// Partial overlap's authored distance.
    pub overlap: String,
    /// Authored clearance, empty to follow the rule.
    pub gap: String,
}

/// Corner choices from an evaluated flange preview. An edit uses its actual feature ID;
/// a new flange uses appended bends whose source panel existed before the command.
pub(crate) fn flange_corner_sources(before: &ModelState, after: &ModelState, editing: Option<u64>) -> Vec<[SheetEdgeName; 2]> {
    let mut corners = Vec::new();
    for sheet in &after.surface_sheets {
        let Some(previous) = before.surface_sheets.iter().find(|previous| previous.body == sheet.body) else { continue };
        let Some(body) = after.body(&sheet.body) else { continue };
        let belongs = |source: &SheetEdgeName| {
            let Ok(index) = sheet.bend_joint_for_edge_name(source, body) else { return false };
            let Some(maker) = sheet.bend_feature(index) else { return false };
            match editing {
                Some(feature) => maker == feature,
                None => !(0..previous.sheet.joints.len()).any(|joint| previous.bend_feature(joint) == Some(maker)),
            }
        };
        corners.extend(sheet.corner_join_sources(body).into_iter().filter(|sources| sources.iter().any(belongs)));
    }
    corners
}

crate::dialog_descriptor::dialog_descriptors! {
    #[derive(Clone, Debug)]
    pub enum Sm {
        Perforate("sheet.perforate", "ui.perforate_title", [("Body", BODIES | FACES, false)],
            FeatureKind::SheetPerforate { diameter, pitch, margin, pattern, cut, .. }) {
            diameter: String = "3 mm".into() => diameter.to_string(),
            pitch: String = "6 mm".into() => pitch.to_string(),
            margin: String = String::new() => margin.as_deref().map(str::to_string).unwrap_or_default(),
            pattern: usize = 0 => pattern.as_deref().and_then(|p| PERFORATION_PATTERNS.iter().position(|x| *x == p)).unwrap_or(0),
            cut: bool = false => cut.as_deref() == Some("model"),
        } => json!({"diameter": diameter, "pitch": pitch, "pattern": PERFORATION_PATTERNS.get(*pattern).copied().unwrap_or("staggered")});
        Hem("sheet.hem", "HEM", [("Edges", EDGES, true)],
            FeatureKind::SheetHem { length, gap, flip, .. }) {
            length: String = "5 mm".into() => length.to_string(),
            gap: String = String::new() => gap.as_deref().map(str::to_string).unwrap_or_default(),
            flip: bool = false => *flip,
        } => json!({"length": length, "flip": flip});
        Fold("sheet.fold", "FOLD", [("Bend Line", AXES, false), ("Fixed Face", PLANAR_FACES, false)],
            FeatureKind::SheetFold { angle, radius, position, flip, stays, .. }) {
            angle: String = "90 deg".into() => angle.to_string(),
            radius: String = String::new() => radius.as_deref().map(str::to_string).unwrap_or_default(),
            position: usize = 0 => FOLD_POSITIONS.iter().position(|x| x == position || (*x == "mould" && position == "mold")).unwrap_or(0),
            flip: bool = false => *flip,
            // The side that stays: 0 decided as the fold is made, 1 left of the line as drawn
            // (seen from the sheet's surface), 2 right of it.
            stays: usize = 0 => match stays {
                Some(FoldSide::Left) => 1,
                Some(FoldSide::Right) => 2,
                None => 0,
            },
        } => json!({"angle": angle, "position": FOLD_POSITIONS.get(*position).copied().unwrap_or("centerline"), "flip": flip});
        Path("sheet.path_flange", "PATH FLANGE", [("Edge", EDGES, false), ("Path", CURVES, true)],
            FeatureKind::SheetPath { radius, .. }) {
            radius: String = String::new() => radius.as_deref().map(str::to_string).unwrap_or_default(),
        } => json!({});
        Jog("sheet.jog", "JOG", [("Jog Line", AXES, false), ("Stationary Side", PLANAR_FACES, false)],
            FeatureKind::SheetJog { offset, measure, angle, radius, position, flip, stays, .. }) {
            offset: String = "10 mm".into() => offset.to_string(),
            measure: usize = 0 => JOG_MEASURES.iter().position(|x| x == measure).unwrap_or(0),
            angle: String = "90 deg".into() => angle.to_string(),
            radius: String = String::new() => radius.as_deref().map(str::to_string).unwrap_or_default(),
            position: usize = 0 => JOG_POSITIONS.iter().position(|x| x == position).unwrap_or(0),
            flip: bool = false => *flip,
            // The side that stays, as Fold's: 0 decided as the jog is made, 1 left, 2 right.
            stays: usize = 0 => match stays {
                Some(FoldSide::Left) => 1,
                Some(FoldSide::Right) => 2,
                None => 0,
            },
        } => json!({
            "offset": offset,
            "measure": JOG_MEASURES.get(*measure).copied().unwrap_or("outside"),
            "angle": angle,
            "position": JOG_POSITIONS.get(*position).copied().unwrap_or("start"),
            "flip": flip
        });
        Tab("sheet.tab", "ui.sheet_tab_title", [("Profile", PROFILES, true)],
            FeatureKind::SheetTab { .. }) {
        } => json!({});
        ; custom {
            CornerJoin {
                flipped: bool,
                kind: usize,
                overlap: String,
                gap: String,
                saved: Option<[SheetEdgeName; 2]>,
            },
            /// Base, edge or contour flange (`ty` follows the picks: profiles, edges, sketch lines).
            Flange {
                ty: usize,
                height: String,
                angle: String,
                radius: String,
                position: usize,
                /// Edge flanges: where the height is measured from (index into `HEIGHT_FROM`).
                height_from: usize,
                /// Edge flanges: how far the bends move out past their position; empty for none.
                offset: String,
                /// Edge flanges: the start and end set-backs, then the start and end extensions
                /// (`FLANGE_ENDS`); empty for none.
                ends: Box<[String; 4]>,
                /// Contour flange: which side of the sheet thickness the contour follows.
                orientation: usize,
                /// Contour flange: split its width equally across the sketch plane.
                symmetric: bool,
                flip: bool,
                distance: String,
                /// Contour flange: the width on the other side of the sketch plane.
                reverse: bool,
                rule: usize,
                /// Edge flanges: the edges with an angle and/or a height of their own (the picked point,
                /// angle, height; an empty text means the dialog's), from the rows per edge.
                own: Vec<(Vec3, String, String)>,
                /// Edge flanges: the corner relief shape of their own (index into `FLANGE_RELIEF_LABELS`;
                /// 0 is the rule's) and its size (empty: the rule's).
                relief: usize,
                relief_size: String,
                /// Edge flanges: the bend relief shape of their own (index into
                /// `FLANGE_BEND_RELIEF_LABELS`; 0 is the rule's).
                bend_relief: usize,
                /// Edge flanges: further bends (angle, height, turns the other way), each a flange on
                /// the far edge of the one before it (the command's `then`).
                then: Vec<(String, String, bool)>,
                /// Edge flanges: the picked edges' segments (the command's per-edge `segments`),
                /// by the point of the edge each belongs to: one stretch of that edge each, with
                /// its own fractions, angle, height and side; an edge with none is the whole edge.
                segments: Vec<(Vec3, Vec<SegmentRow>)>,
                /// Edge flanges: Profile Sketch (#3516). A new flange draws its profile sketch and is
                /// made from it (the command's `profile_sketch`); an edited one keeps the sketch it
                /// has while this stays ticked, and becomes a plain flange when it is cleared.
                profile_sketch: bool,
                /// The dialog edits a flange already made. An edit is rebuilt in a scratch copy of the
                /// design, where a sketch drawn for it would land after the flange it shapes, so an
                /// edit never draws one: Profile Sketch only keeps or clears the sketch in `profile`.
                editing: bool,
                /// The profile sketch of the flange being edited, if it has one.
                profile: Option<u64>,
                /// Edge flanges: corner choices saved by the two source rims.
                corners: Vec<FlangeCorner>,
                /// Last discovered pairs for these picks, retained while a value is refused.
                corner_pairs: Vec<[SheetEdgeName; 2]>,
                corner_picks: Vec<Sel>,
                corner_query: Option<Box<(u64, Vec<(String, Value)>)>>,
                references: Box<FlangeReferences>,
            },
            Unfold {
                refold: bool,
            },
            /// Convert (#6748): no face is fixed; the sheet is every face of the body but the
            /// skipped ones, or the faces picked and every face a bend joins to them, each a panel
            /// however thin the body, and the sharp edges are cut open but the bends. The faces
            /// picked to engrave are a pocket of the panel round them.
            Convert {
                rule: usize,
                /// The side of the faces the material lies on (index into `MATERIAL_SIDES`).
                side: usize,
                /// The body last looked at, and its own thickness where it is a solid that is
                /// sheet metal already (a shell's, a plate's), for the hint to Recognize it.
                thin: Option<(String, Option<f64>)>,
                /// The body stays as it was and the sheet is a new body beside it.
                keep_body: bool,
            },
            /// Recognize (#6748): a body that is sheet metal already becomes the rule's sheet;
            /// with a new rule's name, a rule made from the body first.
            Recognize {
                rule: usize,
                /// The name of a new rule made from the body (empty: the rule chosen).
                new_rule: String,
                /// Each bend modelled with its radius keeps it, in place of the rule's.
                keep_radii: bool,
                /// The body last measured with the Surface Face and Skip Faces picks it was read
                /// with, and what was read of it or why it is no sheet.
                measured: Option<((String, Option<Vec3>, Vec<Vec3>), Result<String, String>)>,
            },
            /// The rule manager: the rule shown (index into the rules, or past the end for a new one).
            Rules {
                pick: usize,
                name: String,
                values: Vec<String>,
                /// The corner relief shape (index into `RELIEF_SHAPES`).
                relief: usize,
                /// The bend relief shape (index into `BEND_RELIEF_SHAPES`).
                bend_relief: usize,
                /// How bend angles read (index into `ANGLE_DISPLAYS`).
                angles: usize,
                /// Where the K-factor comes from (index into `UNFOLD_METHODS`).
                unfold: usize,
                active: bool,
                loaded: Option<usize>,
                /// The material the rule is for (a label; #18304).
                material: String,
            },
            /// Press-in hardware (#17752): the kind (index into `HARDWARE_KINDS`), its thread (a size
            /// the table has for the kind) and, for a stud or a standoff, its length. The picks are
            /// where it goes: a place on a face or sketch points.
            Hardware {
                kind: usize,
                thread: String,
                length: String,
            },
            /// The flat pattern of the picked (or last) sheet body.
            FlatPattern {
                data: Option<Result<Value, String>>,
                key: Option<(u64, Option<String>)>,
                status: Option<String>,
                export: Option<DxfExportOptions>,
                /// Export DXF also writes a note beside each press-in hardware hole (#17752). Off:
                /// the file has the sheet and its mounting holes only.
                hardware_notes: bool,
                /// The DXF profile Export DXF writes with (`None`: the standard layers).
                profile: Option<DxfProfileChoice>,
            },
            ExportDxf {
                body: String,
                /// Every sheet metal body, a file each in one folder, rather than `body` (#43406).
                every: bool,
                options: DxfExportOptions,
            },
        }
    }
}

impl Sm {
    pub fn title(&self) -> &'static str {
        match self {
            Sm::Flange { .. } => "FLANGE",
            Sm::CornerJoin { .. } => "cmd.sheet.corner_join",
            Sm::Unfold { refold: false } => "UNFOLD",
            Sm::Unfold { refold: true } => "REFOLD",
            Sm::Convert { .. } => "CONVERT TO SHEET METAL",
            Sm::Recognize { .. } => "RECOGNIZE SHEET METAL",
            Sm::Rules { .. } => "SHEET METAL RULES",
            Sm::FlatPattern { .. } => "FLAT PATTERN",
            Sm::ExportDxf { .. } => "cmd.sheet_export_dxf",
            Sm::Hardware { .. } => "ui.hardware_title",
            _ => self.simple_metadata().map_or("", |(_, title)| title),
        }
    }

    pub fn previews(&self) -> bool {
        !matches!(self, Sm::FlatPattern { .. } | Sm::ExportDxf { .. })
    }

    /// The value on the canvas (the flange's follows its picks).
    pub fn primary(&mut self, inputs: &[SelInput]) -> Option<(&'static str, ValueKind, &mut String)> {
        if let Sm::Flange { ty, .. } = self {
            *ty = flange_type(inputs);
        }
        Some(match self {
            Sm::Flange { ty: 1, height, .. } => ("Height", ValueKind::Length, height),
            Sm::Flange { ty: 2, distance, .. } => ("Distance", ValueKind::Length, distance),
            Sm::Hem { length, .. } => ("Length", ValueKind::Length, length),
            Sm::Fold { angle, .. } => ("Angle", ValueKind::Angle, angle),
            Sm::Jog { offset, .. } => ("Offset", ValueKind::Length, offset),
            _ => return None,
        })
    }
}

/// An edge flange's end inputs, in the order of `Sm::Flange::ends`: the command's key and the row's
/// label.
pub const FLANGE_ENDS: [(&str, &str); 4] = [
    ("start_setback", "Start Set-back"),
    ("end_setback", "End Set-back"),
    ("start_extension", "Start Extension"),
    ("end_extension", "End Extension"),
];

fn new_flange(app: &SolveApp, ty: usize) -> Sm {
    Sm::Flange {
        ty,
        height: crate::dialogs::length_default(&app.session, "10"),
        angle: "90 deg".into(),
        radius: String::new(),
        position: 0,
        height_from: 0,
        offset: String::new(),
        ends: Box::default(),
        orientation: 1,
        symmetric: false,
        flip: false,
        distance: crate::dialogs::length_default(&app.session, "20"),
        reverse: false,
        rule: 0,
        own: Vec::new(),
        relief: 0,
        relief_size: String::new(),
        bend_relief: 0,
        then: Vec::new(),
        segments: Vec::new(),
        corners: Vec::new(),
        corner_pairs: Vec::new(),
        corner_picks: Vec::new(),
        corner_query: None,
        // As the last Flange window left it (`remember_profile_sketch`); off until then, so a
        // new flange is a plain rectangle, as before.
        profile_sketch: app.flange_profile_sketch.unwrap_or(false),
        editing: false,
        profile: None,
        references: Box::default(),
    }
}

/// A new edge flange's Profile Sketch starts as the last Flange window left it, across sessions:
/// the choice is kept in egui's persisted memory, like the Parameters window's sort order, not in
/// Preferences (review of #18498). Before the body draws (`after` false), the first window since
/// the app started takes the kept choice; after it, a changed tick is kept for the next one. An
/// edit keeps its own flange's choice.
pub(crate) fn remember_profile_sketch(app: &mut SolveApp, ctx: &egui::Context, k: &mut Sm, after: bool) {
    let Sm::Flange { ty, profile_sketch, editing: false, .. } = k else {
        return;
    };
    let id = egui::Id::unique("sc_flange_profile_sketch");
    match app.flange_profile_sketch {
        None if !after => {
            let kept = ctx.data_mut(|m| m.get_persisted::<bool>(id)).unwrap_or(false);
            app.flange_profile_sketch = Some(kept);
            *profile_sketch = kept;
        }
        Some(last) if after && *ty == 1 && last != *profile_sketch => {
            app.flange_profile_sketch = Some(*profile_sketch);
            ctx.data_mut(|m| m.insert_persisted(id, *profile_sketch));
        }
        _ => {}
    }
}

/// The dialog for a sheet metal command.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let (sm, inputs) = match id {
        "sheet.flange" => (new_flange(app, 0), vec![SelInput::new("Profile / Edges", PROFILES | EDGES | CURVES, true)]),
        "sheet.corner_join" => (Sm::CornerJoin { kind: 0, overlap: String::new(), gap: String::new(), saved: None, flipped: false }, corner_inputs()),
        "sheet.unfold" => (Sm::Unfold { refold: false }, vec![SelInput::new("Body", BODIES, false)]),
        "sheet.refold" => (Sm::Unfold { refold: true }, vec![SelInput::new("Body", BODIES, false)]),
        "sheet.convert" => (Sm::Convert { rule: 0, side: 0, thin: None, keep_body: false }, convert_inputs()),
        "sheet.recognize" => (Sm::Recognize { rule: 0, new_rule: String::new(), keep_radii: false, measured: None }, recognize_inputs()),
        "sheet.manage_rules" => {
            let active = app.session.doc.sheet.active.clone();
            let rules = rule_list(app);
            let pick = active.and_then(|a| rules.iter().position(|r| r.name == a)).unwrap_or(0);
            (
                Sm::Rules {
                    pick,
                    name: String::new(),
                    values: Vec::new(),
                    relief: 0,
                    bend_relief: 0,
                    angles: 0,
                    unfold: 0,
                    active: true,
                    loaded: None,
                    material: String::new(),
                },
                vec![],
            )
        }
        "sheet.hardware" => (
            Sm::Hardware { kind: 0, thread: "M3".into(), length: crate::dialogs::length_default(&app.session, "10") },
            vec![SelInput { multi: true, ..SelInput::face_place("ui.hardware_place") }],
        ),
        "sheet.flat_pattern" => (
            Sm::FlatPattern { data: None, key: None, status: None, export: None, hardware_notes: false, profile: None },
            vec![SelInput::new("Body (last if none)", BODIES, false)],
        ),
        _ => Sm::simple_start(id)?,
    };
    Some((crate::length_input::defaults(&app.session.doc, Kind::Sheet(sm)), inputs))
}

/// The design's rules (the default steel rule when it has none).
fn rule_list(app: &SolveApp) -> Vec<SheetRule> {
    design_rules(&app.session.doc)
}

/// The rules the manager lists for this design: its own, or the default steel rule when it has
/// none.
pub(crate) fn design_rules(doc: &solidcraft_engine::doc::Document) -> Vec<SheetRule> {
    let r = &doc.sheet.rules;
    if r.is_empty() { vec![SheetRule::steel()] } else { r.clone() }
}

/// "(active rule)" and the rule names, for a rule box.
fn rule_names(app: &SolveApp) -> Vec<String> {
    std::iter::once("(active rule)".to_string()).chain(rule_list(app).into_iter().map(|r| r.name)).collect()
}

fn rule_combo(app: &SolveApp, host: &mut impl ToolBody, id: &str, rule: &mut usize) {
    let names = rule_names(app);
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    render(host, [Field::choice(id, "Rule", rule, &refs)]);
}

/// The flange type the picks make: edges an edge flange, sketch lines a contour, else base.
fn flange_type(inputs: &[SelInput]) -> usize {
    let items = inputs.first().map(|i| i.items.as_slice()).unwrap_or(&[]);
    if items.iter().any(|x| matches!(x, Sel::Edge { .. })) {
        1
    } else if items.iter().any(|x| matches!(x, Sel::SketchCurve { .. })) {
        2
    } else {
        0
    }
}

/// Converting, the sides of the faces the material can lie on, and their labels.
const MATERIAL_SIDES: [(&str, &str); 2] = [("inside", "Inside"), ("outside", "Outside")];

/// Recognize's inputs (#6748): the body that is sheet metal already, a face whose side is the
/// sheet's surface (none: its largest face's), the faces left out, and the bend edges.
pub(crate) fn recognize_inputs() -> Vec<SelInput> {
    vec![
        SelInput::new("Body", BODIES, false),
        SelInput::new("Surface Face", FACES, false),
        SelInput::new("Skip Faces", FACES, true),
        SelInput::new("Bend Edges", EDGES, true),
    ]
}

/// The world body name every picked edge in input 0 lies on, when all picked edges belong to one
/// occurrence (#25467). Keeping the world name preserves the exact occurrence frame in
/// `solidcraft_engine::frames` (for nested or repeated placements) and ensures coincident edges on
/// a hidden or inactive component are never targeted instead of the picked sheet.
fn picked_edge_body(inputs: &[SelInput]) -> Option<String> {
    let mut names = items(inputs, 0).iter().filter_map(|sel| match sel {
        Sel::Edge { body, .. } if !body.is_empty() => Some(body.as_str()),
        _ => None,
    });
    let first = names.next()?;
    names.all(|n| n == first).then(|| first.to_string())
}

/// The body a dialog's picks are on: the body picked, or the one its faces or edges are on.
fn picked_body(inputs: &[SelInput]) -> Option<String> {
    inputs.iter().flat_map(|i| &i.items).find_map(|x| match x {
        Sel::Body { name } | Sel::Edge { body: name, .. } | Sel::Face { body: name, .. } => Some(name.clone()),
        _ => None,
    })
}

/// Body `name`'s own thickness where it is a solid that is sheet metal already (a shell's, a
/// plate's), as Recognize reads it; none for a surface body, or a solid of no one thickness.
fn own_thickness(app: &SolveApp, name: &str) -> Option<f64> {
    let state = app.session.model.state();
    let mb = state.body(name).filter(|b| !b.is_surface())?;
    solidcraft_engine::doc::measure_sheet_body(mb, None, &[], &solidcraft_engine::doc::IDENTITY).ok().map(|m| m.thickness)
}

/// What Recognize reads of body `name` (#6748), as its dialog says it: its thickness and its
/// modelled bends' radii, or why it is no sheet. Read as the command reads it, from the side of
/// the Surface Face picked at `face` less the Skip Faces picked at `skip`; the picks are where the
/// body is shown, so the body is read there too (as placed, a rigid move of the model's).
fn measure_text(app: &SolveApp, name: &str, face: Option<Vec3>, skip: &[Vec3]) -> Result<String, String> {
    let state = crate::open_meshing::session_world(&app.session);
    let mb = state.body(name).ok_or_else(|| format!("no body `{name}`"))?;
    let m = solidcraft_engine::doc::measure_sheet_to_recognize(mb, face, skip, &solidcraft_engine::doc::IDENTITY).map_err(|e| e.to_string())?;
    let radii: Vec<String> = m.radii.iter().map(|r| format!("R {r:.3}")).collect();
    let bends = if radii.is_empty() { "-".to_string() } else { radii.join(", ") };
    Ok(tr!("sheet.recognize_measured", thickness = &format!("{:.3}", m.thickness), bends = &bends))
}

/// Convert's inputs (#6748): the body (a solid or a surface body), the bend edges, the faces left
/// out, the faces that make the sheet (none: every face but those left out), and the walls and
/// floors of recesses kept as engravings (none: a recess's faces are panels too).
pub(crate) fn convert_inputs() -> Vec<SelInput> {
    vec![
        SelInput::new("Body", BODIES, false),
        SelInput::new("Bend Edges", EDGES, true),
        SelInput::new("Skip Faces", FACES, true),
        SelInput::new("Faces", FACES, true),
        SelInput::new("Engrave Faces", FACES, true),
    ]
}

fn corner_inputs() -> Vec<SelInput> {
    vec![SelInput::new("ui.surface_corner_covering", PLANAR_FACES, false), SelInput::new("ui.surface_corner_covered", PLANAR_FACES, false)]
}

pub(crate) fn swap_corner(saved: &mut Option<[SheetEdgeName; 2]>, inputs: &mut [SelInput]) {
    if let Some([covering, covered]) = saved {
        std::mem::swap(covering, covered);
    } else if let [covering, covered] = inputs {
        std::mem::swap(&mut covering.items, &mut covered.items);
    }
}

fn corner_sheet_thickness(app: &SolveApp, inputs: &[SelInput], join: bool, saved_body: Option<&str>) -> Option<f64> {
    let selected = inputs.iter().flat_map(|input| &input.items).find_map(|item| match item {
        Sel::Edge { body, .. } | Sel::Face { body, .. } => Some(body),
        _ => None,
    });
    let world = (join && selected.is_some()).then(|| crate::open_meshing::session_world(&app.session));
    let body_name = if let Some(world) = &world {
        let body = world.bodies.iter().find(|body| Some(&body.name) == selected)?;
        Some(body.source_name.as_deref().unwrap_or(&body.name))
    } else if join {
        Some(saved_body?)
    } else {
        selected.map(|body| body.as_str())
    };
    let state = app.session.model.state();
    let mut sheets = state.surface_sheets.iter().filter(|sheet| body_name.is_none_or(|body| sheet.body == body));
    let sheet = sheets.next()?;
    if sheets.next().is_some() {
        return None;
    }
    Some(sheet.sheet.thickness).filter(|thickness| thickness.is_finite() && *thickness > 0.0)
}

pub(crate) fn corner_kind(kind: usize, overlap: &str) -> CornerJoinKind {
    match CORNER_KINDS.get(kind) {
        Some(CornerJoinKind::PartialOverlap) if overlap.trim().is_empty() => CornerJoinKind::FullOverlap,
        Some(kind) => *kind,
        None => CornerJoinKind::Butt,
    }
}

pub(crate) fn corner_overlap_error(doc: &solidcraft_engine::doc::Document, kind: usize, overlap: &str, thickness: Option<f64>) -> Option<String> {
    if corner_kind(kind, overlap) != CornerJoinKind::PartialOverlap {
        return None;
    }
    match crate::length_input::eval(doc, overlap, ValueKind::Length) {
        Ok(amount) if amount.is_finite() && amount > 0.0 && thickness.is_none_or(|limit| amount <= limit) => None,
        Ok(_) => Some(match thickness {
            Some(limit) => tr!("ui.surface_corner_overlap_limit", thickness = &crate::length_input::shown(doc, limit)),
            None => tr!("ui.surface_corner_overlap_positive").to_owned(),
        }),
        Err(error) => Some(error.to_string()),
    }
}

fn corner_icon(overlap: bool, flipped: bool) -> &'static str {
    match (overlap, flipped) {
        (false, _) => "sheet_corner_butt",
        (true, false) => "sheet_corner_overlap",
        (true, true) => "sheet_corner_overlap_flipped",
    }
}

fn corner_fields<'a>(
    kind: &'a mut usize,
    overlap: &'a mut String,
    gap: &'a mut String,
    error: Option<&'a str>,
    can_swap: bool,
    flipped: bool,
    swap: &'a mut bool,
) -> Vec<Field<'a>> {
    let overlap_selected = *kind != 0;
    *kind = usize::from(overlap_selected);
    let icons: &[&str] =
        if flipped { &["sheet_corner_butt", "sheet_corner_overlap_flipped"] } else { &["sheet_corner_butt", "sheet_corner_overlap"] };
    let mut fields = vec![Field::control(
        "sm_corner_type",
        Control::Icons {
            label: "ui.surface_corner_type",
            selected: kind,
            labels: &["ui.surface_corner_rip", "ui.surface_corner_overlap"],
            icons,
            off: None,
            leading: can_swap.then_some(solidcraft_ui_intent::form::IconAction {
                icon: "swap",
                label: "ui.surface_corner_swap",
                target: "dialog:corner_swap",
                visible: overlap_selected,
                clicked: swap,
            }),
        },
    )];
    fields.push(
        Field::expr("sm_corner_gap", "ui.surface_corner_gap", gap, solidcraft_ui_text::tr_label("from the rule")).with_quantity(Quantity::Length),
    );
    if overlap_selected {
        fields.push(Field::accessory(
            "sm_corner_overlap",
            Accessory::Checked {
                label: "ui.surface_corner_overlap",
                value: overlap,
                hint: tr!("ui.surface_corner_overlap_hint"),
                flagged: error.is_some(),
            },
        ));
        if let Some(message) = error {
            fields.push(Field::warning("sm_corner_error", message));
        }
    }
    fields
}

fn same_corner(first: &[SheetEdgeName; 2], second: &[SheetEdgeName; 2]) -> bool {
    first == second || first.first() == second.get(1) && first.get(1) == second.first()
}

pub(crate) fn discover_flange_corners(app: &SolveApp, dialog: &mut Dialog) {
    let Kind::Sheet(Sm::Flange { corners, references, own, segments, .. }) = &mut dialog.kind else { return };
    references.refresh(app, items(&dialog.inputs, 0), own, segments);
    let saved = std::mem::take(corners);
    let commands = (flange_type(&dialog.inputs) == 1).then(|| crate::dialogs::preview_commands(app, dialog));
    let Kind::Sheet(Sm::Flange { corners, corner_pairs, corner_picks, corner_query, .. }) = &mut dialog.kind else { return };
    *corners = saved;
    let picks = dialog.inputs.first().map(|input| input.items.as_slice()).unwrap_or_default();
    let changed_picks = !corner_picks.is_empty() && picks != corner_picks;
    if picks != corner_picks {
        *corner_picks = picks.to_vec();
        corner_pairs.clear();
        *corner_query = None;
    }
    let Some(Ok(commands)) = commands else {
        if changed_picks {
            corners.clear();
        }
        return;
    };
    let query = (app.session.revision, commands);
    if corner_query.as_deref() == Some(&query) {
        return;
    }
    if let Ok(preview) = app.session.preview(&query.1) {
        *corner_pairs = flange_corner_sources(&preview.before, &preview.after, dialog.editing.map(|(id, _)| id));
        if dialog.editing.is_none() || changed_picks {
            corners.retain(|corner| corner_pairs.iter().any(|pair| same_corner(pair, &corner.sources)));
        }
    } else if changed_picks {
        corners.clear();
    }
    *corner_query = Some(Box::new(query));
}

struct CornerRow {
    id: String,
    label: String,
    saved: Option<usize>,
    flipped: bool,
    corner: FlangeCorner,
    error: Option<String>,
    hovered: bool,
    swapped: bool,
}
fn corner_rows(app: &SolveApp, corners: &[FlangeCorner], discovered: &[[SheetEdgeName; 2]], thickness: Option<f64>) -> Vec<CornerRow> {
    let mut pairs = discovered.to_vec();
    for corner in corners.iter() {
        if !pairs.iter().any(|pair| same_corner(pair, &corner.sources)) {
            pairs.push(corner.sources.clone());
        }
    }
    pairs
        .into_iter()
        .enumerate()
        .map(|(index, sources)| {
            let saved = corners.iter().position(|corner| same_corner(&corner.sources, &sources));
            let corner = saved.and_then(|i| corners.get(i)).cloned().unwrap_or_else(|| FlangeCorner {
                sources: sources.clone(),
                kind: 0,
                overlap: String::new(),
                gap: String::new(),
            });
            let error = corner_overlap_error(&app.session.doc, corner.kind, &corner.overlap, thickness);
            CornerRow {
                id: {
                    let mut key = sources.each_ref().map(ToString::to_string);
                    key.sort();
                    format!("corner:{}:{}", key[0], key[1])
                },
                label: format!("{} {}", tr!(app, "ui.surface_corner"), index + 1),
                saved,
                flipped: corner.sources != sources,
                corner,
                error,
                hovered: false,
                swapped: false,
            }
        })
        .collect()
}

fn corner_section<'a>(rows: &'a mut [CornerRow], can_add: bool) -> Field<'a> {
    let cards = rows
        .iter_mut()
        .map(|row| {
            let corner = &mut row.corner;
            let icon = corner_icon(corner.kind != 0, row.flipped);
            let children =
                corner_fields(&mut corner.kind, &mut corner.overlap, &mut corner.gap, row.error.as_deref(), true, row.flipped, &mut row.swapped);
            Field::reference(&row.id, &row.label, children)
                .with_reference_icon(icon)
                .for_review()
                .with_card_hover(&mut row.hovered)
                .enabled(row.saved.is_some() || can_add)
        })
        .collect();
    Field::section("flange_corners", "ui.surface_corners", true, cards)
}

fn apply_corner_rows(app: &mut SolveApp, corners: &mut Vec<FlangeCorner>, rows: Vec<CornerRow>) {
    for row in rows {
        let mut corner = row.corner;
        if row.swapped && corner.kind != 0 {
            corner.sources.swap(0, 1);
        }
        if row.hovered {
            app.preview.hovered_corner = app.preview.flange_faces.iter().position(|preview| same_corner(&preview.sources, &corner.sources));
        }
        if let Some(saved) = row.saved.and_then(|index| corners.get_mut(index)) {
            *saved = corner;
        } else if (corner.kind != 0 || !corner.gap.trim().is_empty()) && corners.len() < 2000 {
            corners.push(corner);
        }
    }
}

/// Source names are the same persistent rim references that Sheet Flange writes into its feature.
#[derive(Clone, Debug, Default)]
pub struct FlangeReferences {
    picks: Vec<Sel>,
    revision: u64,
    keys: Vec<String>,
    points: std::collections::BTreeMap<String, Vec3>,
    hovered: Option<Sel>,
}

/// Hovering a reference's heading highlights the same geometry as its row in the pick list.
pub(super) fn hovered_edge(k: &Sm) -> Option<&Sel> {
    match k {
        Sm::Flange { ty: 1, references, .. } => references.hovered.as_ref(),
        _ => None,
    }
}

impl FlangeReferences {
    fn refresh(&mut self, app: &SolveApp, picks: &[Sel], own: &mut [(Vec3, String, String)], segments: &mut [(Vec3, Vec<SegmentRow>)]) {
        if self.revision == app.session.revision && self.picks == picks {
            return;
        }
        self.revision = app.session.revision;
        self.picks = picks.to_vec();
        self.keys.clear();
        let points = picks.edge_points();
        let state = crate::open_meshing::session_world(&app.session);
        let names = solidcraft_engine::doc::sheet::sheet_edge_names(&state, &points);
        let edges: Vec<_> = picks
            .iter()
            .filter_map(|s| match s {
                Sel::Edge { body, index, point } => Some((body.as_str(), *index, *point)),
                _ => None,
            })
            .collect();
        let mut named_counts = std::collections::BTreeMap::new();
        let mut topology_counts = std::collections::BTreeMap::new();
        for ((body, index, _), name) in edges.iter().zip(&names) {
            *named_counts.entry((*body, name.as_str())).or_insert(0usize) += 1;
            *topology_counts.entry((*body, *index)).or_insert(0usize) += 1;
        }
        for ((body, index, point), name) in edges.into_iter().zip(&names) {
            let key = if !name.is_empty() && named_counts.get(&(body, name.as_str())) == Some(&1) {
                format!("edge:{body}:{name}")
            } else if topology_counts.get(&(body, index)) == Some(&1) {
                // A raw topology index identifies the same edge across hit points in this model revision.
                format!("edge:{body}:topology:{}:{index}", self.revision)
            } else {
                // A malformed selection can repeat both the name and topology index.
                // Keep its individual inputs separate until the caller resolves the ambiguity.
                format!("edge:{body}:topology:{}:{index}:{:x}:{:x}:{:x}", self.revision, point.x.to_bits(), point.y.to_bits(), point.z.to_bits())
            };
            // Re-picking a different point on this same rim retains its overrides and stretch drafts.
            if let Some(old) = self.points.insert(key.clone(), point)
                && old != point
            {
                if let Some(entry) = own.iter_mut().find(|entry| entry.0 == old) {
                    entry.0 = point;
                }
                if let Some(entry) = segments.iter_mut().find(|entry| entry.0 == old) {
                    entry.0 = point;
                }
            }
            self.keys.push(key);
        }
    }
}

struct StretchFields {
    ids: [String; 8],
    handles: [String; 5],
    title: String,
    from: String,
    to: String,
    way: usize,
    relief: (usize, String, String),
    remove: bool,
}

impl StretchFields {
    fn new(index: usize, row: &SegmentRow, flip: bool) -> Self {
        let part = index + 1;
        Self {
            ids: ["heading", "range", "angle", "height", "way", "relief", "relief_width", "relief_depth"]
                .map(|role| format!("stretch_{}_{role}", row.id)),
            handles: [
                format!("dialog:button:Segment {part}:Delete"),
                format!("Segment {part} from"),
                format!("Segment {part} to"),
                format!("dialog:Segment {part} angle"),
                format!("dialog:Segment {part} height"),
            ],
            title: tr!("sheet.flange.segment", number = &part.to_string()),
            from: row.from.clone(),
            to: row.to.clone(),
            way: usize::from(row.flip.is_some_and(|side| side != flip)),
            relief: row.relief.clone().map(|(shape, width, depth)| (shape.saturating_sub(1), width, depth)).unwrap_or_default(),
            remove: false,
        }
    }

    fn field<'a>(&'a mut self, row: &'a mut SegmentRow, has_junction: bool) -> Field<'a> {
        let [heading, range, angle, height, way, relief, relief_width, relief_depth] = &self.ids;
        let [delete, from_name, to_name, angle_name, height_name] = &self.handles;
        let has_relief = has_junction && self.relief.0 != 0;
        let has_width = has_relief && self.relief.0 != 4;
        let mut fields = vec![
            Field::control(
                range,
                Control::TextPair {
                    label: "sheet.flange.segment_range",
                    captions: ["From", "To"],
                    values: [&mut row.from, &mut row.to],
                    names: [from_name, to_name],
                    hints: ["0", "1"],
                },
            ),
            Field::expr(angle, "Angle", &mut row.angle, "").with_quantity(Quantity::Angle).target(angle_name),
            Field::expr(height, "Height", &mut row.height, "").with_quantity(Quantity::Length).target(height_name),
            Field::choice(way, "sheet.flange.turn_direction", &mut self.way, &BEND_WAY_LABELS),
        ];
        if has_junction {
            fields.push(Field::choice(relief, "Relief", &mut self.relief.0, &SEGMENT_RELIEF_LABELS));
        }
        if has_width {
            fields.push(
                Field::expr(relief_width, "Relief Width", &mut self.relief.1, solidcraft_ui_text::tr_label("from the rule"))
                    .with_quantity(Quantity::Length),
            );
        }
        if has_relief {
            fields.push(
                Field::expr(relief_depth, "Relief Depth", &mut self.relief.2, solidcraft_ui_text::tr_label("from the rule"))
                    .with_quantity(Quantity::Length),
            );
        }
        Field::removable_group(
            heading,
            &self.title,
            fields,
            CardDelete { tooltip: solidcraft_ui_text::tr_label("Remove this segment"), target: delete, clicked: &mut self.remove },
        )
    }
}

// A picked edge owns its model drafts for the duration of one complete form visit.
// Taking the strings and stretches keeps their allocations across frames.
struct EdgeRow<'a> {
    pick: &'a Sel,
    key: &'a str,
    label: String,
    targets: [String; 3],
    own: usize,
    segments: usize,
    // Legacy edits can contain coincident pick points. Only write a shared draft when its control changed.
    alias: Option<(String, String, Vec<SegmentRow>)>,
    angle: String,
    height: String,
    list: Vec<SegmentRow>,
    stretches: Vec<StretchFields>,
    split: bool,
    hovered: bool,
}

impl EdgeRow<'_> {
    fn card<'a>(&'a mut self, angle: &'a str, height: &'a str) -> Field<'a> {
        let [card_target, angle_target, height_target] = &self.targets;
        let customized = !self.angle.is_empty() || !self.height.is_empty() || !self.list.is_empty();
        let mut children = vec![
            Field::expr("override_angle", "sheet.flange.edge_angle", &mut self.angle, angle).with_quantity(Quantity::Angle).target(angle_target),
            Field::expr("override_height", "sheet.flange.edge_height", &mut self.height, height)
                .with_quantity(Quantity::Length)
                .target(height_target),
            Field::labeled_action("split", "Segments", "Split Edge", self.list.len() < 64, &mut self.split)
                .with_help(solidcraft_ui_text::tr_label("One more stretch of the picked edge, each with its own angle, height and turns")),
        ];
        let count = self.list.len();
        children.extend(self.stretches.iter_mut().zip(&mut self.list).enumerate().map(|(i, (fields, row))| fields.field(row, i + 1 < count)));
        Field::reference(self.key, &self.label, children)
            .with_reference_icon("flange")
            .with_reference_attention(customized)
            .with_card_hover(&mut self.hovered)
            .target(card_target)
    }

    fn finish(&mut self, flip: bool) {
        let mut remove = None;
        let count = self.list.len();
        for (i, (fields, row)) in self.stretches.iter().zip(&mut self.list).enumerate() {
            row.equal &= row.from == fields.from && row.to == fields.to;
            if fields.way == 1 {
                row.flip = Some(!flip);
            } else if row.flip == Some(!flip) {
                row.flip = None;
            }
            // A saved "notch" (it cuts nothing, so the dialog no longer offers it) shows as None
            // and is kept as saved while the choice stays None, so editing the flange keeps its input.
            let saved_notch = row.relief.as_ref().is_some_and(|(shape, _, _)| *shape == 1);
            // Unlike a cut, a legacy notch is harmless even on the last stretch.
            row.relief = if saved_notch && fields.relief.0 == 0 {
                row.relief.take()
            } else if i + 1 >= count {
                None
            } else if fields.relief.0 != 0 {
                let (shape, width, depth) = fields.relief.clone();
                Some((shape + 1, width, depth))
            } else {
                None
            };
            if fields.remove {
                remove = Some(i);
            }
        }
        if let Some(i) = remove {
            remove_segment(&mut self.list, i);
        }
        if self.split && self.list.len() < 64 {
            add_segment(&mut self.list);
        }
    }
}

fn edge_rows<'a>(
    picks: &'a [Sel],
    keys: &'a [String],
    own: &mut Vec<(Vec3, String, String)>,
    segments: &mut Vec<(Vec3, Vec<SegmentRow>)>,
    flip: bool,
) -> Vec<EdgeRow<'a>> {
    let mut rows: Vec<EdgeRow<'_>> = Vec::new();
    let mut first = std::collections::BTreeMap::<(usize, usize), usize>::new();
    for (n, (pick, key)) in picks.iter().filter(|pick| matches!(pick, Sel::Edge { .. })).zip(keys).enumerate() {
        let Sel::Edge { body, index, point } = pick else { continue };
        let oi = own_slot(own, *point);
        let si = segments_slot(segments, *point);
        let alias = first.get(&(oi, si)).and_then(|&i| rows.get(i)).map(|prior| (prior.angle.clone(), prior.height.clone(), prior.list.clone()));
        let (angle, height, list) = if let Some(shared) = &alias {
            shared.clone()
        } else {
            first.insert((oi, si), rows.len());
            let (_, a, h) = &mut own[oi];
            (std::mem::take(a), std::mem::take(h), std::mem::take(&mut segments[si].1))
        };
        let number = n + 1;
        rows.push(EdgeRow {
            pick,
            key,
            label: tr!("sheet.flange.reference_edge", body = body, edge = &index.to_string()),
            targets: [format!("dialog:flange:edge:{number}"), format!("dialog:Edge {number} angle"), format!("dialog:Edge {number} height")],
            alias,
            own: oi,
            segments: si,
            angle,
            height,
            stretches: list.iter().enumerate().map(|(i, row)| StretchFields::new(i, row, flip)).collect(),
            list,
            split: false,
            hovered: false,
        });
    }
    rows
}

/// Each further bend extends the preceding bend on every selected edge.
struct BendRow {
    ids: [String; 4],
    targets: [String; 3],
    title: String,
    way: usize,
    removed: bool,
}
impl BendRow {
    fn new(index: usize, other: bool) -> Self {
        let title = format!("Bend {}", index + 2);
        Self {
            ids: ["remove_bend", "sm_then_angle", "sm_then_height", "sm_then_way"].map(|role| format!("{role}_{index}")),
            targets: [format!("dialog:{title} angle"), format!("dialog:{title} height"), format!("dialog:button:{title}:Delete")],
            title,
            way: usize::from(other),
            removed: false,
        }
    }
    fn field<'a>(&'a mut self, angle: &'a mut String, height: &'a mut String) -> Field<'a> {
        let [heading, a, h, way] = &self.ids;
        let [at, ht, delete] = &self.targets;
        Field::removable_group(
            heading,
            &self.title,
            vec![
                Field::expr(a, "Angle", angle, "").with_quantity(Quantity::Angle).target(at),
                Field::expr(h, "Height", height, "").with_quantity(Quantity::Length).target(ht),
                Field::choice(way, "sheet.flange.turn_direction", &mut self.way, &BEND_WAY_LABELS),
            ],
            CardDelete { tooltip: solidcraft_ui_text::tr_label("Remove this bend"), target: delete, clicked: &mut self.removed },
        )
    }
}

pub(crate) fn flange_fields(app: &mut SolveApp, k: &mut Sm, inputs: &[SelInput], body: &mut impl crate::dialogs::tool_body::ToolBody) {
    let Sm::Flange {
        ty,
        height,
        angle,
        radius,
        position,
        height_from,
        offset,
        ends,
        orientation,
        symmetric,
        flip,
        distance,
        reverse,
        rule,
        own,
        relief,
        relief_size,
        bend_relief,
        then,
        segments,
        profile_sketch,
        editing,
        profile,
        corners,
        corner_pairs,
        references,
        ..
    } = k
    else {
        return;
    };
    *ty = flange_type(inputs);
    let kind = FLANGE_TYPES.get(*ty).copied().map(solidcraft_ui_text::tr_by_id).unwrap_or("");
    let mut fields = vec![Field::value("sm_flange_type", "Type", kind)];
    let from_rule = solidcraft_ui_text::tr_label("from the rule");
    let none = solidcraft_ui_text::tr_label("none");
    app.preview.hovered_corner = None;
    references.hovered = None;
    if *ty != 1 {
        let names = rule_names(app);
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        if *ty == 2 {
            fields.push(Field::expr("sm_flange_distance", "Distance", distance, "").with_quantity(Quantity::Length));
        }
        fields.push(Field::choice("sm_rule", "Rule", rule, &names));
        fields.push(Field::accessory("sheet_flange_rule_values", Accessory::BelowNote { label: "Rule", text: tr!("ui.sheet_flange_rule_values") }));
        let mut direction = usize::from(*symmetric);
        if *ty == 2 {
            fields.push(Field::options(
                "sheet_contour_options",
                vec![
                    Field::choice("sm_contour_orientation", "ui.orientation", orientation, &CONTOUR_ORIENTATIONS),
                    Field::choice("sm_contour_direction", "ui.direction", &mut direction, &CONTOUR_DIRECTIONS),
                    Field::expr("sm_contour_radius", "Bend Radius", radius, from_rule).with_quantity(Quantity::Length),
                    Field::toggle("sm_contour_flip", "Flip", flip),
                    Field::toggle("sm_contour_other_side", "Other side", reverse),
                ],
            ));
        } else {
            fields.push(Field::options("sheet_options", vec![Field::toggle("sm_flange_flip", "Flip", flip)]));
        }
        body.fields(fields);
        *symmetric = direction == 1;
        return;
    }
    let picks = items(inputs, 0);
    let was_flipped = *flip;
    let mut edges = edge_rows(picks, &references.keys, own, segments, was_flipped);
    let mut bends: Vec<_> = then.iter().enumerate().map(|(index, (_, _, other))| BendRow::new(index, *other)).collect();
    let mut joins = corner_rows(app, corners, corner_pairs, corner_sheet_thickness(app, inputs, false, None));
    // Overrides display the inherited value until a reference has its own draft.
    let inherited_angle = angle.clone();
    let inherited_height = height.clone();
    fields.extend([
        Field::expr("sm_flange_height", "Height", height, "").with_quantity(Quantity::Length),
        Field::expr("sm_flange_angle", "Angle", angle, "").with_quantity(Quantity::Angle),
        Field::choice("sm_pos", "Bend Position", position, &POSITION_LABELS),
        Field::choice("sm_height_from", "Height From", height_from, &HEIGHT_FROM_LABELS),
    ]);
    let mut add = false;
    let mut further = vec![
        Field::action("sm_add_bend", "Add bend", then.len() < 16, &mut add)
            .with_help(solidcraft_ui_text::tr_label("Another bend on the far edge of the last flange")),
    ];
    for (row, (a, h, _)) in bends.iter_mut().zip(then.iter_mut()) {
        further.push(row.field(a, h));
    }
    fields.push(Field::section("sm_further_bends", "Further Bends", true, further));
    fields.push(Field::section(
        "flange_edges",
        "Per Edge",
        true,
        edges.iter_mut().map(|edge| edge.card(&inherited_angle, &inherited_height)).collect(),
    ));
    let mut advanced = vec![
        Field::expr("sm_flange_radius", "Bend Radius", radius, from_rule).with_quantity(Quantity::Length),
        Field::expr("sm_flange_offset", "Bend Offset", offset, none).with_quantity(Quantity::Length),
        Field::choice("sm_flange_bend_relief", "Bend Relief Shape", bend_relief, &FLANGE_BEND_RELIEF_LABELS),
        Field::choice("sm_flange_relief", "Corner Relief Shape", relief, &FLANGE_RELIEF_LABELS),
        Field::expr("sm_flange_relief_size", "Corner Relief", relief_size, from_rule).with_quantity(Quantity::Length),
    ];
    advanced.extend(
        FLANGE_ENDS.iter().zip(ends.iter_mut()).map(|((id, label), value)| Field::expr(id, label, value, none).with_quantity(Quantity::Length)),
    );
    fields.push(Field::advanced("flange_advanced", advanced));
    if !joins.is_empty() {
        fields.push(corner_section(&mut joins, corners.len() < 2000));
    }
    let mut options = vec![Field::toggle("sm_flange_flip", "Flip", flip)];
    // An edit of a plain flange has no Profile Sketch to offer: it can't draw one (see
    // `editing`), and a flange with a profile can only keep it or drop it.
    if !*editing || profile.is_some() {
        options.push(Field::toggle("sm_flange_profile_sketch", "Profile Sketch", profile_sketch));
    }
    fields.push(Field::options("sheet_options", options));
    body.fields(fields);

    for (entry, row) in then.iter_mut().zip(&bends) {
        entry.2 = row.way == 1;
    }
    if let Some(index) = bends.iter().position(|row| row.removed) {
        then.remove(index);
    }
    if add && then.len() < 16 {
        then.push(("45 deg".into(), "20 mm".into(), false));
    }
    for mut edge in edges {
        edge.finish(was_flipped);
        if edge.alias.as_ref().is_none_or(|(a, _, _)| edge.angle != *a) {
            own[edge.own].1 = edge.angle;
        }
        if edge.alias.as_ref().is_none_or(|(_, h, _)| edge.height != *h) {
            own[edge.own].2 = edge.height;
        }
        if edge.alias.as_ref().is_none_or(|(_, _, list)| edge.list != *list) {
            segments[edge.segments].1 = edge.list;
        }
        if edge.hovered {
            references.hovered = Some(edge.pick.clone());
        }
    }
    apply_corner_rows(app, corners, joins);
}

/// The dialog's own rows (after the selection inputs); true when Enter was pressed in a value.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Sm, inputs: &mut Vec<SelInput>, extra: &Map<String, Value>) -> bool {
    let mut enter = false;
    let join = matches!(k, Sm::CornerJoin { .. });
    let saved_body = matches!(k, Sm::CornerJoin { saved: Some(_), .. }).then(|| extra.get("body").and_then(Value::as_str)).flatten();
    let thickness = corner_sheet_thickness(app, inputs, join, saved_body);
    app.preview.hovered_corner = None;
    match k {
        Sm::CornerJoin { kind, overlap, gap, saved, flipped } => {
            if let Some(names) = saved.as_ref() {
                let names: Vec<_> = names.iter().map(ToString::to_string).collect();
                let sources = [("sm_corner_covering", "ui.surface_corner_covering"), ("sm_corner_covered", "ui.surface_corner_covered")];
                render(host, sources.into_iter().zip(&names).map(|((id, label), name)| Field::value(id, label, name).with_help(name)));
            }
            let can_swap =
                saved.is_some() || matches!(inputs.as_slice(), [covering, covered] if !covering.items.is_empty() && !covered.items.is_empty());
            let error = corner_overlap_error(&app.session.doc, *kind, overlap, thickness);
            let mut swapped = false;
            enter |= render(host, corner_fields(kind, overlap, gap, error.as_deref(), can_swap, *flipped, &mut swapped));
            if swapped {
                swap_corner(saved, inputs);
                *flipped = !*flipped;
            }
        }
        Sm::Flange { .. } => {} // The shared tool body emits the complete Flange declaration.
        Sm::Perforate { diameter, pitch, margin, pattern, cut } => {
            enter |= render(
                host,
                [
                    Field::expr("sm_perforate_diameter", "ui.diameter", diameter, ""),
                    Field::expr("sm_perforate_pitch", "ui.perforate_pitch", pitch, ""),
                    Field::expr("sm_perforate_margin", "Margin", margin, solidcraft_ui_text::tr_label("ui.perforate_margin_default")),
                    Field::choice("sm_perforate_pattern", "Pattern", pattern, &PERFORATION_LABELS),
                    Field::section(
                        "sm_perforate_options",
                        "Options",
                        true,
                        vec![Field::toggle("sm_perforate_cut_model", "ui.perforate_cut_model", cut)],
                    ),
                ],
            );
        }
        Sm::Hem { length, gap, flip } => {
            enter |= render(
                host,
                [
                    Field::value("sm_hem_type", "Type", solidcraft_ui_text::tr_label("Flat")),
                    Field::expr("sm_hem_length", "Length", length, ""),
                    Field::expr("sm_hem_gap", "ui.sheet_gap", gap, solidcraft_ui_text::tr_label("from the rule")),
                    Field::section("sheet_options", "Options", true, vec![Field::toggle("sm_hem_flip", "Flip", flip)]),
                ],
            );
        }
        Sm::Fold { angle, radius, position, flip, stays } => {
            enter |= render(
                host,
                [
                    Field::choice("sm_fold_pos", "Bend Line Position", position, &FOLD_POSITION_LABELS),
                    Field::expr("sm_fold_angle", "Angle", angle, ""),
                    Field::expr("sm_fold_radius", "Bend Radius", radius, solidcraft_ui_text::tr_label("from the rule")),
                    Field::section("sheet_options", "Options", true, vec![Field::toggle("sm_fold_flip", "Flip", flip)]),
                ],
            );
            stays_row(host, inputs, stays, "sm_fold_stays", "sm_fold_swap");
        }
        Sm::Path { radius } => {
            path_chain(app, inputs);
            // What the path makes: a flange per line, as long as the line (the sketch's lengths).
            let lengths = path_lengths(app, inputs);
            let flanges = if lengths.is_empty() {
                solidcraft_ui_text::tr_label("pick the path").to_string()
            } else {
                let each: Vec<String> = lengths.iter().map(|l| format!("{l:.1}")).collect();
                format!("{} mm", each.join(" · "))
            };
            render(host, [Field::value("sm_path_flanges", "Flanges", &flanges)]);
            render(host, [Field::hint("sm_flange_path_hint", solidcraft_ui_text::tr_label("set by the sketch's lines"))]);
            enter |= render(host, [Field::expr("sm_path_radius", "Bend Radius", radius, solidcraft_ui_text::tr_label("from the rule"))]);
        }
        Sm::Jog { offset, measure, angle, radius, position, flip, stays } => {
            enter |= render(
                host,
                [
                    Field::expr("sm_jog_offset", "Offset", offset, ""),
                    Field::choice("sm_jog_measure", jog_measure_label(), measure, &JOG_MEASURE_LABELS),
                    Field::expr("sm_jog_angle", "Angle", angle, ""),
                    Field::choice("sm_jog_pos", "Bend Line Position", position, &JOG_POSITION_LABELS),
                    Field::expr("sm_jog_radius", "Bend Radius", radius, solidcraft_ui_text::tr_label("from the rule")),
                    Field::section("sheet_options", "Options", true, vec![Field::toggle("sm_jog_flip", "Flip", flip)]),
                ],
            );
            stays_row(host, inputs, stays, "sm_jog_stays", "sm_jog_swap");
        }
        Sm::Hardware { kind, thread, length } => {
            render(host, [Field::choice("sm_hardware_kind", "Type", kind, &HARDWARE_LABELS)]);
            let which = HARDWARE_KINDS.get(*kind).copied().unwrap_or(HardwareKind::Nut);
            // The sizes the table has for the kind: a thread it lacks falls back to the first.
            let sizes = hardware_sizes_of(which);
            let names: Vec<&str> = sizes.iter().map(|size| size.thread).collect();
            let mut at = names.iter().position(|name| *name == thread.as_str()).unwrap_or(0);
            render(host, [Field::choice("sm_hardware_thread", "ui.hardware_thread", &mut at, &names)]);
            if let Some(name) = names.get(at).filter(|name| **name != thread.as_str()) {
                *thread = (*name).to_string();
            }
            let limits = sizes.get(at).map(|size| {
                let (hole, sheet, edge) = (size.hole.to_string(), size.min_sheet.to_string(), size.edge.to_string());
                tr!("ui.hardware_limits", hole = hole.as_str(), sheet = sheet.as_str(), edge = edge.as_str())
            });
            enter |= render(
                host,
                which
                    .has_length()
                    .then(|| Field::expr("sm_hardware_length", "Length", length, ""))
                    .into_iter()
                    .chain(limits.as_deref().map(|text| Field::hint("sm_hardware_limits", text))),
            );
            // What the sheet cannot hold is said as it is previewed: a sheet too thin is refused (the
            // preview's error, shown with the dialog's), a centre too near an edge or a bend warns.
            if let Some(warning) = app.preview.warning.as_deref() {
                render(host, [Field::warning("sheet_warning", warning)]);
            }
        }
        Sm::Tab {} => {
            // No thickness to set: the tab takes the sheet's own.
            render(host, [Field::value("sm_tab_thickness", "Thickness", solidcraft_ui_text::tr_label("from the rule"))]);
        }
        Sm::Unfold { .. } => {}
        Sm::Convert { rule, side, thin, keep_body } => {
            rule_combo(app, host, "sm_conv_rule", rule);
            let labels = MATERIAL_SIDES.map(|(_, label)| label);
            render(host, [Field::choice("sm_conv_side", "Material", side, &labels)]);
            render(host, [Field::toggle("sm_conv_keep_body", "sheet.convert.keep_body", keep_body).with_help(tr!("sheet.convert.keep_body_hint"))]);
            // A solid that is sheet metal already: Recognize keeps its own sides. Never shown
            // for a surface body, which is surfaces only.
            if let Some(name) = picked_body(inputs)
                && thin.as_ref().is_none_or(|(b, _)| *b != name)
            {
                let own = own_thickness(app, &name);
                *thin = Some((name, own));
            }
            if let Some((_, Some(t))) = thin.as_ref() {
                let hint = tr!("sheet.convert_thin_hint", thickness = &format!("{t:.3}"));
                render(host, [Field::hint("sm_convert_thin_hint", &hint)]);
            }
        }
        Sm::Recognize { rule, new_rule, keep_radii, measured } => {
            // Read again when the body, the Surface Face or the Skip Faces change.
            let key = picked_body(inputs).map(|name| (name, items(inputs, 1).face_points().first().copied(), items(inputs, 2).face_points()));
            if let Some(key) = key
                && measured.as_ref().is_none_or(|(k, _)| *k != key)
            {
                let read = measure_text(app, &key.0, key.1, &key.2);
                *measured = Some((key, read));
            }
            match measured.as_ref() {
                Some((_, Ok(text))) => {
                    render(host, [Field::hint("sm_recognize_measurement", text)]);
                }
                Some((_, Err(why))) => {
                    render(host, [Field::warning("sheet_warning", why)]);
                }
                None => {}
            }
            // Under the modeled radii it keeps, so it stays in view in a low window.
            render(
                host,
                [Field::toggle("sm_rec_keep_radii", "sheet.recognize.keep_radii", keep_radii).with_help(tr!("sheet.recognize.keep_radii_hint"))],
            );
            rule_combo(app, host, "sm_rec_rule", rule);
            enter |= render(host, [Field::expr("sm_rec_new_rule", "New Rule", new_rule, solidcraft_ui_text::tr_label("none: the rule above"))]);
        }
        Sm::Rules { pick, name, values, relief, bend_relief, angles, unfold, active, loaded, material } => {
            let rules = rule_list(app);
            crate::rule_editor::rule_editor! {
                host, "sm_rules", rules, pick, name, active, loaded;
                new_name: format!("Rule{}", rules.len() + 1),
                load: {
                    // A new rule starts from the first rule.
                    let base = rules.get(*pick).cloned().unwrap_or_else(|| rules.first().cloned().unwrap_or_else(SheetRule::steel));
                    *values = vec![
                        crate::length_input::stored(&app.session.doc, &base.thickness),
                        base.k_factor.clone(),
                        crate::length_input::stored(&app.session.doc, &base.bend_radius),
                        crate::length_input::stored(&app.session.doc, &base.relief_width),
                        crate::length_input::stored(&app.session.doc, &base.relief_depth),
                        crate::length_input::stored(&app.session.doc, &base.corner_relief),
                        crate::length_input::stored(&app.session.doc, &base.hem_gap),
                        crate::length_input::stored(&app.session.doc, &base.gap),
                        if base.unfold_value.trim().is_empty() {
                            String::new()
                        } else {
                            crate::length_input::stored(&app.session.doc, &base.unfold_value)
                        },
                    ];
                    *relief = RELIEF_SHAPES.iter().position(|s| s.eq_ignore_ascii_case(base.corner_relief_shape.trim())).unwrap_or(0);
                    *bend_relief = BEND_RELIEF_SHAPES.iter().position(|s| s.eq_ignore_ascii_case(base.bend_relief_shape.trim())).unwrap_or(0);
                    *angles = ANGLE_DISPLAYS.iter().position(|d| d.eq_ignore_ascii_case(base.angle_display.trim())).unwrap_or(0);
                    *unfold = unfold_index(&base.unfold_method);
                    *active = app.session.doc.sheet_rule(None).name == base.name || *pick >= rules.len();
                    material.clone_from(&base.material);
                },
                fields: {
                    render(host, [Field::text("sm_rule_material", "Material", material, "Material")]);
                    // The 90° value (the last field) takes the K Factor row's place when the rule
                    // unfolds by bend deduction or allowance.
                    let split = values.len().min(RULE_FIELDS.len() - 1);
                    let (main, extra) = values.split_at_mut(split);
                    let mut switched_from = None;
                    for ((key, label), v) in RULE_FIELDS.iter().zip(main.iter_mut()) {
                        if *key == "relief_width" {
                            // The bend relief's shape goes with its size, the two rows below.
                            render(host, [Field::choice("sm_bend_relief_shape", "Bend Relief Shape", bend_relief, &BEND_RELIEF_SHAPE_LABELS)]);
                        }
                        if *key == "corner_relief" {
                            // The shape goes with its size, the row below.
                            render(host, [Field::choice("sm_relief_shape", "Corner Relief Shape", relief, &RELIEF_SHAPE_LABELS)]);
                        }
                        if *key == "k_factor" {
                            switched_from = Some(*unfold);
                            render(host, [Field::choice("sm_unfold_method", "Unfold", unfold, &UNFOLD_METHOD_LABELS)]);
                            if let (Some(value_label), Some(value)) = (UNFOLD_VALUE_LABELS.get(*unfold).filter(|l| !l.is_empty()), extra.first_mut()) {
                                enter |= render(host, [Field::expr("sm_unfold_value", value_label, value, "")]);
                                continue;
                            }
                        }
                        enter |= render(host, [Field::expr(key, label, v, "")]);
                    }
                    if let Some(before) = switched_from.filter(|before| before != unfold) {
                        switch_unfold(&app.session.doc, main, extra, before, *unfold);
                    }
                    render(host, [Field::choice("sm_angle_display", "Angle Display", angles, &ANGLE_DISPLAY_LABELS)]);
                }
            }
            let mut delete = false;
            if *pick < rules.len() && !app.session.doc.sheet.rules.is_empty() {
                render(host, [Field::action("sm_delete_rule", solidcraft_ui_text::tr_label("Delete rule"), true, &mut delete)]);
            }
            if delete {
                let n = rules.get(*pick).map(|r| r.name.clone()).unwrap_or_default();
                match app.run("sheet.manage_rules", json!({"name": n, "delete": true})) {
                    Ok(_) => {
                        *pick = 0;
                        *loaded = None;
                    }
                    Err(e) => app.set_status(e, true),
                }
            }
        }
        Sm::ExportDxf { body, every, options } => {
            dxf_body_row(app, host, body, every);
            dxf_options_rows(host, options);
        }
        Sm::FlatPattern { data, key, status, export, hardware_notes, profile } => {
            let body = inputs.first().and_then(|i| i.items.first()).and_then(|x| if let Sel::Body { name } = x { Some(name.clone()) } else { None });
            let want = (app.session.revision, body.clone());
            if key.as_ref() != Some(&want) {
                *export = None;
                let mut p = json!({});
                if let Some(b) = &body {
                    p["body"] = json!(b);
                }
                *data = Some(app.session.execute("sheet.flat_pattern", &p).map_err(|e| e.to_string()));
                *key = Some(want);
            }
            match data {
                Some(Ok(v)) => {
                    let size = &v["flat_size_mm"];
                    // Keep the X and Y dimensions on separate rows so both fit in the panel.
                    let [size_x, size_y, flat_thickness] = [0, 1, 2].map(|i| crate::prefs::show_mm(app, size[i].as_f64().unwrap_or(0.0), 1));
                    let bends = v["bends"].as_array().cloned().unwrap_or_default();
                    let bend_count = bends.len().to_string();
                    render(
                        host,
                        [
                            Field::value("sm_flat_body", "Body", v["body"].as_str().unwrap_or("")),
                            Field::value("sm_flat_size_x", "Flat size X", &size_x),
                            Field::value("sm_flat_size_y", "Flat size Y", &size_y),
                            Field::value("sm_flat_thickness", "Thickness", &flat_thickness),
                            Field::value("sm_flat_bend_count", "Bends", &bend_count),
                        ],
                    );
                    for b in bends.iter().take(50) {
                        let number = b["bend"].as_u64().unwrap_or(0);
                        let up = b["direction"] == "up";
                        let value = format!(
                            "{} {:.1}°  R{}",
                            if up { "Up" } else { "Down" },
                            b["angle_deg"].as_f64().unwrap_or(0.0),
                            crate::prefs::show_mm(app, b["radius"].as_f64().unwrap_or(0.0), 1)
                        );
                        render(host, [Field::value(&format!("bend_{number}"), &format!("  Bend {number}"), &value)]);
                    }
                    // Rolls (#6748), each as a bend has its row: how far it turns, its inside
                    // radius (a cone's runs along it), and how wide it lies in the flat.
                    let rolls = v["roll_table"].as_array().cloned().unwrap_or_default();
                    if !rolls.is_empty() {
                        let roll_count = rolls.len().to_string();
                        let roll_values: Vec<_> = rolls
                            .iter()
                            .take(50)
                            .enumerate()
                            .map(|(index, r)| {
                                let id = format!("sm_flat_roll_{index}");
                                let label = format!("  Roll {}", r["roll"].as_u64().unwrap_or(0));
                                let radius = r["radius"].as_f64().map(|x| format!("  R{}", crate::prefs::show_mm(app, x, 1))).unwrap_or_default();
                                let value = format!(
                                    "{:.1}°{radius}  {} x {}",
                                    r["angle_deg"].as_f64().unwrap_or(0.0),
                                    crate::prefs::show_mm(app, r["width"].as_f64().unwrap_or(0.0), 1),
                                    crate::prefs::show_mm(app, r["length"].as_f64().unwrap_or(0.0), 1)
                                );
                                (id, label, value)
                            })
                            .collect();
                        render(
                            host,
                            std::iter::once(Field::value("sm_flat_roll_count", "Rolls", &roll_count))
                                .chain(roll_values.iter().map(|(id, label, value)| Field::value(id, label, value))),
                        );
                    }
                    // Only a sheet with press-in hardware has notes to ask for.
                    if v["hardware"].as_array().is_some_and(|h| !h.is_empty()) {
                        render(
                            host,
                            [Field::section(
                                "sheet_flat_options",
                                "Options",
                                true,
                                vec![Field::toggle("sm_flat_hardware_notes", "ui.hardware_notes", hardware_notes)],
                            )],
                        );
                    }
                    if dxf_profile_rows(app, host, profile) {
                        *status = None;
                    }
                    if let Some(options) = export {
                        dxf_options_rows(host, options);
                        let mut save = false;
                        let mut cancel = false;
                        render(
                            host,
                            [
                                Field::action("sm_flat_dxf_save", solidcraft_ui_text::tr_label("Export DXF…"), true, &mut save)
                                    .target("dialog:sheet_dxf:save"),
                                Field::action("sm_flat_dxf_cancel", tr!(app, "ui.cancel"), true, &mut cancel).target("dialog:sheet_dxf:cancel"),
                            ],
                        );
                        if save {
                            *status = Some(match dxf_profile_checked(profile) {
                                Err(refusal) => refusal,
                                Ok(file) => export_flat_with_profile(
                                    app,
                                    v["body"].as_str().unwrap_or(""),
                                    Some(DxfExportOptions { hardware_notes: *hardware_notes, ..*options }),
                                    file,
                                ),
                            });
                        }
                        if save || cancel {
                            *export = None;
                        }
                    } else if export_button(host, "dialog:sheet_dxf:options") {
                        match dxf_profile_checked(profile) {
                            Err(refusal) => *status = Some(refusal),
                            Ok(_) => *export = Some(DxfExportOptions::default()),
                        }
                    }
                    let mut export_bend_table = false;
                    render(
                        host,
                        [Field::action(
                            "sm_flat_export_bend_table",
                            solidcraft_ui_text::tr_label("Export Bend Table…"),
                            true,
                            &mut export_bend_table,
                        )],
                    );
                    if export_bend_table {
                        *status = Some(export_flat(app, v["body"].as_str().unwrap_or(""), None));
                    }
                    if let Some(s) = status {
                        render(host, [Field::hint("sm_flat_export_status", s.as_str())]);
                    }
                    dxf_profile_change_rows(host, profile.as_ref());
                }
                Some(Err(e)) => {
                    let rows = [Report::Error(e.to_string())];
                    render(host, [Field::content("sm_flat_error", Content::Report(&rows))]);
                }
                None => {}
            }
        }
    }
    enter
}

fn export_button(host: &mut impl ToolBody, handle: &str) -> bool {
    let mut clicked = false;
    render(host, [Field::action("sm_export_dxf", solidcraft_ui_text::tr_label("Export DXF…"), true, &mut clicked).target(handle)]);
    clicked
}

/// Which sheet metal body Export DXF writes, in a design with several: one of them, or every one.
/// Every one goes to a folder, so it is offered only where a folder can be picked.
fn dxf_body_row(app: &SolveApp, host: &mut impl ToolBody, body: &mut String, every: &mut bool) {
    let sheets = sheet_bodies(app);
    if sheets.len() < 2 {
        *every = false;
        return;
    }
    let all = tr!("sheet.dxf.every_body");
    let folder = !cfg!(target_arch = "wasm32") && app.services.pick_folder.is_some();
    let names: Vec<&str> = sheets.iter().map(String::as_str).chain(folder.then_some(all)).collect();
    let mut at = if *every && folder { sheets.len() } else { sheets.iter().position(|name| name == body).unwrap_or(sheets.len() - 1) };
    render(host, [Field::choice("sheet_dxf_body", "Body", &mut at, &names).target("dialog:sheet_dxf:body")]);
    *every = at >= sheets.len();
    if let Some(name) = sheets.get(at).filter(|name| *name != body) {
        name.clone_into(body);
    }
}

/// The design's sheet metal bodies, in the order the commands list them.
fn sheet_bodies(app: &SolveApp) -> Vec<String> {
    app.session.model.state().surface_sheets.iter().map(|sheet| sheet.body.clone()).collect()
}

fn dxf_options_rows(host: &mut impl ToolBody, options: &mut DxfExportOptions) {
    let units = [tr!("unit.mm.short"), tr!("unit.inch.short")];
    render(
        host,
        [
            Field::choice("sheet_dxf_units", tr!("ui.units"), &mut options.units, &units).target("dialog:sheet_dxf:units"),
            Field::toggle("sheet_dxf_bend_lines", tr!("sheet.dxf.bend_lines"), &mut options.bend_lines).target("dialog:sheet_dxf:bend_lines"),
            Field::toggle("sheet_dxf_markings", tr!("sheet.dxf.markings"), &mut options.markings).target("dialog:sheet_dxf:markings"),
        ],
    );
}

/// The ribbon exports use the same options and save picker as the flat-pattern panel. Keep the
/// commands' default target (the last sheet body) and leave programmatic calls headless.
pub fn start_export(app: &mut SolveApp, id: &str) -> bool {
    let dxf = match id {
        "sheet.export_dxf" => true,
        "sheet.export_bend_table" => false,
        _ => return false,
    };
    let state = app.session.model.state();
    let last = state.surface_sheets.last().map(|sheet| sheet.body.clone());
    drop(state);
    if let Some(body) = last {
        if dxf {
            if app.dialog.is_some() {
                crate::dialogs::cancel(app);
            }
            app.view_windows.start_tool_panel(app.docs.current_tab());
            app.dialog = Some(Dialog::new(Kind::Sheet(Sm::ExportDxf { body, every: false, options: DxfExportOptions::default() }), vec![]));
        } else {
            export_flat(app, &body, None);
        }
    } else {
        // Let the command report its ordinary "no sheet body" error without opening a picker;
        // nothing starts, so the ribbon goes back to the tab it was started from (#10540).
        if app.run(id, json!({})).is_err() {
            app.restore_command_tab();
        }
    }
    true
}

/// The status line once a flat pattern's DXF or bend table is written.
pub(crate) fn report_flat(app: &mut SolveApp, path: &str, _result: &Value) {
    let shown = crate::display_user_path(path);
    app.set_localized_status(format!("Exported {shown}"), false);
}

/// `dxf`: the DXF's choices (with `hardware_notes`, a note beside each press-in hardware hole);
/// none: the bend table.
pub(crate) fn export_flat(app: &mut SolveApp, body: &str, dxf: Option<DxfExportOptions>) -> String {
    export_flat_with_profile(app, body, dxf, None)
}

/// As `export_flat`. `profile` is the DXF profile file the Flat Pattern panel chose
/// (`sheet.export_dxf`'s `profile`); the bend table has none.
fn export_flat_with_profile(app: &mut SolveApp, body: &str, dxf: Option<DxfExportOptions>, profile: Option<&str>) -> String {
    let profile = profile.filter(|_| dxf.is_some()).map(str::to_string);
    let (extension, command) = if dxf.is_some() { ("dxf", "sheet.export_dxf") } else { ("csv", "sheet.export_bend_table") };
    let name = format!("{}-{body}.{extension}", app.session.doc.name);
    let body = body.to_string();
    app.pick_save(&name, &[extension], move |app, path| {
        let message = if let Some(path) = path {
            let mut params = json!({"body": body, "path": path});
            if let Some(options) = dxf {
                options.write(&mut params);
            }
            if let Some(profile) = &profile {
                params["profile"] = json!(profile);
            }
            if let Some(profile) = &profile {
                params["profile"] = json!(profile);
            }
            match app.run(command, params) {
                // Waiting for the rebuild: the status line says so, and it is said when written.
                Ok(r) if crate::file_load::waits_for_rebuild(&r) => {
                    let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
                    tr!(language, "file_load.export_waiting", path = &crate::display_user_path(&path))
                }
                Ok(r) => {
                    let shown = crate::display_user_path(&path);
                    report_flat(app, &path, &r);
                    format!("Saved {shown}")
                }
                Err(e) => e,
            }
        } else {
            "Export cancelled".into()
        };
        if let Some(d) = app.dialog.as_mut()
            && let Kind::Sheet(Sm::FlatPattern { status, .. }) = &mut d.kind
        {
            *status = Some(message);
        }
    });
    "Choose an export file…".into()
}

/// Asks for a folder, then writes every sheet metal body's flat pattern there, a file each named
/// after the design and the body. A file that is already there is never replaced: then nothing is
/// written, as with the selected sheets of a drawing.
pub(crate) fn export_every_flat(app: &mut SolveApp, options: DxfExportOptions) {
    let design = app.session.uid;
    app.pick_folder("", move |app, folder| {
        let Some(folder) = folder else { return };
        if app.session.uid != design {
            app.set_status(tr!("sheet.dxf.design_changed"), true);
            return;
        }
        let name = crate::file_picker::offered_file_name(&format!("{}.dxf", app.session.doc.name), cfg!(windows));
        let path = std::path::Path::new(&folder).join(name).to_string_lossy().into_owned();
        let files = solidcraft_engine::cmd::flat_pattern_files(&path, &sheet_bodies(app)).unwrap_or_default();
        if let Some(taken) = files.iter().find(|file| std::fs::symlink_metadata(file).is_ok()) {
            app.set_status(tr!("sheet.dxf.file_exists", path = &crate::display_user_path(taken)), true);
            return;
        }
        let mut params = json!({"per_body": true, "path": path});
        options.write(&mut params);
        match app.run("sheet.export_dxf", params) {
            Ok(reply) => {
                let count = reply["files"].as_array().map_or(0, Vec::len).to_string();
                app.set_localized_status(tr!("sheet.dxf.saved_files", count = &count, folder = &crate::display_user_path(&folder)), false);
            }
            Err(error) => app.set_status(error, true),
        }
    });
}

// ---- commands ----

fn rule_value(app: &SolveApp, rule: usize) -> Option<String> {
    rule.checked_sub(1).and_then(|i| rule_list(app).get(i).map(|r| r.name.clone()))
}

/// A path flange's path is a chain: a line picked into Path brings every line joined to it end
/// to end, so one click takes the whole path.
/// Which side of a fold's or jog's line as drawn stays, seen from the sheet's surface. A new one
/// decides it as it is made (the side of the face picked, else the side more of the sheet joins)
/// and keeps it; an edit shows its own side, and swaps it. A face picked decides it again.
/// Which side of the line as drawn stays, seen from the sheet's surface. A new fold or jog
/// decides it as it is made (the side of the face picked, else the side more of the sheet
/// joins) and keeps it; an edit shows the feature's own side, and swaps it. A face picked
/// decides it again.
fn stays_row(host: &mut impl ToolBody, inputs: &[SelInput], stays: &mut usize, value_id: &str, swap_id: &str) {
    let picked = inputs.get(1).is_some_and(|i| !i.items.is_empty());
    let stationary_side = solidcraft_ui_text::tr_label(match *stays {
        _ if picked => "Fixed Face",
        1 => "Left",
        2 => "Right",
        _ => "Automatic",
    });
    let mut swapped = false;
    render(
        host,
        std::iter::once(Field::value(value_id, "Stationary Side", stationary_side))
            .chain((!picked && *stays > 0).then(|| Field::action(swap_id, solidcraft_ui_text::tr_label("Swap"), true, &mut swapped))),
    );
    if swapped {
        *stays = 3 - *stays;
    }
}

fn path_chain(app: &SolveApp, inputs: &mut [SelInput]) {
    let edge = inputs.first().and_then(|i| i.items.edge_points().first().copied());
    let Some(input) = inputs.get_mut(1) else { return };
    let st = crate::open_meshing::session_world(&app.session);
    // The path is in the sketch its picks name (#3726).
    let Some(ss) = crate::dialogs::picks_sketch(app, &input.items, None).and_then(|k| st.sketch(k)) else { return };
    let mut ids: Vec<String> = Vec::new();
    for id in input.items.curve_ids() {
        let chain = match ss.sketch.curve_index(&id) {
            Some(ci) => {
                ss.sketch.chain(ci).into_iter().filter_map(|c| ss.sketch.curves.get(c)).filter(|c| !c.construction).map(|c| c.id.clone()).collect()
            }
            None => vec![id],
        };
        for id in chain {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    // In order along the path, so the flanges read from the edge out.
    if let Ok(mut order) = ss.chain_order(&ids) {
        // From the end nearer the picked edge.
        let near = |id: Option<&String>| {
            let segs = id.and_then(|id| ss.sketch.curve_index(id)).map(|ci| ss.sketch.segs(ci)).unwrap_or_default();
            let ends = [segs.first().map(|s| s.start()), segs.last().map(|s| s.end())];
            ends.into_iter().flatten().map(|p| edge.map_or(0.0, |e| ss.plane.to_world(p).dist(e))).fold(f64::INFINITY, f64::min)
        };
        if near(order.last()) < near(order.first()) {
            order.reverse();
        }
        ids = order;
    }
    let chained: Vec<Sel> = ids.iter().map(|id| crate::selection::curve_pick(id, ss.feature, app.session.active_sketch)).collect();
    if chained != input.items {
        input.items = chained;
    }
}

/// The lengths of the path's lines, in the order picked (mm).
fn path_lengths(app: &SolveApp, inputs: &[SelInput]) -> Vec<f64> {
    let st = crate::open_meshing::session_world(&app.session);
    let picks = items(inputs, 1);
    let Some(ss) = crate::dialogs::picks_sketch(app, picks, None).and_then(|k| st.sketch(k)) else { return Vec::new() };
    picks
        .curve_ids()
        .iter()
        .filter_map(|id| {
            let ci = ss.sketch.curve_index(id)?;
            Some(ss.sketch.segs(ci).iter().map(|s| s.start().dist(s.end())).sum())
        })
        .collect()
}

fn edge_points(inputs: &[SelInput]) -> Vec<Value> {
    items(inputs, 0).edge_points().into_iter().map(pt).collect()
}

/// The picked edges' points.
fn edge_point_list(inputs: &[SelInput]) -> Vec<Vec3> {
    items(inputs, 0).edge_points()
}

/// Where the own angle and height of the edge picked at `p` are kept (an empty entry on first use).
fn own_slot(own: &mut Vec<(Vec3, String, String)>, p: Vec3) -> usize {
    own.iter().position(|o| o.0.dist(p) < 1e-9).unwrap_or_else(|| {
        own.push((p, String::new(), String::new()));
        own.len() - 1
    })
}

/// The edges for `sheet.flange`, each with the stretches the dialog holds for that edge (the
/// command's per-edge `segments`); an edge with none is the whole edge, as before.
fn flange_edges_segmented(inputs: &[SelInput], own: &[(Vec3, String, String)], segments: &[(Vec3, Vec<SegmentRow>)]) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for (n, p) in edge_point_list(inputs).into_iter().enumerate() {
        let (a, h) = own.iter().find(|o| o.0.dist(p) < 1e-9).map(|o| (o.1.trim(), o.2.trim())).unwrap_or(("", ""));
        let list = segments.iter().find(|s| s.0.dist(p) < 1e-9).map(|s| s.1.as_slice()).unwrap_or(&[]);
        // An edge with nothing of its own is the plain point it always was.
        if a.is_empty() && h.is_empty() && list.is_empty() {
            out.push(pt(p));
            continue;
        }
        let mut edge = json!({"point": pt(p)});
        if !a.is_empty() {
            edge["angle"] = json!(a);
        }
        if !h.is_empty() {
            edge["height"] = json!(h);
        }
        if !list.is_empty() {
            let mut segs = Vec::with_capacity(list.len());
            for (m, row) in list.iter().enumerate() {
                let fraction = |k: &str, text: &str| -> Result<f64, String> {
                    let x = crate::ui_kit::parse_number(text)
                        .ok_or_else(|| format!("edge {} segment {}: {k} must be a fraction of the edge", n + 1, m + 1))?;
                    if !(0.0..=1.0).contains(&x) {
                        return Err(format!("edge {} segment {}: {k} must be a fraction from 0 to 1", n + 1, m + 1));
                    }
                    Ok(x)
                };
                let mut seg = json!({"from": fraction("from", &row.from)?, "to": fraction("to", &row.to)?});
                if !row.angle.trim().is_empty() {
                    seg["angle"] = json!(row.angle.trim());
                }
                if !row.height.trim().is_empty() {
                    seg["height"] = json!(row.height.trim());
                }
                if let Some(f) = row.flip {
                    seg["flip"] = json!(f);
                }
                // A relief only where the shape is not None: no key, no relief.
                if let Some((shape, width, depth)) = &row.relief
                    && let Some(name) = SEGMENT_RELIEFS.get(*shape).filter(|s| !s.is_empty())
                {
                    let mut r = json!({"shape": name});
                    if !width.trim().is_empty() {
                        r["width"] = json!(width.trim());
                    }
                    if !depth.trim().is_empty() {
                        r["depth"] = json!(depth.trim());
                    }
                    seg["relief"] = r;
                }
                segs.push(seg);
            }
            edge["segments"] = json!(segs);
        }
        out.push(edge);
    }
    Ok(out)
}

/// Profile Sketch with more or fewer edges than one.
const PROFILE_ONE_EDGE: &str = "Profile Sketch takes one edge: pick just one, or clear Profile Sketch";
/// Profile Sketch on an edge with segments, or an angle or height of its own.
const PROFILE_PLAIN_EDGE: &str = "Profile Sketch takes the whole edge at the flange's own angle and height: remove its segments and its own angle and height, or clear Profile Sketch";
/// Profile Sketch with further bends.
const PROFILE_NO_BENDS: &str = "Profile Sketch takes no further bends: bend the flange's far edge in its own feature, or clear Profile Sketch";
/// Profile Sketch with the height from anywhere but the outer sharp.
const PROFILE_HEIGHT_FROM: &str = "a flange from a profile sketch is as high as its profile: set Height From to Outer Sharp, or clear Profile Sketch";
/// Profile Sketch ticked while editing a flange that has none (see `Sm::Flange::editing`).
const PROFILE_ONLY_NEW: &str = "Profile Sketch draws its sketch for a new flange only: make this flange again with Profile Sketch ticked";

/// Why Profile Sketch can't make the flange the dialog sends, or None when it can. `edges` are
/// the edges as the command gets them ([`flange_edges_segmented`]): the command takes a profile
/// on one edge given as a plain point, so an edge sent as an object (with segments, or an angle
/// or height of its own, even one left over from an edge since removed) is refused like a second
/// edge. Further bends and a height from anywhere but the outer sharp are refused too.
fn profile_refusal(edges: &[Value], bends: usize, height_from: usize) -> Option<&'static str> {
    match edges {
        [edge] if !edge.is_array() => Some(PROFILE_PLAIN_EDGE),
        [_] if bends > 0 => Some(PROFILE_NO_BENDS),
        [_] if height_from > 0 => Some(PROFILE_HEIGHT_FROM),
        [_] => None,
        _ => Some(PROFILE_ONE_EDGE),
    }
}

/// Where the segments of the edge picked at `p` are kept (an empty entry on first use).
fn segments_slot(segments: &mut Vec<(Vec3, Vec<SegmentRow>)>, p: Vec3) -> usize {
    segments.iter().position(|s| s.0.dist(p) < 1e-9).unwrap_or_else(|| {
        segments.push((p, Vec::new()));
        segments.len() - 1
    })
}

/// Add one stretch to an edge's list: while the list is the dialog's own equal stretches they stay
/// equal, and a list the design gave keeps its fractions with the new stretch splitting the last
/// one where it ends.
fn add_segment(list: &mut Vec<SegmentRow>) {
    let id = list.iter().map(|row| row.id).max().unwrap_or_default().saturating_add(1);
    list.push(SegmentRow { id, equal: true, ..Default::default() });
    if list.iter().all(|r| r.equal) {
        let n = list.len();
        for (i, r) in list.iter_mut().enumerate() {
            r.from = format!("{}", i as f64 / n as f64);
            r.to = format!("{}", (i + 1) as f64 / n as f64);
        }
        return;
    }
    let i = list.len() - 1;
    let (Some(from), Some(to)) = (crate::ui_kit::parse_number(&list[i - 1].from), crate::ui_kit::parse_number(&list[i - 1].to)) else {
        return;
    };
    let mid = from + (to - from) / 2.0;
    list[i - 1].to = format!("{mid}");
    list[i].from = format!("{mid}");
    list[i].to = format!("{to}");
    list[i].equal = false;
    // A relief the split stretch carried stays at its outer end: the new last part, past the
    // junction the split made.
    list[i].relief = list[i - 1].relief.take();
}

/// Take one stretch out of an edge's list and keep the list a partition of the edge: the gap the
/// removed stretch leaves is bridged from the stretches beside it, never from the removed row,
/// whose fields may be mid-edit and empty. The stretch before the removed one reaches to where the
/// stretch after it starts (or to the edge's end when none follows), the list's first stretch
/// starts at the edge's start and its last ends at the edge's end, and removing the only stretch
/// leaves the whole edge. A boundary the user did not touch never moves: a neighbour whose value
/// doesn't parse is the only reason to fall back to equal stretches. Deleting never leaves a list
/// the command refuses unless another row's own value was already mid-edit.
fn remove_segment(list: &mut Vec<SegmentRow>, m: usize) {
    if m >= list.len() {
        return;
    }
    if list.len() == 1 {
        list.clear();
        return;
    }
    let fraction = |text: &str| crate::ui_kit::parse_number(text).filter(|x| (0.0..=1.0).contains(x));
    // The relief of the row removed describes the junction at its own end; the row before it takes
    // that end, so it takes the relief too, as it is: `None` clears the stale one it carried.
    // Removing the first stretch leaves no row that ends where it did, so its relief goes.
    let kept_relief = if m > 0 { list.get(m).and_then(|row| row.relief.clone()) } else { None };
    list.remove(m);
    for row in list.iter_mut() {
        row.equal = false;
    }
    // Where the gap the removed stretch leaves now ends: the stretch after it starts there, and
    // with none after it, the edge does.
    let target = match list.get(m) {
        Some(next) => fraction(&next.from),
        None => Some(1.0),
    };
    // The stretch before the removed one takes the gap. The removed row's `from`/`to` are not read.
    let bridged = match (target, m.checked_sub(1)) {
        // The removed stretch was the first: pinning the new first stretch's start covers it.
        (_, None) => true,
        (Some(to), Some(i)) => match list.get_mut(i) {
            Some(prev) => {
                let ok = fraction(&prev.from).is_some_and(|from| to > from);
                if ok {
                    prev.to = format!("{to}");
                }
                ok
            }
            None => false,
        },
        (None, Some(_)) => false,
    };
    if !bridged {
        let n = list.len();
        for (i, row) in list.iter_mut().enumerate() {
            row.from = format!("{}", i as f64 / n as f64);
            row.to = format!("{}", (i + 1) as f64 / n as f64);
        }
    }
    // The row that took the removed end takes the removed row's relief as it is: `None` included,
    // so a row that asked for no relief no longer leaves the predecessor's stale one behind.
    if m > 0
        && let Some(took) = list.get_mut(m - 1)
    {
        took.relief = kept_relief;
    }
    // The last stretch ends at the edge's end, where there is no junction to relieve: a relief
    // there would ask the command for a cut it refuses (R5), so it never stays.
    if let Some(last) = list.last_mut() {
        last.relief = None;
    }
    // The stretches cover the whole edge, ends included.
    if let Some(first) = list.first_mut() {
        first.from = "0".into();
    }
    if let Some(last) = list.last_mut() {
        last.to = "1".into();
    }
}

fn corner_sources(app: &SolveApp, inputs: &[SelInput]) -> Result<(String, SheetEdgeName, SheetEdgeName), String> {
    let Some(Sel::Face { body: covering_body, point: covering, .. }) = items(inputs, 0).first() else {
        return Err(tr!(app, "ui.surface_corner_pick_covering").to_owned());
    };
    let Some(Sel::Face { body: covered_body, point: covered, .. }) = items(inputs, 1).first() else {
        return Err(tr!(app, "ui.surface_corner_pick_covered").to_owned());
    };
    if covering_body != covered_body {
        return Err(tr!(app, "ui.surface_corner_same_body").to_owned());
    }
    let world = crate::open_meshing::session_world(&app.session);
    let body = world.bodies.iter().find(|body| &body.name == covering_body).ok_or_else(|| tr!(app, "ui.surface_corner_same_body"))?;
    let source = body.source_name.as_deref().unwrap_or(&body.name);
    let state = app.session.model.state();
    let sheet = state.surface_sheets.iter().find(|sheet| sheet.body == source).ok_or_else(|| tr!(app, "ui.surface_corner_same_body"))?;
    let built = state.body(source).ok_or_else(|| tr!(app, "ui.surface_corner_same_body"))?;
    let [covering_joint, covered_joint] = sheet.corner_joints_at(&body.body, [*covering, *covered], 1e-6).map_err(|error| error.to_string())?;
    let covering = sheet.bend_source_edge(covering_joint, built).map_err(|error| error.to_string())?;
    let covered = sheet.bend_source_edge(covered_joint, built).map_err(|error| error.to_string())?;
    Ok((source.to_string(), covering, covered))
}

/// The commands the dialog's OK runs (`extra`: parameters kept from the feature being edited).
/// Whether a refusal of `sheet.hardware` says what to change in the dialog (a sheet too thin for the
/// hardware, a size or a hole diameter the table lacks, a missing length, a place that is no sheet),
/// rather than a failure of the design or the kernel.
pub(crate) fn hardware_refusal(error: &str) -> bool {
    [
        "is made for a sheet of at least",
        "the table has no ",
        "takes a hole of ",
        "needs its `length`",
        "needs its length",
        "has no `length`",
        "`length` must be more than 0",
        "is not in a sheet metal part",
    ]
    .iter()
    .any(|known| error.contains(known))
}

/// What the Hardware dialog runs: one `sheet.hardware` per sketch whose points are picked, and one
/// per place picked on a face (a place on a sketch point follows the point, as a Single hole's
/// does). The picks decide which; nothing is run until one is made.
fn hardware_commands(
    app: &SolveApp,
    kind: usize,
    thread: &str,
    length: &str,
    inputs: &[SelInput],
    extra: &Map<String, Value>,
) -> Result<Vec<(String, Value)>, String> {
    let which = HARDWARE_KINDS.get(kind).copied().unwrap_or(HardwareKind::Nut);
    let mut base = json!({"kind": which.name(), "thread": thread});
    if which.has_length() {
        if length.trim().is_empty() {
            return Err(format!("a {} needs its length", which.name()));
        }
        base["length"] = json!(length);
    }
    let size_now = format!("{}:{thread}", which.name());
    for (key, value) in extra {
        let own = HARDWARE_OWN_KEYS.contains(&key.as_str());
        let stale = key == "diameter" && extra.get("diameter_for").and_then(Value::as_str) != Some(size_now.as_str());
        if !own && !stale {
            base[key] = value.clone();
        }
    }
    let flip = extra.get("flip").and_then(Value::as_bool).unwrap_or(false);
    let mut by_sketch: Vec<(u64, Vec<String>)> = Vec::new();
    let mut places: Vec<Value> = Vec::new();
    for x in items(inputs, 0) {
        match x {
            Sel::SketchPoint { id } => {
                let Some((sketch, point)) = id.split_once(':').and_then(|(sk, point)| Some((sk.parse::<u64>().ok()?, point))) else { continue };
                match by_sketch.iter_mut().find(|(sk, _)| *sk == sketch) {
                    Some((_, ids)) => ids.push(point.to_string()),
                    None => by_sketch.push((sketch, vec![point.to_string()])),
                }
            }
            Sel::Face { point, .. } => places.push(match crate::dialogs::single_point_at(app, extra, *point) {
                Some((sketch, id)) => json!({"sketch": sketch, "points": [id], "single": true}),
                None => json!({"position": pt(*point)}),
            }),
            _ => {}
        }
    }
    let sketches = by_sketch.into_iter().map(|(sketch, ids)| {
        let mut place = json!({"sketch": sketch, "points": ids});
        if flip {
            place["flip"] = json!(true);
        }
        place
    });
    let places: Vec<Value> = sketches.chain(places).collect();
    if places.is_empty() {
        return Err("select where the hardware goes: a place on a face, or sketch points".into());
    }
    Ok(places
        .into_iter()
        .map(|place| {
            let mut p = base.clone();
            if let (Some(p), Some(place)) = (p.as_object_mut(), place.as_object()) {
                p.extend(place.clone());
            }
            ("sheet.hardware".to_string(), p)
        })
        .collect())
}

pub fn commands(app: &SolveApp, k: &Sm, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let s = &app.session;
    let (cmd, mut p): (&str, Value) = match k {
        Sm::CornerJoin { kind, overlap, gap, saved, .. } => {
            let (body, covering, covered) = if let Some([covering, covered]) = saved {
                (extra.get("body").and_then(Value::as_str).map(str::to_string), covering.clone(), covered.clone())
            } else {
                let (body, covering, covered) = corner_sources(app, inputs)?;
                (Some(body), covering, covered)
            };
            let kind = corner_kind(*kind, overlap);
            let mut p = json!({"covering": covering, "covered": covered, "kind": kind});
            if let Some(body) = body {
                p["body"] = json!(body);
            }
            if kind == CornerJoinKind::PartialOverlap {
                put(&mut p, &[("overlap", overlap)]);
            }
            put(&mut p, &[("gap", gap)]);
            ("sheet.corner_join", p)
        }
        Sm::Flange {
            height,
            angle,
            radius,
            position,
            height_from,
            offset,
            ends,
            orientation,
            symmetric,
            flip,
            distance,
            reverse,
            rule,
            own,
            relief,
            relief_size,
            bend_relief,
            then,
            segments,
            profile_sketch,
            editing,
            profile,
            corners,
            ..
        } => {
            let mut p = match flange_type(inputs) {
                1 => {
                    let mut p = json!({"type": "edge", "edges": flange_edges_segmented(inputs, own, segments)?, "height": height, "angle": angle,
                        "position": POSITIONS.get(*position).copied().unwrap_or("inside")});
                    if (s.model.state().surface_sheets.len() > 1 || extra.contains_key("body"))
                        && let Some(body) = picked_edge_body(inputs)
                    {
                        p["body"] = json!(body);
                    }
                    put(&mut p, &[("radius", radius), ("offset", offset)]);
                    for key in ["k_factor", "bend_allowance"] {
                        if let Some(v) = extra.get(key) {
                            p[key] = v.clone();
                        }
                    }
                    for ((key, _), value) in FLANGE_ENDS.iter().zip(ends.iter()) {
                        put(&mut p, &[(key, value)]);
                    }
                    if let Some(from) = HEIGHT_FROM.get(*height_from).filter(|_| *height_from > 0) {
                        p["height_from"] = json!(from);
                    }
                    if let Some(shape) = relief.checked_sub(1).and_then(|i| RELIEF_SHAPES.get(i)) {
                        p["corner_relief_shape"] = json!(shape);
                    }
                    put(&mut p, &[("corner_relief", relief_size)]);
                    if let Some(shape) = bend_relief.checked_sub(1).and_then(|i| BEND_RELIEF_SHAPES.get(i)) {
                        p["bend_relief_shape"] = json!(shape);
                    }
                    if !corners.is_empty() {
                        p["corners"] = json!(
                            corners
                                .iter()
                                .map(|corner| {
                                    let kind = corner_kind(corner.kind, &corner.overlap);
                                    let [covering, covered] = &corner.sources;
                                    let mut params = json!({"covering": covering, "covered": covered, "kind": kind});
                                    if kind == CornerJoinKind::PartialOverlap {
                                        put(&mut params, &[("overlap", &corner.overlap)]);
                                    }
                                    put(&mut params, &[("gap", &corner.gap)]);
                                    params
                                })
                                .collect::<Vec<_>>()
                        );
                    }
                    // A split edge takes no `then` in v1: a chain needs one far edge to stand on,
                    // and the refusal names the edge whose segments took it away.
                    if !then.is_empty() {
                        let split =
                            edge_point_list(inputs).iter().position(|p| segments.iter().any(|(q, list)| q.dist(*p) < 1e-9 && !list.is_empty()));
                        if let Some(n) = split {
                            return Err(format!(
                                "edge {} is split into segments: a split edge takes no `then`; bend each segment's far edge in its own feature",
                                n + 1
                            ));
                        }
                        let mut bends = Vec::with_capacity(then.len());
                        for (n, (a, h, other)) in then.iter().enumerate() {
                            if h.trim().is_empty() {
                                return Err(format!("bend {} needs a height", n + 2));
                            }
                            let mut b = json!({"height": h});
                            put(&mut b, &[("angle", a)]);
                            // The bend's own side: the flange's, or the other one.
                            if *other {
                                b["flip"] = json!(!*flip);
                            }
                            bends.push(b);
                        }
                        p["then"] = json!(bends);
                    }
                    if *profile_sketch {
                        // A ticked Profile Sketch is never dropped for a plain flange: what the
                        // command would refuse is refused here, saying what to change.
                        let edges = p["edges"].as_array().map(Vec::as_slice).unwrap_or(&[]);
                        if let Some(why) = profile_refusal(edges, then.len(), *height_from) {
                            return Err(why.into());
                        }
                        match (*editing, *profile) {
                            // An edited flange keeps the sketch it has; it draws no other.
                            (true, Some(sketch)) => p["profile"] = json!(sketch),
                            (true, None) => return Err(PROFILE_ONLY_NEW.into()),
                            (false, _) => p["profile_sketch"] = json!(true),
                        }
                    } else if *editing && profile.is_some() {
                        // Cleared on a flange that has a profile: an explicit null, so the flange
                        // becomes a plain one and nothing kept from the feature brings it back.
                        p["profile"] = Value::Null;
                    }
                    p
                }
                2 => {
                    let ids: Vec<String> = items(inputs, 0).curve_ids();
                    let st = crate::open_meshing::session_world(s);
                    let sketch = items(inputs, 0)
                        .named_sketch()
                        .or_else(|| st.sketches.iter().rev().find(|ss| ids.iter().all(|id| ss.sketch.curve_index(id).is_some())).map(|ss| ss.feature))
                        .ok_or("pick lines of one sketch")?;
                    let mut p = json!({
                        "type": "contour",
                        "sketch": sketch,
                        "curves": ids,
                        "distance": distance,
                        "orientation": CONTOUR_ORIENTATION_VALUES.get(*orientation).copied().unwrap_or("side1"),
                        "symmetric": symmetric,
                        "reverse": reverse,
                    });
                    put(&mut p, &[("radius", radius)]);
                    p
                }
                _ => {
                    let ps: Vec<(u64, usize)> = items(inputs, 0).profiles();
                    let sketch = ps.first().map(|x| x.0).ok_or("select a profile, edges or sketch lines first")?;
                    let idx: Vec<usize> = ps.iter().filter(|x| x.0 == sketch).map(|x| x.1).collect();
                    json!({"type": "base", "sketch": sketch, "profiles": idx})
                }
            };
            p["flip"] = json!(flip);
            if let Some(r) = rule_value(app, *rule).filter(|_| p["type"] != "edge") {
                p["rule"] = json!(r);
            }
            ("sheet.flange", p)
        }
        Sm::Hem { gap, .. } => {
            let edges = edge_points(inputs);
            if edges.is_empty() {
                return Err("select sheet edges first".into());
            }
            let mut p = json!({"edges": edges});
            if (s.model.state().surface_sheets.len() > 1 || extra.contains_key("body"))
                && let Some(body) = picked_edge_body(inputs)
            {
                p["body"] = json!(body);
            }
            put(&mut p, &[("gap", gap)]);
            ("sheet.hem", p)
        }
        Sm::Fold { radius, stays, .. } | Sm::Jog { radius, stays, .. } => {
            let mut p = json!({});
            match items(inputs, 0).first() {
                Some(Sel::SketchCurve { id, sketch: named }) => {
                    let st = crate::open_meshing::session_world(s);
                    let sketch = named
                        .or_else(|| st.sketches.iter().rev().find(|ss| ss.sketch.curve_index(id).is_some()).map(|ss| ss.feature))
                        .ok_or("the line's sketch is gone")?;
                    p["sketch"] = json!(sketch);
                    p["curve"] = json!(id);
                }
                // An edited fold made from two points keeps them (in `extra`).
                _ if extra.contains_key("points") => {}
                _ if matches!(k, Sm::Jog { .. }) => return Err("select the jog line (a sketch line) first".into()),
                _ => return Err("select the bend line (a sketch line) first".into()),
            }
            put(&mut p, &[("radius", radius)]);
            if let Some(Sel::Face { point, body, .. }) = items(inputs, 1).first() {
                p["fixed"] = pt(*point);
                // The face says which sheet as well, where there are several.
                if !body.is_empty() && (s.model.state().surface_sheets.len() > 1 || extra.contains_key("body")) {
                    p["body"] = json!(body);
                }
            } else {
                // No face picked: the fold's or jog's own side, where it has one.
                match *stays {
                    1 => p["stays"] = json!("left"),
                    2 => p["stays"] = json!("right"),
                    _ => {}
                }
            }
            (if matches!(k, Sm::Jog { .. }) { "sheet.jog" } else { "sheet.fold" }, p)
        }
        Sm::Path { radius } => {
            let edge = edge_points(inputs).into_iter().next().ok_or("select the sheet edge first")?;
            let picks = items(inputs, 1);
            let curves = picks.curve_ids();
            if curves.is_empty() {
                return Err("select the path (sketch lines across the edge)".into());
            }
            let sketch = crate::dialogs::picks_sketch(app, picks, None).ok_or("the path's sketch is gone")?;
            let mut p = json!({"edge": edge, "sketch": sketch, "curves": curves});
            if (s.model.state().surface_sheets.len() > 1 || extra.contains_key("body"))
                && let Some(body) = picked_edge_body(inputs)
            {
                p["body"] = json!(body);
            }
            put(&mut p, &[("radius", radius)]);
            ("sheet.path_flange", p)
        }
        Sm::Tab {} => {
            let ps: Vec<(u64, usize)> = items(inputs, 0).profiles();
            match ps.first().map(|x| x.0) {
                Some(sketch) => {
                    let idx: Vec<usize> = ps.iter().filter(|x| x.0 == sketch).map(|x| x.1).collect();
                    ("sheet.tab", json!({"sketch": sketch, "profiles": idx}))
                }
                // An edited tab of all its sketch's profiles keeps them (in `extra`).
                None if extra.contains_key("sketch") => ("sheet.tab", json!({})),
                None => return Err("select the tab's profile: a closed sketch on a flat face of the sheet".into()),
            }
        }
        Sm::Perforate { margin, cut, .. } => {
            let mut p = json!({});
            put(&mut p, &[("margin", margin)]);
            // Cut into the solid: only said when asked, so a field left in the flat pattern saves as before.
            if *cut {
                p["cut"] = json!("model");
            }
            match items(inputs, 0).first() {
                Some(Sel::Body { name }) => p["body"] = json!(name),
                Some(Sel::Face { body, .. }) => p["body"] = json!(body),
                _ => {}
            }
            ("sheet.perforate", p)
        }
        Sm::Unfold { refold } => {
            let mut p = json!({});
            if let Some(Sel::Body { name }) = items(inputs, 0).first() {
                p["body"] = json!(name);
            }
            (if *refold { "sheet.refold" } else { "sheet.unfold" }, p)
        }
        Sm::Recognize { rule, new_rule, keep_radii, .. } => {
            let Some(body) = picked_body(inputs) else {
                return Err("select the body to recognize first".into());
            };
            let mut p = json!({"body": body});
            if let Some(face) = items(inputs, 1).face_points().first() {
                p["face"] = pt(*face);
            }
            let skip: Vec<Value> = items(inputs, 2).face_points().into_iter().map(pt).collect();
            if !skip.is_empty() {
                p["skip"] = json!(skip);
            }
            let bends: Vec<Value> = items(inputs, 3).edge_points().into_iter().map(pt).collect();
            if !bends.is_empty() {
                p["bends"] = json!(bends);
            }
            match new_rule.trim() {
                "" => {
                    if let Some(r) = rule_value(app, *rule) {
                        p["rule"] = json!(r);
                    }
                }
                name => p["new_rule"] = json!(name),
            }
            if *keep_radii {
                p["keep_radii"] = json!(true);
            }
            ("sheet.recognize", p)
        }
        Sm::Convert { rule, side, keep_body, .. } => {
            // No face is fixed: the body picked, or the one its bend edges or faces are on.
            let picks = items(inputs, 0).iter().chain(items(inputs, 1)).chain(items(inputs, 2)).chain(items(inputs, 3)).chain(items(inputs, 4));
            let Some(body) = picks
                .filter_map(|x| match x {
                    Sel::Body { name: body } | Sel::Edge { body, .. } | Sel::Face { body, .. } => Some(body.clone()),
                    _ => None,
                })
                .next()
            else {
                return Err("select the body to convert first".into());
            };
            let mut p = json!({"body": body});
            // Every sharp edge is cut open but these.
            let bends: Vec<Value> = items(inputs, 1).edge_points().into_iter().map(pt).collect();
            if !bends.is_empty() {
                p["bends"] = json!(bends);
            }
            // The faces picked make the sheet, with every face a bend joins to them; with none,
            // every face but the skipped ones does (the command refuses both).
            let skip: Vec<Value> = items(inputs, 2).face_points().into_iter().map(pt).collect();
            let faces: Vec<Value> = items(inputs, 3).face_points().into_iter().map(pt).collect();
            if let Some((face, more)) = faces.split_first() {
                p["face"] = face.clone();
                if !more.is_empty() {
                    p["faces"] = json!(more);
                }
            }
            if !skip.is_empty() {
                p["skip"] = json!(skip);
            }
            // A recess is an engraving only where its faces are picked for it.
            let engrave: Vec<Value> = items(inputs, 4).face_points().into_iter().map(pt).collect();
            if !engrave.is_empty() {
                p["engrave"] = json!(engrave);
            }
            if let Some((key, _)) = MATERIAL_SIDES.get(*side).filter(|_| *side > 0) {
                p["direction"] = json!(key);
            }
            if let Some(r) = rule_value(app, *rule) {
                p["rule"] = json!(r);
            }
            // Replacing the body is the default, and goes unsaid.
            if *keep_body {
                p["keep_body"] = json!(true);
            }
            ("sheet.convert", p)
        }
        Sm::Rules { pick, name, values, relief, bend_relief, angles, unfold, active, material, .. } => {
            let rules = rule_list(app);
            let fields = RULE_FIELDS.iter().map(|(key, _)| *key).zip(values);
            let mut p = crate::rule_editor::params(rules.get(*pick).map(|r| r.name.as_str()), name, *active, fields)?;
            // Sent when there is one, or to clear the one the rule has or a new rule would take from
            // the active rule (#18304).
            let inherited = rules.get(*pick).map_or_else(|| app.session.doc.sheet_rule(None).material, |r| r.material.clone());
            if !material.trim().is_empty() || !inherited.is_empty() {
                p["material"] = json!(material.trim());
            }
            p["corner_relief_shape"] = json!(RELIEF_SHAPES.get(*relief).copied().unwrap_or("notch"));
            p["bend_relief_shape"] = json!(BEND_RELIEF_SHAPES.get(*bend_relief).copied().unwrap_or("rectangular"));
            p["angle_display"] = json!(ANGLE_DISPLAYS.get(*angles).copied().unwrap_or("bend"));
            p["unfold_method"] = json!(UNFOLD_METHODS.get(*unfold).copied().unwrap_or("k_factor"));
            ("sheet.manage_rules", p)
        }
        Sm::FlatPattern { .. } | Sm::ExportDxf { .. } => return Ok(Vec::new()),
        Sm::Hardware { kind, thread, length } => return hardware_commands(app, *kind, thread, length, inputs, extra),
    };
    k.fill_simple_params(&mut p);
    if let Value::Object(m) = &mut p {
        for (k, v) in extra {
            // A sketch line picked in an edited fold or jog replaces the two points it was made
            // from: the engine reads `points` before `sketch` and `curve`.
            if k == "points" && m.contains_key("curve") {
                continue;
            }
            m.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![(cmd.to_string(), p)])
}

/// The dialog editing a sheet metal feature, filled from it.
pub fn for_feature(app: &SolveApp, kind: &FeatureKind) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let s = &app.session;
    let st = crate::open_meshing::session_world(s);
    let rule_index = |r: &Option<String>| r.as_ref().and_then(|n| rule_list(app).iter().position(|x| &x.name == n)).map_or(0, |i| i + 1);
    let mut extra = Map::new();
    let (k, items): (Sm, Vec<Sel>) = match kind {
        FeatureKind::SheetCornerJoin { body, corner } => {
            if let Some(body) = body {
                extra.insert("body".into(), json!(body));
            }
            let form = Sm::CornerJoin {
                flipped: false,
                kind: CORNER_KINDS.iter().position(|kind| *kind == corner.kind).unwrap_or(0),
                overlap: corner.overlap.as_ref().map(ToString::to_string).unwrap_or_default(),
                gap: corner.gap.as_ref().map(ToString::to_string).unwrap_or_default(),
                saved: Some([corner.covering.clone(), corner.covered.clone()]),
            };
            return Some((Kind::Sheet(form), Vec::new(), extra));
        }
        FeatureKind::SheetBase { sketch, profiles, rule, flip } => {
            let ps = st.sketch(sketch.0).map(|ss| profile_indices(ss, profiles)).unwrap_or_default();
            let mut f = new_flange(app, 0);
            if let Sm::Flange { flip: fl, rule: r, .. } = &mut f {
                *fl = *flip;
                *r = rule_index(rule);
            }
            (f, ps.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect())
        }
        FeatureKind::SheetContour { sketch, curves, distance, radius, rule, orientation, symmetric, flip, reverse, .. } => {
            let mut f = new_flange(app, 2);
            if let Sm::Flange { flip: fl, rule: r, distance: d, reverse: rv, radius: rad, orientation: o, symmetric: sym, .. } = &mut f {
                *fl = *flip;
                *rv = *reverse;
                *r = rule_index(rule);
                *d = distance.to_string();
                *rad = radius.as_ref().map(ToString::to_string).unwrap_or_default();
                *o =
                    orientation.as_deref().and_then(|value| CONTOUR_ORIENTATION_VALUES.iter().position(|candidate| *candidate == value)).unwrap_or(1);
                *sym = *symmetric;
            }
            (f, curves.iter().map(|id| crate::selection::curve_pick(id, sketch.0, app.session.active_sketch)).collect())
        }
        FeatureKind::SheetFlange {
            edges,
            height,
            angle,
            radius,
            position,
            flip,
            body,
            corner_relief_shape,
            corner_relief,
            height_from,
            bend_relief_shape,
            profile,
            corners,
            offset,
            start_setback,
            end_setback,
            start_extension,
            end_extension,
            k_factor,
            bend_allowance,
            open_picks: _,
            setback_from: _,
        } => {
            if let Some(b) = body {
                extra.insert("body".into(), json!(b));
            }
            // The dialog has no row for the bends' own K-factor or allowance (#32315): an edit
            // keeps the one the feature has.
            for (key, value) in [("k_factor", k_factor), ("bend_allowance", bend_allowance)] {
                if let Some(v) = value {
                    extra.insert(key.into(), json!(v.to_string()));
                }
            }
            // The edges' segments, by the point of the edge each belongs to: the fractions the
            // design has (a split edge keeps them; the equal stretches are the dialog's own), each
            // stretch's own angle, height and side, and an explicit side kept explicit.
            let mut segments: Vec<(Vec3, Vec<SegmentRow>)> = Vec::new();
            // The edges, and the angle and height some have of their own (kept by the point the
            // edge's selection carries).
            let (mut picked, mut own) = (Vec::new(), Vec::new());
            let body_filter = body.as_ref().map(|b| b.0.as_str());
            for e in edges {
                let Some(sel) = edge_sel_on(s, body_filter, e.point.0) else { continue };
                let Sel::Edge { point, .. } = &sel else { continue };
                if e.angle.is_some() || e.height.is_some() {
                    own.push((
                        *point,
                        e.angle.as_deref().map(str::to_string).unwrap_or_default(),
                        e.height.as_deref().map(str::to_string).unwrap_or_default(),
                    ));
                }
                if !e.segments.is_empty() {
                    let rows = e
                        .segments
                        .iter()
                        .enumerate()
                        .map(|(index, x)| SegmentRow {
                            id: index as u64 + 1,
                            from: format!("{}", x.from),
                            to: format!("{}", x.to),
                            angle: x.angle.as_deref().map(str::to_string).unwrap_or_default(),
                            height: x.height.as_deref().map(str::to_string).unwrap_or_default(),
                            flip: x.flip,
                            equal: false,
                            relief: x.relief.as_ref().map(|r| {
                                let at = SEGMENT_RELIEFS.iter().position(|s| s.eq_ignore_ascii_case(r.shape.trim())).unwrap_or(0);
                                (
                                    at,
                                    r.width.as_deref().map(str::to_string).unwrap_or_default(),
                                    r.depth.as_deref().map(str::to_string).unwrap_or_default(),
                                )
                            }),
                        })
                        .collect();
                    segments.push((*point, rows));
                }
                picked.push(sel);
            }
            let f = Sm::Flange {
                ty: 1,
                height: height.to_string(),
                angle: angle.to_string(),
                radius: radius.as_deref().map(str::to_string).unwrap_or_default(),
                position: POSITIONS.iter().position(|p| p == position).unwrap_or(0),
                height_from: height_from
                    .as_deref()
                    .and_then(|name| HEIGHT_FROM.iter().position(|h| h.eq_ignore_ascii_case(name.trim())))
                    .unwrap_or(0),
                offset: offset.as_deref().map(str::to_string).unwrap_or_default(),
                ends: Box::new(
                    [start_setback, end_setback, start_extension, end_extension].map(|e| e.as_deref().map(str::to_string).unwrap_or_default()),
                ),
                orientation: 1,
                symmetric: false,
                flip: *flip,
                distance: crate::dialogs::length_default(&app.session, "20"),
                reverse: false,
                rule: 0,
                own,
                relief: corner_relief_shape
                    .as_deref()
                    .and_then(|name| RELIEF_SHAPES.iter().position(|s| s.eq_ignore_ascii_case(name.trim())))
                    .map_or(0, |i| i + 1),
                relief_size: corner_relief.as_deref().map(str::to_string).unwrap_or_default(),
                bend_relief: bend_relief_shape
                    .as_deref()
                    .and_then(|name| BEND_RELIEF_SHAPES.iter().position(|s| s.eq_ignore_ascii_case(name.trim())))
                    .map_or(0, |i| i + 1),
                then: Vec::new(),
                segments,
                // A flange from a profile sketch reopens with it ticked and keeps that sketch,
                // which is where its outline is edited.
                profile_sketch: profile.is_some(),
                editing: true,
                profile: profile.map(|sketch| sketch.0),
                corners: corners
                    .iter()
                    .map(|corner| FlangeCorner {
                        sources: [corner.covering.clone(), corner.covered.clone()],
                        kind: CORNER_KINDS.iter().position(|kind| *kind == corner.kind).unwrap_or(0),
                        overlap: corner.overlap.as_ref().map(ToString::to_string).unwrap_or_default(),
                        gap: corner.gap.as_ref().map(ToString::to_string).unwrap_or_default(),
                    })
                    .collect(),
                corner_pairs: Vec::new(),
                corner_picks: Vec::new(),
                corner_query: None,
                references: Box::default(),
            };
            (f, picked)
        }
        FeatureKind::SheetHem { edges, body, .. } => {
            if let Some(b) = body {
                extra.insert("body".into(), json!(b));
            }
            let body_filter = body.as_ref().map(|b| b.0.as_str());
            (Sm::simple_restore(kind)?, edges.iter().filter_map(|p| edge_sel_on(s, body_filter, p.0)).collect())
        }
        FeatureKind::SheetFold { sketch, curve, a, b, fixed, stays, body, .. } => {
            if let Some(bd) = body {
                extra.insert("body".into(), json!(bd));
            }
            let k = Sm::simple_restore(kind)?;
            let (_, mut ins) = start(app, "sheet.fold")?;
            match curve {
                Some(c) => {
                    if let Some(i) = ins.first_mut() {
                        i.items = vec![match sketch {
                            Some(k) => crate::selection::curve_pick(c, k.0, app.session.active_sketch),
                            None => Sel::SketchCurve { id: c.clone(), sketch: None },
                        }];
                    }
                }
                // A fold given by two points keeps them.
                None => {
                    extra.insert("points".into(), json!([pt(a.0), pt(b.0)]));
                }
            }
            // The face picked as the fold was made decided the side that stays, which the fold
            // keeps (the Stationary Side row): an edit picks it no more, so the side is never
            // decided again from where that face lies now.
            if let Some(i) = ins.get_mut(1)
                && stays.is_none()
            {
                i.items = fixed.and_then(|f| face_sel(s, f.0)).into_iter().collect();
            }
            return Some((Kind::Sheet(k), ins, extra));
        }
        FeatureKind::SheetPath { edge, sketch, curves, body, .. } => {
            if let Some(bd) = body {
                extra.insert("body".into(), json!(bd));
            }
            let k = Sm::simple_restore(kind)?;
            let (_, mut ins) = start(app, "sheet.path_flange")?;
            if let Some(i) = ins.first_mut() {
                i.items = edge_sel_on(s, body.as_ref().map(|b| b.0.as_str()), edge.0).into_iter().collect();
            }
            if let Some(i) = ins.get_mut(1) {
                i.items = curves.iter().map(|id| crate::selection::curve_pick(id, sketch.0, app.session.active_sketch)).collect();
            }
            return Some((Kind::Sheet(k), ins, extra));
        }
        FeatureKind::Hole { hardware: Some(h), position, direction, diameter, points, .. } => {
            let which = HARDWARE_KINDS.iter().position(|k| *k == h.kind).unwrap_or(0);
            let length = h.length.as_ref().map_or_else(|| crate::dialogs::length_default(s, "10"), |e| e.to_string());
            let k = Sm::Hardware { kind: which, thread: h.thread.clone(), length };
            // A hole that is not the table's size keeps its own.
            // It is that size's alone (`diameter_for`): the window has no diameter field, so a kind or
            // thread chosen afterwards takes the table's again.
            if hardware_size(h.kind, &h.thread).is_none_or(|size| diameter.as_str() != format!("{} mm", size.hole)) {
                extra.insert("diameter".into(), json!(diameter.to_string()));
                extra.insert("diameter_for".into(), json!(format!("{}:{}", h.kind.name(), h.thread)));
            }
            let (_, mut ins) = start(app, "sheet.hardware")?;
            match points {
                Some(sp) if sp.single => {
                    // A Single hole at a sketch point: picked on its face where the point is now.
                    let id = sp.ids.first().cloned().unwrap_or_default();
                    let at =
                        st.sketch(sp.sketch.0).and_then(|ss| ss.sketch.point_by_ref(&id).map(|p| ss.plane.to_world(p.pos))).unwrap_or(position.0);
                    if let Some(i) = ins.first_mut() {
                        i.multi = false;
                        i.items = vec![face_sel(s, at).unwrap_or(Sel::Face { body: String::new(), index: 0, point: at })];
                    }
                    extra.insert("direction".into(), crate::dialogs::pt_expr(direction));
                    extra.insert("single_point".into(), json!({"point": pt(at), "sketch": sp.sketch.0, "id": id}));
                }
                Some(sp) => {
                    // Points gone from the sketch are left out, so OK drops them.
                    let kept = |id: &&String| st.sketch(sp.sketch.0).is_none_or(|ss| ss.sketch.point_by_ref(id).is_some());
                    if let Some(i) = ins.first_mut() {
                        i.items = sp.ids.iter().filter(kept).map(|id| Sel::SketchPoint { id: format!("{}:{id}", sp.sketch) }).collect();
                    }
                    if sp.flip {
                        extra.insert("flip".into(), json!(true));
                    }
                }
                None => {
                    if let Some(i) = ins.first_mut() {
                        i.multi = false;
                        i.items = vec![face_sel(s, position.0).unwrap_or(Sel::Face { body: String::new(), index: 0, point: position.0 })];
                    }
                    extra.insert("direction".into(), crate::dialogs::pt_expr(direction));
                }
            }
            return Some((Kind::Sheet(k), ins, extra));
        }
        FeatureKind::SheetTab { sketch, profiles, body } => {
            if let Some(b) = body {
                extra.insert("body".into(), json!(b));
            }
            let ps = st.sketch(sketch.0).map(|ss| profile_indices(ss, profiles)).unwrap_or_default();
            let (_, mut ins) = start(app, "sheet.tab")?;
            if let Some(i) = ins.first_mut() {
                i.items = ps.into_iter().map(|index| Sel::Profile { sketch: sketch.0, index }).collect();
            }
            // Profiles stay a profile selection (`All` keeps them all).
            if matches!(profiles, ProfileSel::All) && ins.first().is_some_and(|i| i.items.is_empty()) {
                extra.insert("sketch".into(), json!(sketch.0));
                extra.insert("profiles".into(), json!("all"));
            }
            return Some((Kind::Sheet(Sm::simple_restore(kind)?), ins, extra));
        }
        FeatureKind::SheetPerforate { body, .. } => (Sm::simple_restore(kind)?, body.iter().map(|n| Sel::Body { name: n.to_string() }).collect()),
        FeatureKind::SheetJog { sketch, curve, a, b, fixed, stays, body, .. } => {
            if let Some(bd) = body {
                extra.insert("body".into(), json!(bd));
            }
            let k = Sm::simple_restore(kind)?;
            let (_, mut ins) = start(app, "sheet.jog")?;
            match curve {
                // The curve with its sketch, as Fold restores it: an id alone could name a curve
                // of a later sketch.
                Some(c) => {
                    if let Some(i) = ins.first_mut() {
                        i.items = vec![match sketch {
                            Some(k) => crate::selection::curve_pick(c, k.0, app.session.active_sketch),
                            None => Sel::SketchCurve { id: c.clone(), sketch: None },
                        }];
                    }
                }
                // A jog given by two points keeps them.
                None => {
                    extra.insert("points".into(), json!([pt(a.0), pt(b.0)]));
                }
            }
            // As for a fold: the side the face picked decided is the jog's own, kept.
            if let Some(i) = ins.get_mut(1)
                && stays.is_none()
            {
                i.items = fixed.and_then(|f| face_sel(s, f.0)).into_iter().collect();
            }
            return Some((Kind::Sheet(k), ins, extra));
        }
        FeatureKind::SheetUnfold { body, refold, .. } => {
            (Sm::Unfold { refold: *refold }, body.iter().map(|n| Sel::Body { name: n.to_string() }).collect())
        }
        FeatureKind::SheetConvert { body, face, faces, rule, bends, engrave, direction, keep_body, panel_clearance: _ } => {
            let mut ins = convert_inputs();
            if let Some(i) = ins.first_mut() {
                i.items = vec![Sel::Body { name: body.to_string() }];
            }
            if let Some(i) = ins.get_mut(1) {
                i.items = bends.iter().filter_map(|p| edge_sel(s, p.0)).collect();
            }
            if let Some(i) = ins.get_mut(3) {
                i.items = std::iter::once(face).chain(faces).filter_map(|p| face_sel(s, p.0)).collect();
            }
            if let Some(i) = ins.get_mut(4) {
                i.items = engrave.iter().filter_map(|p| face_sel(s, p.0)).collect();
            }
            let side = MATERIAL_SIDES.iter().position(|(key, _)| key == direction).unwrap_or(0);
            let k = Sm::Convert { rule: rule_index(rule), side, thin: None, keep_body: *keep_body };
            return Some((Kind::Sheet(k), ins, extra));
        }
        FeatureKind::SheetRecognize { body, face, skip, bends, rule, keep_radii } => {
            let mut ins = recognize_inputs();
            if let Some(i) = ins.first_mut() {
                i.items = vec![Sel::Body { name: body.to_string() }];
            }
            if let Some(i) = ins.get_mut(1) {
                i.items = face.iter().filter_map(|p| face_sel(s, p.0)).collect();
            }
            if let Some(i) = ins.get_mut(2) {
                i.items = skip.iter().filter_map(|p| face_sel(s, p.0)).collect();
            }
            if let Some(i) = ins.get_mut(3) {
                i.items = bends.iter().filter_map(|p| edge_sel(s, p.0)).collect();
            }
            let k = Sm::Recognize { rule: rule_index(rule), new_rule: String::new(), keep_radii: *keep_radii, measured: None };
            return Some((Kind::Sheet(k), ins, extra));
        }
        FeatureKind::SheetSurfaceConvert { body, rule, bends, skip, engrave, direction, keep_body, panel_clearance: _ } => {
            let mut ins = convert_inputs();
            if let Some(i) = ins.first_mut() {
                i.items = vec![Sel::Body { name: body.to_string() }];
            }
            if let Some(i) = ins.get_mut(1) {
                i.items = bends.iter().filter_map(|p| edge_sel(s, p.0)).collect();
            }
            if let Some(i) = ins.get_mut(2) {
                i.items = skip.iter().filter_map(|p| face_sel(s, p.0)).collect();
            }
            if let Some(i) = ins.get_mut(4) {
                i.items = engrave.iter().filter_map(|p| face_sel(s, p.0)).collect();
            }
            let side = MATERIAL_SIDES.iter().position(|(key, _)| key == direction).unwrap_or(0);
            let k = Sm::Convert { rule: rule_index(rule), side, thin: None, keep_body: *keep_body };
            return Some((Kind::Sheet(k), ins, extra));
        }
        _ => return None,
    };
    let id = match &k {
        Sm::Flange { .. } => "sheet.flange",
        Sm::Hem { .. } => "sheet.hem",
        Sm::Perforate { .. } => "sheet.perforate",
        Sm::Unfold { refold: false } => "sheet.unfold",
        Sm::Unfold { .. } => "sheet.refold",
        _ => "sheet.convert",
    };
    let (_, mut inputs) = start(app, id)?;
    if let Some(i) = inputs.first_mut() {
        i.items = items;
    }
    // Profiles stay a profile selection (`All` keeps them all).
    if let (FeatureKind::SheetBase { profiles: ProfileSel::All, .. }, Some(i)) = (kind, inputs.first())
        && i.items.is_empty()
    {
        extra.insert("profiles".into(), json!("all"));
    }
    Some((Kind::Sheet(k), inputs, extra))
}

// ---- view ----

/// The direction an edge flange's height grows from its first edge: along the flange at its
/// angle, turned from straight out of the edge toward the sheet's larger neighbouring face's
/// normal (the other way with Flip). A hem's handle runs along the hem instead
/// ([`hem_handle`]).
pub fn arrow(app: &SolveApp, d: &Dialog) -> Option<Vec3> {
    let Kind::Sheet(k) = &d.kind else { return None };
    let (flip, angle) = match k {
        Sm::Flange { ty: 1, flip, angle, .. } => (*flip, angle),
        Sm::Hem { .. } => return hem_handle(app, d).map(|(_, dir)| dir),
        _ => return None,
    };
    let (n, end, _) = edge_frame(app, d)?;
    // The height runs along the flange to its far edge (#26178). The flange leaves the edge
    // straight out of the sheet (along the end face's normal) and turns through its bend angle
    // toward its side of the sheet: a quarter turn stands it square, as the arrow was before.
    // An angle that doesn't read yet keeps that square arrow.
    let turn =
        crate::length_input::eval(&app.session.doc, angle, ValueKind::Angle).ok().filter(|a| a.is_finite()).unwrap_or(std::f64::consts::FRAC_PI_2);
    let side = if flip { -n } else { n };
    Some(side * turn.det_sin() + end * turn.det_cos())
}

/// The sheet at the dialog's first picked edge: the unit normal of the larger neighbouring face
/// (out of the sheet), the unit normal of the other neighbour (the edge's end face, pointing away
/// from the sheet), and the sheet's thickness along the first.
fn edge_frame(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Vec3, f64)> {
    let Sel::Edge { body, index, point } = d.inputs.first()?.items.first()? else { return None };
    let st = crate::open_meshing::session_world(&app.session);
    let m = st.body(body)?.mesh();
    let faces = m.edge_faces.get(*index)?;
    let area = |f: u32| -> f64 {
        m.triangles
            .iter()
            .zip(&m.tri_face)
            .filter(|(_, tf)| **tf == f)
            .filter_map(|(t, _)| m.tri(t))
            .map(|[a, b, c]| (b - a).cross(c - a).len() * 0.5)
            .sum()
    };
    let normal = |f: u32| -> Option<Vec3> {
        m.triangles
            .iter()
            .zip(&m.tri_face)
            .filter(|(_, tf)| **tf == f)
            .filter_map(|(t, _)| m.tri(t))
            .min_by(|a, b| ((a[0] + a[1] + a[2]) / 3.0).dist(*point).total_cmp(&((b[0] + b[1] + b[2]) / 3.0).dist(*point)))
            .and_then(|[a, b, c]| (b - a).cross(c - a).normalized())
    };
    let f = faces.iter().copied().max_by(|a, b| area(*a).total_cmp(&area(*b)))?;
    let g = faces.iter().copied().find(|g| *g != f)?;
    let (n, end) = (normal(f)?, normal(g)?);
    // The end face spans the sheet's thickness along the normal.
    let heights = m.triangles.iter().zip(&m.tri_face).filter(|(_, tf)| **tf == g).filter_map(|(t, _)| m.tri(t)).flatten().map(|v| v.dot(n));
    let (lo, hi) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(h), hi.max(h)));
    let thickness = hi - lo;
    (thickness.is_finite() && thickness > 0.0).then_some((n, end, thickness))
}

/// Where a hem's handle starts and where it points (#5828). Its Length is measured from the outer
/// face of the fold to the hem's tip, so the handle starts on the centre line of the hem layer at
/// that face and runs along the hem toward the tip: square to the picked edge, back over the sheet.
/// The layer lies on the far side of the sheet from the larger face unless flipped. The Gap is
/// taken from the dialog when it holds a number; otherwise the layer sits flat against the sheet.
pub fn hem_handle(app: &SolveApp, d: &Dialog) -> Option<(Vec3, Vec3)> {
    let Kind::Sheet(Sm::Hem { gap, flip, .. }) = &d.kind else { return None };
    let Sel::Edge { point, .. } = d.inputs.first()?.items.first()? else { return None };
    let (n, end, thickness) = edge_frame(app, d)?;
    let gap = app.session.doc.eval(gap, ValueKind::Length).ok().filter(|g| g.is_finite() && *g >= 0.0).unwrap_or(0.0);
    // The hem's side of the sheet, as a unit vector along the larger face's normal, and the
    // distance of the layer's centre line from the face the edge lies on.
    let (side, depth) = if *flip { (n, gap + thickness / 2.0) } else { (-n, thickness + gap + thickness / 2.0) };
    let start = *point + end * (thickness + gap) + side * depth;
    Some((start, -end))
}

/// The face of a sheet a jog's line lies on.
#[derive(Clone, Copy)]
struct JogFace {
    /// Its unit normal, out of the sheet.
    normal: Vec3,
    /// The sheet's top, which a jog steps up from unless it is flipped, and not its other face.
    top: bool,
    /// How thick the sheet is.
    thickness: f64,
}

/// What a [`JogFace`] was looked up for: the model, the body picked if any, and the point.
type JogFaceKey = (std::sync::Weak<ModelState>, Option<String>, Vec3);

thread_local! {
    static JOG_FACE: std::cell::RefCell<Option<(JogFaceKey, Option<JogFace>)>> = const { std::cell::RefCell::new(None) };
}

/// The sheet metal face `at` lies on, of `body` where one is picked. Kept until the model, the
/// body or the point changes, as it is asked for several times in every frame.
fn sheet_face_at(app: &SolveApp, body: Option<&str>, at: Vec3) -> Option<JogFace> {
    let world = crate::open_meshing::session_world(&app.session);
    let model = std::sync::Arc::downgrade(&world);
    JOG_FACE.with(|slot| {
        if let Some(((known, picked, point), face)) = slot.borrow().as_ref()
            && std::sync::Weak::ptr_eq(known, &model)
            && picked.as_deref() == body
            && *point == at
        {
            return *face;
        }
        let state = app.session.model.state();
        let face = world.bodies.iter().filter(|b| body.is_none_or(|name| b.name == name)).find_map(|b| {
            let name = b.source_name.as_deref().unwrap_or(&b.name);
            let sheet = state.surface_sheets.iter().find(|sheet| sheet.body == name)?;
            let thickness = sheet.sheet.thickness;
            let (index, normal) = (0..b.body.face_count()).find_map(|i| Some((i, b.body.face_normal_at(i, at).ok().flatten()?)))?;
            // The sheet is where its component has it: the same face there says which side it is.
            let there = state.body(name)?.body.planar_face(index)?;
            let top = sheet.is_top_face(there.origin, there.normal())?;
            (thickness.is_finite() && thickness > 0.0).then_some(JogFace { normal, top, thickness })
        });
        *slot.borrow_mut() = Some(((model, body.map(str::to_string), at), face));
        face
    })
}

/// Where a jog's handle starts and where it points (#41265), with `at` the middle of the jog line:
/// square to the sheet, to the side the jog steps to, up from the sheet's top or, flipped, the
/// other way, whichever face the line lies on. It starts on the face of the side that stays from
/// which the Offset is measured, so the handle's tip lies on the face it is measured to.
pub fn jog_handle(app: &SolveApp, d: &Dialog, at: Vec3) -> Option<(Vec3, Vec3)> {
    let Kind::Sheet(Sm::Jog { measure, flip, .. }) = &d.kind else { return None };
    // The Stationary Side says which sheet, where several have a face there.
    let picked = match items(&d.inputs, 1).first() {
        Some(Sel::Face { body, .. }) if !body.is_empty() => Some(body.as_str()),
        _ => None,
    };
    let JogFace { normal, top, thickness } = sheet_face_at(app, picked, at)?;
    let dir = if top == *flip { -normal } else { normal };
    // Whether the line's face is the one the jog steps away from the sheet on. Outside is measured
    // from the sheet's face behind that one, Inside from that one, and Faces from the line's own.
    let ahead = top != *flip;
    let start = match JOG_MEASURES.get(*measure) {
        Some(&"inside") if !ahead => at + dir * thickness,
        Some(&"inside" | &"faces") => at,
        _ if ahead => at - dir * thickness,
        _ => at,
    };
    Some((start, dir))
}

/// Bend line colours: up and down (theme tokens, legible on either theme and in every colour
/// vision mode).
fn bend_colors() -> (Color32, Color32) {
    let t = solidcraft_theme::Tokens::get();
    (t.bend_up, t.bend_down)
}

/// The flat pattern view: outline, cut-outs, perforations, bend lines (up and down in their
/// colours) and rolls' lines, fitted over the viewport. True when the dialog is a flat pattern.
pub fn overlay(app: &mut SolveApp, painter: &egui::Painter, rect: Rect, d: &Dialog) -> bool {
    let Kind::Sheet(Sm::FlatPattern { data, .. }) = &d.kind else { return false };
    let t = Tokens::get();
    let (up_col, down_col) = bend_colors();
    painter.rect_filled(rect, 0.0, t.panel);
    let Some(Ok(v)) = data else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "no sheet metal body",
            FontId::proportional(solidcraft_theme::Tokens::get().font_heading),
            t.text_dim,
        );
        return true;
    };
    let read = |p: &Value| -> Option<(f64, f64)> { Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?)) };
    let loops: Vec<Vec<(f64, f64)>> =
        v["outline"].as_array().into_iter().flatten().map(|l| l.as_array().into_iter().flatten().filter_map(read).collect()).collect();
    let holes: Vec<Vec<(f64, f64)>> =
        v["cutouts"].as_array().into_iter().flatten().map(|l| l.as_array().into_iter().flatten().filter_map(read).collect()).collect();
    let mut lo = (f64::INFINITY, f64::INFINITY);
    let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in loops.iter().flatten() {
        lo = (lo.0.min(p.0), lo.1.min(p.1));
        hi = (hi.0.max(p.0), hi.1.max(p.1));
    }
    if !(lo.0.is_finite() && hi.0 > lo.0 && hi.1 > lo.1) {
        return true;
    }
    // Fit all retained islands to the exposed viewport. The command panel can grow
    // to its width limit, so its actual edge, rather than a fixed reserve, bounds the view.
    let panel_left = painter
        .ctx()
        .memory(|m| m.area_rect(egui::Id::unique(("sc_dialog", "FLAT PATTERN"))))
        .map(|panel| panel.left())
        .unwrap_or(rect.right() - crate::frame::DIALOG_MAX_W);
    let content = crate::shell::content_rect(app, rect);
    let area = Rect::from_min_max(content.min + vec2(40.0, 60.0), pos2(panel_left.min(content.right()) - 20.0, content.bottom() - 60.0));
    if area.width() <= 0.0 || area.height() <= 0.0 {
        return true;
    }
    if !app.flat_view.fitted {
        app.flat_view.fit(rect, area, lo, hi);
    }
    let cam = app.flat_view.cam;
    let scale = f64::from(rect.height()) / (2.0 * cam.half_height());
    let ox = f64::from(rect.center().x) - cam.target.x * scale;
    let oy = f64::from(rect.center().y) + cam.target.y * scale;
    let to = |p: (f64, f64)| -> Pos2 { pos2((ox + p.0 * scale) as f32, (oy - p.1 * scale) as f32) };
    for l in &loops {
        let pts: Vec<Pos2> = l.iter().map(|p| to(*p)).collect();
        if pts.len() >= 3 {
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.8, t.text)));
        }
    }
    for h in &holes {
        let pts: Vec<Pos2> = h.iter().map(|p| to(*p)).collect();
        if pts.len() >= 2 {
            painter.add(egui::Shape::closed_line(pts, Stroke::new(1.4, t.text)));
        }
    }
    // A cut of no width (a tear bend relief, or where a split edge's stretches part) is cut
    // along beside the outline: drawn as the outline is.
    for slit in v["slits"].as_array().into_iter().flatten() {
        if let (Some(a), Some(b)) = (read(&slit[0]), read(&slit[1])) {
            painter.line_segment([to(a), to(b)], Stroke::new(1.8, t.text));
        }
    }
    if let Some(body) = v["body"].as_str() {
        app.flat_view.cache_perforations(&app.session, body);
        let clip = rect.intersect(painter.clip_rect());
        let pixels_per_point = painter.ctx().pixels_per_point();
        for &(centre, radius) in &app.flat_view.perforations {
            let radius = (radius * scale) as f32;
            // Egui uses logical points; reject holes smaller than one physical pixel.
            if !radius.is_finite() || radius * 2.0 * pixels_per_point < 1.0 {
                continue;
            }
            let centre = to((centre.x, centre.y));
            if centre.x.is_finite() && centre.y.is_finite() && clip.intersects(Rect::from_center_size(centre, vec2(radius * 2.0, radius * 2.0))) {
                painter.circle_stroke(centre, radius, Stroke::new(1.4, t.text));
            }
        }
    }
    // A pocket retains material below (or above) the cut. Dashed contours and a depth
    // annotation distinguish it from the solid through-cut boundaries.
    let pockets: Vec<&Value> = v["pockets"].as_array().into_iter().flatten().collect();
    let mut pocket_annotations: Vec<(Pos2, Vec<String>)> = Vec::new();
    for pocket in &pockets {
        let outer: Vec<(f64, f64)> = pocket["outline"].as_array().into_iter().flatten().filter_map(read).collect();
        for contour in std::iter::once(&pocket["outline"]).chain(pocket["cutouts"].as_array().into_iter().flatten()) {
            let mut pts: Vec<Pos2> = contour.as_array().into_iter().flatten().filter_map(read).map(to).collect();
            if pts.len() >= 3 {
                pts.push(pts[0]);
                painter.extend(egui::Shape::dashed_line(&pts, Stroke::new(1.6, t.accent), 3.0, 3.0));
            }
        }
        if !outer.is_empty() {
            let bounds = outer.iter().map(|p| to(*p)).fold(Rect::NOTHING, |r, p| r.union(Rect::from_min_max(p, p)));
            let anchor = bounds.center_top() - vec2(0.0, 6.0);
            if let Some(label) = pocket_label(app, pocket) {
                if let Some((_, labels)) = pocket_annotations.iter_mut().find(|(at, _)| at.distance(anchor) < 1.0) {
                    if !labels.contains(&label) {
                        labels.push(label);
                    }
                } else {
                    pocket_annotations.push((anchor, vec![label]));
                }
            }
        }
    }
    for (anchor, labels) in pocket_annotations {
        painter.text(anchor, Align2::CENTER_BOTTOM, labels.join("\n"), FontId::proportional(solidcraft_theme::Tokens::get().font_body), t.accent);
    }
    for b in v["bends"].as_array().into_iter().flatten() {
        let (Some(a), Some(e)) = (read(&b["start"]), read(&b["end"])) else { continue };
        let col = if b["direction"] == "up" { up_col } else { down_col };
        painter.extend(egui::Shape::dashed_line(&[to(a), to(e)], Stroke::new(1.6, col), 8.0, 5.0));
    }
    // A roll's lines (#6748): where it starts and ends along its rulings, dotted, and halfway
    // between, dashed.
    let rolls: Vec<&serde_json::Value> = v["roll_lines"].as_array().into_iter().flatten().collect();
    for l in &rolls {
        let (Some(a), Some(e)) = (read(&l["start"]), read(&l["end"])) else { continue };
        let (dash, gap) = if l["line"] == "middle" { (8.0, 5.0) } else { (2.0, 3.0) };
        painter.extend(egui::Shape::dashed_line(&[to(a), to(e)], Stroke::new(1.6, t.text), dash, gap));
    }
    // Legend.
    let mut y = rect.top() + 14.0;
    painter.text(
        pos2(rect.left() + 14.0, y),
        Align2::LEFT_TOP,
        "FLAT PATTERN",
        FontId::proportional(solidcraft_theme::Tokens::get().font_button),
        t.text,
    );
    for (label, col) in [("Bend up", up_col), ("Bend down", down_col)] {
        y += 20.0;
        painter.line_segment([pos2(rect.left() + 14.0, y + 7.0), pos2(rect.left() + 38.0, y + 7.0)], Stroke::new(2.0, col));
        // Each label is centred on its sample line, whatever the font's line gap.
        painter.text(
            pos2(rect.left() + 44.0, y + 7.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(solidcraft_theme::Tokens::get().font_body),
            t.text_dim,
        );
    }
    if !rolls.is_empty() {
        y += 20.0;
        painter.extend(egui::Shape::dashed_line(
            &[pos2(rect.left() + 14.0, y + 7.0), pos2(rect.left() + 38.0, y + 7.0)],
            Stroke::new(1.6, t.text),
            2.0,
            3.0,
        ));
        painter.text(
            pos2(rect.left() + 44.0, y + 7.0),
            Align2::LEFT_CENTER,
            "Roll start and end (middle dashed)",
            FontId::proportional(solidcraft_theme::Tokens::get().font_body),
            t.text_dim,
        );
    }
    if !pockets.is_empty() {
        y += 20.0;
        painter.extend(egui::Shape::dashed_line(
            &[pos2(rect.left() + 14.0, y + 7.0), pos2(rect.left() + 38.0, y + 7.0)],
            Stroke::new(1.6, t.accent),
            3.0,
            3.0,
        ));
        painter.text(
            pos2(rect.left() + 44.0, y + 7.0),
            Align2::LEFT_CENTER,
            "Pocket boundary (material remains)",
            FontId::proportional(solidcraft_theme::Tokens::get().font_body),
            t.text_dim,
        );
    }
    true
}

/// The flat pattern's own 2D view: a top-down orthographic camera over the flat plane (x right,
/// y up, millimetres), so the shared navigation moves it like any other camera. The Design
/// camera is left alone while this has the viewport.
pub struct FlatView {
    pub cam: solidcraft_viewport::Camera,
    /// The camera frames the pattern; cleared by Fit and Home, and whenever the dialog is closed.
    pub fitted: bool,
    /// Flat centres stay out of the command JSON and are reused while navigating.
    perforation_key: Option<(std::sync::Weak<solidcraft_engine::doc::ModelState>, String)>,
    perforations: Vec<(Vec2, f64)>,
}

impl Default for FlatView {
    fn default() -> Self {
        let mut cam = solidcraft_viewport::Camera::default();
        cam.set_view(solidcraft_viewport::StandardView::Top);
        cam.fov = 0.0;
        cam.up = solidcraft_viewport::UpAxis::Z;
        FlatView { cam, fitted: false, perforation_key: None, perforations: Vec::new() }
    }
}

impl FlatView {
    fn cache_perforations(&mut self, session: &solidcraft_engine::Session, body: &str) {
        let state = crate::open_meshing::session_world(session);
        let state_key = std::sync::Arc::downgrade(&state);
        if self.perforation_key.as_ref().is_some_and(|(cached, name)| cached.ptr_eq(&state_key) && name == body) {
            return;
        }
        self.perforation_key = Some((state_key, body.to_owned()));
        self.perforations.clear();
        // Bound overlay storage and drawing work, including designs with many fields.
        const MAX_HOLES: usize = 1_000_000;
        let Some(sk) = state.surface_sheets.iter().find(|sk| sk.body == body).map(|sk| sk.shown()) else { return };
        for field in sk.perforations.iter().filter(|f| f.diameter.is_finite() && f.diameter > 0.0) {
            let remaining = MAX_HOLES.saturating_sub(self.perforations.len());
            self.perforations.extend(sk.perforation_holes(field).into_iter().take(remaining).map(|centre| (centre, field.diameter / 2.0)));
        }
    }

    /// Frame the pattern's bounds `lo..hi` in `area`, the part of `rect` the command panel leaves.
    fn fit(&mut self, rect: Rect, area: Rect, lo: (f64, f64), hi: (f64, f64)) {
        let scale = (f64::from(area.width()) / (hi.0 - lo.0)).min(f64::from(area.height()) / (hi.1 - lo.1));
        self.cam.target.x = (lo.0 + hi.0) * 0.5 - f64::from(area.center().x - rect.center().x) / scale;
        self.cam.target.y = (lo.1 + hi.1) * 0.5 + f64::from(area.center().y - rect.center().y) / scale;
        self.cam.target.z = 0.0;
        self.cam.distance = f64::from(rect.height()) / (2.0 * scale) / 0.4;
        self.fitted = true;
    }
}

/// The Create Flat Pattern dialog is open, so the viewport shows its 2D view.
pub(crate) fn flat_active(app: &SolveApp) -> bool {
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Sheet(Sm::FlatPattern { .. })))
}

/// Camera input for the flat pattern: the shared navigation without orbit, driving the flat view
/// instead of the Design camera. The result reports nothing under the pointer, so the model
/// beneath neither hovers, selects nor navigates.
pub(crate) fn navigate(app: &mut SolveApp, ui: &mut egui::Ui, rect: Rect, resp: &egui::Response) -> crate::navigation::CameraInput {
    use crate::navigation::{NavCaps, handle};
    let design = std::mem::replace(&mut app.cam, app.flat_view.cam);
    let mut input = handle(app, ui, rect, resp, NavCaps { orbit: false, pick: false });
    app.flat_view.cam = std::mem::replace(&mut app.cam, design);
    app.viewport.mouse = None;
    input.inside = false;
    input.hover = None;
    input
}

fn pocket_label(app: &SolveApp, pocket: &Value) -> Option<String> {
    let depth = pocket["depth_mm"].as_f64()?;
    if !depth.is_finite() || depth <= 0.0 {
        return None;
    }
    let side = match pocket["side"].as_str()? {
        "top" => "Top",
        "bottom" => "Bottom",
        "internal" => "Internal",
        _ => return None,
    };
    Some(format!("{side} pocket: {} deep", crate::prefs::show_mm(app, depth, 1)))
}

#[cfg(test)]
#[path = "dialogs_sheet_tests.rs"]
mod tests;
