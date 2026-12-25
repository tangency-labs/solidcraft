//! The Drawing workspace's manual weld symbol tool (#33763, part 2): pick what the weld points at
//! (an edge of a view, or a curved face's outline), click where the elbow sits on the sheet, then
//! fill in the weld fields in the panel.
//!
//! The preview on the sheet uses [`drawing_scene::manual_weld::draw_symbol`] directly so it shows
//! the exact convention derived from the drawing's drafting profile (RFC 0025 §4.6), line weight,
//! units, and paper font layout. Problems show inline in the panel, never in a dialog. Finish runs
//! `drawing.manual_weld.add` or `drawing.manual_weld.edit` as one undo step.

use cad_values::{Seg2, Vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::drawing::gdt::Controls;
use solidcraft_engine::doc::drawing::weld::{AWS_PROFILE, drawn_convention};
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene;
use solidcraft_engine::geom::paper::annotate::{ArrowShape, Leader, Terminator};
use solidcraft_engine::geom::paper::text::TextRun;
use solidcraft_engine::geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_engine::geom::prelude::*;
use solidcraft_feature_weld::symbol_drawing::{Contour, Convention, Kind, Size, Weld, WeldSide};
use solidcraft_kernel::hlr::Source;
use solidcraft_theme::Tokens;

use super::close_panel;
use crate::{
    SolveApp,
    drawing_sheet_page::{Marks, OnScreen, active_sheet},
    ui_kit::{self, Button},
};

/// How finely preview strokes are flattened, on paper.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;
/// Leader line width and filled arrowhead, matching `drawing_scene_manual_weld.rs`.
const LEADER_MM: f64 = 0.25;
const ARROW_MM: f64 = 3.0;
const ARROW_ANGLE: f64 = 20.0 * std::f64::consts::PI / 180.0;

fn is_groove(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::SquareButt
            | Kind::SingleVButt
            | Kind::SingleBevelButt
            | Kind::VBroadRootButt
            | Kind::BevelBroadRootButt
            | Kind::SingleUButt
            | Kind::SingleJButt
            | Kind::FlareVButt
            | Kind::FlareBevelButt
    )
}

/// Elementary weld kinds offered in the manual weld panel.
const KINDS: &[Kind] = &[
    Kind::Fillet,
    Kind::SquareButt,
    Kind::SingleVButt,
    Kind::SingleBevelButt,
    Kind::SingleUButt,
    Kind::SingleJButt,
    Kind::Edge,
    Kind::Plug,
    Kind::Spot,
    Kind::Seam,
    Kind::Stud,
    Kind::Surfacing,
    Kind::BackingRun,
    Kind::BackingStrip,
];

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Fillet => tr!("ui.drawing_manual_weld.kind_fillet"),
        Kind::SquareButt => tr!("ui.drawing_manual_weld.kind_square_butt"),
        Kind::SingleVButt => tr!("ui.drawing_manual_weld.kind_single_v_butt"),
        Kind::SingleBevelButt => tr!("ui.drawing_manual_weld.kind_single_bevel_butt"),
        Kind::VBroadRootButt => "single-V butt (broad root)",
        Kind::BevelBroadRootButt => "single-bevel butt (broad root)",
        Kind::SingleUButt => tr!("ui.drawing_manual_weld.kind_single_u_butt"),
        Kind::SingleJButt => tr!("ui.drawing_manual_weld.kind_single_j_butt"),
        Kind::FlareVButt => "flare-V butt",
        Kind::FlareBevelButt => "flare-bevel butt",
        Kind::Edge => tr!("ui.drawing_manual_weld.kind_edge"),
        Kind::Plug => tr!("ui.drawing_manual_weld.kind_plug"),
        Kind::Spot => tr!("ui.drawing_manual_weld.kind_spot"),
        Kind::ResistanceSpot => "resistance spot",
        Kind::Seam => tr!("ui.drawing_manual_weld.kind_seam"),
        Kind::ResistanceSeam => "resistance seam",
        Kind::Stake => "stake",
        Kind::Stud => tr!("ui.drawing_manual_weld.kind_stud"),
        Kind::Surfacing => tr!("ui.drawing_manual_weld.kind_surfacing"),
        Kind::BackingRun => tr!("ui.drawing_manual_weld.kind_backing_run"),
        Kind::BackingStrip => tr!("ui.drawing_manual_weld.kind_backing_strip"),
    }
}

fn kind_choices(current: Kind) -> Vec<Kind> {
    let mut choices = KINDS.to_vec();
    if !choices.contains(&current) {
        choices.push(current);
    }
    choices
}

/// Contour choices offered in the manual weld panel.
const CONTOURS: &[Option<Contour>] = &[None, Some(Contour::Flush), Some(Contour::Convex), Some(Contour::Concave), Some(Contour::ToesBlended)];

fn contour_label(contour: Option<Contour>) -> &'static str {
    match contour {
        None => tr!("ui.drawing_manual_weld.contour_none"),
        Some(Contour::Flush) => tr!("ui.drawing_manual_weld.contour_flush"),
        Some(Contour::Convex) => tr!("ui.drawing_manual_weld.contour_convex"),
        Some(Contour::Concave) => tr!("ui.drawing_manual_weld.contour_concave"),
        Some(Contour::ToesBlended) => tr!("ui.drawing_manual_weld.contour_toes_blended"),
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Picked {
    view: u64,
    controls: Value,
    /// Where the preview leader ends on paper from the sheet's corner.
    end: Option<Vec2>,
}

/// Snapshot of the fields loaded from an existing annotation, so editing one setting
/// (for example moving the elbow or changing the tail) never drops unexposed fields.
#[derive(Clone, Debug)]
struct LoadedSides {
    arrow: Option<WeldSide>,
    other: Option<WeldSide>,
    kind: Kind,
    size_mm: String,
    size_is_throat: bool,
    length_mm: String,
    contour: Option<Contour>,
}

/// One manual weld symbol being placed or edited.
#[derive(Clone, Debug)]
pub struct Draft {
    editing: Option<u64>,
    /// Sheet that owns `view` / `picked` / `at`. Cleared or rejected when the active sheet changes.
    sheet: Option<u64>,
    view: Option<u64>,
    controls: Option<Controls>,
    picked: Option<Picked>,
    /// Elbow position, in millimetres of paper from the view's centre.
    at: Option<[f64; 2]>,
    repick: bool,
    moving: bool,
    arrow_side: bool,
    other_side: bool,
    kind: Kind,
    size_mm: String,
    size_is_throat: bool,
    length_mm: String,
    contour: Option<Contour>,
    all_around: bool,
    field_weld: bool,
    system_b: bool,
    tail: String,
    loaded: Option<LoadedSides>,
    refused: Option<String>,
}

impl Default for Draft {
    fn default() -> Self {
        Self::new()
    }
}

impl Draft {
    pub(crate) fn new() -> Self {
        Self {
            editing: None,
            sheet: None,
            view: None,
            controls: None,
            picked: None,
            at: None,
            repick: false,
            moving: false,
            arrow_side: true,
            other_side: false,
            kind: Kind::Fillet,
            size_mm: String::new(),
            size_is_throat: false,
            length_mm: String::new(),
            contour: None,
            all_around: false,
            field_weld: false,
            system_b: false,
            tail: String::new(),
            loaded: None,
            refused: None,
        }
    }

    fn picking(&self) -> bool {
        self.repick || (self.editing.is_none() && self.picked.is_none())
    }

    fn placing(&self) -> bool {
        !self.picking() && (self.moving || (self.editing.is_none() && self.at.is_none()))
    }

    fn parse_optional_mm(text: &str) -> Result<Option<f64>, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let value: f64 = trimmed.parse().map_err(|_| tr!("ui.drawing_manual_weld.bad_number").to_owned())?;
        if !value.is_finite() || value <= 0.0 {
            return Err(tr!("ui.drawing_manual_weld.bad_number").to_owned());
        }
        Ok(Some(value))
    }

    fn build_size(&self) -> Result<Option<Size>, String> {
        let Some(mm) = Self::parse_optional_mm(&self.size_mm)? else {
            return Ok(None);
        };
        let size = if self.kind == Kind::Fillet {
            if self.size_is_throat { Size::Throat(mm) } else { Size::Leg(mm) }
        } else if is_groove(self.kind) {
            Size::ButtPenetration(mm)
        } else {
            Size::Nominal(mm)
        };
        Ok(Some(size))
    }

    fn update_size_for(&self, original: Option<Size>) -> Result<Option<Size>, String> {
        let Some(mm) = Self::parse_optional_mm(&self.size_mm)? else {
            return Ok(None);
        };
        let size = if self.kind == Kind::Fillet {
            if self.size_is_throat {
                match original {
                    Some(Size::DeepPenetrationThroat { nominal_mm, .. }) => Size::DeepPenetrationThroat { total_mm: mm, nominal_mm },
                    _ => Size::Throat(mm),
                }
            } else {
                match original {
                    Some(Size::UnequalLegs { second_mm, .. }) => Size::UnequalLegs { first_mm: mm, second_mm },
                    _ => Size::Leg(mm),
                }
            }
        } else if is_groove(self.kind) {
            Size::ButtPenetration(mm)
        } else {
            Size::Nominal(mm)
        };
        Ok(Some(size))
    }

    fn build_side(&self, original: Option<&WeldSide>) -> Result<WeldSide, String> {
        let Some(orig) = original else {
            return Ok(WeldSide {
                kind: self.kind,
                size: self.build_size()?,
                length_mm: Self::parse_optional_mm(&self.length_mm)?,
                intermittent: None,
                contour: self.contour,
                gap_mm: None,
                angle_deg: None,
            });
        };
        let Some(loaded) = self.loaded.as_ref() else {
            return Ok(orig.clone());
        };
        let kind_changed = loaded.kind != self.kind;
        let size_changed = loaded.size_mm != self.size_mm || loaded.size_is_throat != self.size_is_throat;
        let length_changed = loaded.length_mm != self.length_mm;
        let contour_changed = loaded.contour != self.contour;
        if !kind_changed && !size_changed && !length_changed && !contour_changed {
            return Ok(orig.clone());
        }
        let kind = if kind_changed { self.kind } else { orig.kind };
        let size = if kind_changed {
            self.build_size()?
        } else if size_changed && orig.kind == loaded.kind {
            self.update_size_for(orig.size)?
        } else {
            orig.size
        };
        let length_mm = if length_changed { Self::parse_optional_mm(&self.length_mm)? } else { orig.length_mm };
        let contour = if contour_changed { self.contour } else { orig.contour };
        Ok(WeldSide {
            kind,
            size,
            length_mm,
            intermittent: orig.intermittent,
            contour,
            gap_mm: if is_groove(kind) { orig.gap_mm } else { None },
            angle_deg: if is_groove(kind) { orig.angle_deg } else { None },
        })
    }

    /// Builds and validates the [`Weld`] record from the current form fields.
    pub(crate) fn build_weld(&self) -> Result<Weld, String> {
        let orig_arrow = self.loaded.as_ref().and_then(|l| l.arrow.as_ref());
        let orig_other = self.loaded.as_ref().and_then(|l| l.other.as_ref());
        let tail_trimmed = self.tail.trim();
        let weld = Weld {
            arrow_side: self.arrow_side.then(|| self.build_side(orig_arrow)).transpose()?,
            other_side: self.other_side.then(|| self.build_side(orig_other)).transpose()?,
            all_round: self.all_around,
            field: self.field_weld,
            tail: (!tail_trimmed.is_empty()).then(|| tail_trimmed.to_owned()),
        };
        weld.validate().map_err(|e| e.0.to_owned())?;
        Ok(weld)
    }

    fn load_from_weld(&mut self, weld: &Weld) {
        self.arrow_side = weld.arrow_side.is_some();
        self.other_side = weld.other_side.is_some();
        if let Some(side) = weld.arrow_side.as_ref().or(weld.other_side.as_ref()) {
            self.kind = side.kind;
            self.contour = side.contour;
            self.length_mm = side.length_mm.map(|v| v.to_string()).unwrap_or_default();
            match side.size {
                Some(Size::Leg(mm)) => {
                    self.size_mm = mm.to_string();
                    self.size_is_throat = false;
                }
                Some(Size::Throat(mm)) => {
                    self.size_mm = mm.to_string();
                    self.size_is_throat = true;
                }
                Some(Size::ButtPenetration(mm) | Size::Nominal(mm)) => {
                    self.size_mm = mm.to_string();
                    self.size_is_throat = false;
                }
                Some(Size::DeepPenetrationThroat { total_mm, .. }) => {
                    self.size_mm = total_mm.to_string();
                    self.size_is_throat = true;
                }
                Some(Size::UnequalLegs { first_mm, .. }) => {
                    self.size_mm = first_mm.to_string();
                    self.size_is_throat = false;
                }
                None => {
                    self.size_mm.clear();
                    self.size_is_throat = false;
                }
            }
        }
        self.loaded = Some(LoadedSides {
            arrow: weld.arrow_side.clone(),
            other: weld.other_side.clone(),
            kind: self.kind,
            size_mm: self.size_mm.clone(),
            size_is_throat: self.size_is_throat,
            length_mm: self.length_mm.clone(),
            contour: self.contour,
        });
        self.all_around = weld.all_round;
        self.field_weld = weld.field;
        self.tail = weld.tail.clone().unwrap_or_default();
    }

    fn problem(&self) -> Option<String> {
        self.build_weld().err().or_else(|| self.refused.clone())
    }
}

/// Starts the manual weld tool, or reopens it on placed weld annotation `editing`.
pub(super) fn start(app: &mut SolveApp, editing: Option<u64>) {
    let mut draft = Draft::new();
    draft.sheet = active_sheet(app);
    if let Some(id) = editing
        && let Ok(d) = app.session.drawing("drawing.inspect")
        && let Some(annotation) = d.weld_annotation(id)
    {
        draft.editing = Some(id);
        draft.view = Some(annotation.view);
        draft.sheet = d.view(annotation.view).map(|v| v.sheet);
        draft.controls = Some(annotation.controls.clone());
        draft.at = Some(annotation.at);
        draft.system_b = annotation.system_b;
        draft.load_from_weld(&annotation.weld);
        if let Controls::Face { end, .. } = &annotation.controls
            && let Ok(centre) = d.view_centre(annotation.view)
        {
            draft.picked = Some(Picked { view: annotation.view, controls: Value::Null, end: Some(centre + Vec2::new(end[0], end[1])) });
        }
    }
    app.drawing_workspace.weld = Some(draft);
}

/// Whether the tool takes sheet clicks now: to pick a target, or to place the elbow.
pub(crate) fn takes_clicks(app: &SolveApp) -> bool {
    app.drawing_workspace.weld.as_ref().is_some_and(|d| d.picking() || d.placing())
}

fn pick(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64) -> Result<Option<Picked>, String> {
    let Some(hit) = drawing_scene::line_at(&mut app.session, sheet, point, band).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let centre = app.session.drawing("drawing.inspect").ok().and_then(|d| d.view_centre(hit.view).ok()).unwrap_or(Vec2::ZERO);
    let controls = match hit.source {
        Source::Edge { edge, .. } => json!({"edge": {"body": hit.body.body, "index": edge, "path": hit.body.path}}),
        Source::Silhouette { face } => {
            let end = point - centre;
            json!({"face": {"face": {"body": hit.body.body, "index": face, "path": hit.body.path}, "end": [end.x, end.y]}})
        }
    };
    Ok(Some(Picked { view: hit.view, controls, end: Some(point) }))
}

/// Handles clicks and draws the live preview on the sheet.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, sheet: u64, point: Option<Vec2>, band: f64, clicked: bool) {
    let Some(draft) = app.drawing_workspace.weld.as_ref() else { return };
    if draft.sheet.is_some_and(|owner| owner != sheet) {
        if draft.editing.is_none()
            && let Some(draft) = app.drawing_workspace.weld.as_mut()
        {
            draft.sheet = Some(sheet);
            draft.view = None;
            draft.controls = None;
            draft.picked = None;
            draft.at = None;
            draft.repick = false;
            draft.moving = false;
            draft.refused = None;
        }
        return;
    }
    if draft.picking() {
        if clicked && let Some(point) = point {
            let picked = pick(app, sheet, point, band);
            if let Some(draft) = app.drawing_workspace.weld.as_mut() {
                match picked {
                    Ok(Some(picked)) => {
                        if draft.editing.is_some() && draft.view.is_some_and(|saved| saved != picked.view) {
                            draft.refused = Some(tr!("ui.drawing_manual_weld.nothing_there").to_owned());
                        } else {
                            draft.sheet = Some(sheet);
                            draft.view = Some(picked.view);
                            draft.controls = serde_json::from_value(picked.controls.clone()).ok();
                            draft.picked = Some(picked);
                            draft.repick = false;
                            draft.refused = None;
                        }
                    }
                    Ok(None) => draft.refused = Some(tr!("ui.drawing_manual_weld.nothing_there").to_owned()),
                    Err(why) => draft.refused = Some(why),
                }
            }
        }
        return;
    }
    let Some(view) = draft.view else { return };
    let Ok(drawing) = app.session.drawing("drawing.inspect") else { return };
    let Ok(view_centre) = drawing.view_centre(view) else { return };
    let placing = draft.placing();
    let local = match (placing, point, draft.at) {
        (true, Some(p), _) => p - view_centre,
        (false, _, Some([x, y])) => Vec2::new(x, y),
        _ => return,
    };
    let elbow = view_centre + local;
    if let Ok(weld) = draft.build_weld() {
        let convention = drawn_convention(drawing.drafting_profile(), draft.system_b);
        if let Ok((drawn, measured)) = drawing_scene::manual_weld::draw_symbol(&app.session, drawing, &weld, convention, false) {
            let moved = |p: &Seg2| match *p {
                Seg2::Line { a, b } => Seg2::Line { a: a + elbow, b: b + elbow },
                Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: center + elbow, radius, start, sweep },
                other => other,
            };
            let mut items: Vec<Item> = drawn
                .items
                .iter()
                .map(|item| match item {
                    Item::Stroke { path, closed, width_mm, pattern } => {
                        Item::Stroke { path: path.iter().map(moved).collect(), closed: *closed, width_mm: *width_mm, pattern: pattern.clone() }
                    }
                    Item::Fill { region } => {
                        let mut region = region.clone();
                        region.outer.segs = region.outer.segs.iter().map(moved).collect();
                        Item::Fill { region }
                    }
                    other => other.clone(),
                })
                .collect();
            let mut used_fonts = Vec::new();
            for text in &drawn.text {
                if let Some((runs, fonts, _)) = measured.get(&(text.text.clone(), text.height_mm.to_bits())) {
                    let shift = elbow + text.baseline;
                    for run in runs {
                        items.push(Item::Text(TextRun { origin: run.origin + shift, ..run.clone() }));
                    }
                    used_fonts.extend(fonts.iter().cloned());
                }
            }
            let leader_end = match draft.controls.as_ref() {
                Some(controls) => drawing_scene::manual_weld::leader_end(&app.session, drawing, view, controls, local).map(|e| view_centre + e),
                None => draft.picked.as_ref().and_then(|p| p.end),
            };
            if let Some(end) = leader_end
                && elbow.dist(end) > ARROW_MM
            {
                let terminator = Terminator::Arrow { shape: ArrowShape::Filled, length_mm: ARROW_MM, angle: ARROW_ANGLE };
                if let Ok(leader) = (Leader { points: vec![end, elbow], landing_mm: None, terminator, width_mm: LEADER_MM }).items() {
                    items.extend(leader);
                }
            }
            let group = Group { object: 0, kind: ObjectKind::WeldAnnotation, items };
            let mut scene = Scene { size_mm: Vec2::new(5000.0, 5000.0), groups: vec![group], fonts: Vec::new(), clips: Vec::new() };
            scene.add_fonts(used_fonts);
            at.paint_preview(painter, &Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM), Vec2::ZERO, Tokens::get().accent);
        }
    }
    if placing
        && clicked
        && let Some(draft) = app.drawing_workspace.weld.as_mut()
    {
        draft.at = Some([local.x, local.y]);
        draft.moving = false;
    }
}

enum FooterAction {
    Cancel,
    Finish,
    Apply,
    Ok,
}

fn footer(ui: &mut egui::Ui, editing: bool, ready: bool) -> Option<FooterAction> {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut out = None;
            if editing {
                if ui.add_enabled_ui(ready, |ui| ui_kit::button(ui, tr!("ui.heading_ok"), Button::Primary)).inner.clicked() {
                    out = Some(FooterAction::Ok);
                }
                if ui.add_enabled_ui(ready, |ui| ui_kit::button(ui, tr!("ui.apply"), Button::Normal)).inner.clicked() {
                    out = Some(FooterAction::Apply);
                }
            } else if ui.add_enabled_ui(ready, |ui| ui_kit::button(ui, tr!("ui.drawing_panel.finish"), Button::Primary)).inner.clicked() {
                out = Some(FooterAction::Finish);
            }
            if ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked() {
                out = Some(FooterAction::Cancel);
            }
            out
        })
        .inner
    })
    .inner
}

fn commit(app: &mut SolveApp) -> bool {
    let Some(draft) = app.drawing_workspace.weld.as_ref() else { return false };
    if let Some(owner) = draft.sheet
        && active_sheet(app) != Some(owner)
    {
        return false;
    }
    let (Some(view), Some(at)) = (draft.view, draft.at) else { return false };
    let weld = match draft.build_weld() {
        Ok(weld) => weld,
        Err(why) => {
            if let Some(d) = app.drawing_workspace.weld.as_mut() {
                d.refused = Some(why);
            }
            return false;
        }
    };
    let weld_json = match serde_json::to_value(&weld) {
        Ok(v) => v,
        Err(e) => {
            if let Some(d) = app.drawing_workspace.weld.as_mut() {
                d.refused = Some(e.to_string());
            }
            return false;
        }
    };
    let controls = draft.picked.as_ref().filter(|p| !p.controls.is_null()).map(|p| p.controls.clone());
    let (command, params) = match draft.editing {
        Some(id) => {
            let mut set = json!({"at": at, "weld": weld_json, "system_b": draft.system_b});
            if let Some(controls) = controls {
                set["controls"] = controls;
            }
            ("drawing.manual_weld.edit", json!({"weld": ids::encode(id), "set": set}))
        }
        None => {
            let Some(controls) = controls else { return false };
            (
                "drawing.manual_weld.add",
                json!({
                    "view": ids::encode(view),
                    "controls": controls,
                    "at": at,
                    "weld": weld_json,
                    "system_b": draft.system_b,
                }),
            )
        }
    };
    match app.run(command, params) {
        Ok(_) => true,
        Err(error) => {
            let prefix = format!("invalid parameters for `{command}`: ");
            let why = crate::i18n::tr_diagnostic(error.strip_prefix(&prefix).unwrap_or(&error));
            if let Some(d) = app.drawing_workspace.weld.as_mut() {
                d.refused = Some(why);
            }
            false
        }
    }
}

fn convention_label(convention: Convention) -> &'static str {
    match convention {
        Convention::Iso2553_2019A { .. } => tr!("ui.drawing_manual_weld.drawn_iso_a"),
        Convention::Iso2553_2019B => tr!("ui.drawing_manual_weld.drawn_iso_b"),
        Convention::AwsA2_4_2020 => tr!("ui.drawing_manual_weld.drawn_aws"),
    }
}

/// The manual weld symbol tool's panel.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let (is_aws, active_profile) =
        app.session.drawing("drawing.inspect").ok().map(|d| (d.drafting_profile().id == AWS_PROFILE, d.drafting_profile().clone())).unzip();
    let is_aws = is_aws.unwrap_or(false);
    let Some(mut draft) = app.drawing_workspace.weld.take() else { return };
    let mut action = None;
    let space = Tokens::get().space_8;
    super::inset(ui, |ui| {
        let step = if draft.picking() {
            tr!("ui.drawing_manual_weld.pick")
        } else if draft.placing() {
            tr!("ui.drawing_manual_weld.place")
        } else {
            tr!("ui.drawing_manual_weld.edit_hint")
        };
        ui_kit::text(ui, step, ui_kit::Text::Note("drawing_manual_weld_step"));
        if !draft.picking() {
            ui.horizontal(|ui| {
                if ui_kit::button(ui, tr!("ui.drawing_manual_weld.pick_again"), Button::Small).clicked() {
                    draft.repick = true;
                }
                if !draft.placing() && ui_kit::button(ui, tr!("ui.drawing_manual_weld.move"), Button::Small).clicked() {
                    draft.moving = true;
                }
            });
        }
        ui.add_space(space);
        ui.separator();
        ui_kit::section_heading(ui, tr!("ui.drawing_manual_weld.section_weld"));
        let before =
            (draft.arrow_side, draft.other_side, draft.kind, draft.size_is_throat, draft.contour, draft.all_around, draft.field_weld, draft.system_b);
        ui_kit::row(ui, tr!("ui.drawing_manual_weld.side"), |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut draft.arrow_side, tr!("ui.drawing_manual_weld.arrow_side"));
                ui.checkbox(&mut draft.other_side, tr!("ui.drawing_manual_weld.other_side"));
            });
        });
        let choices = kind_choices(draft.kind);
        let kind_index = choices.iter().position(|k| *k == draft.kind).unwrap_or(0);
        let kind_labels: Vec<&'static str> = choices.iter().map(|k| kind_label(*k)).collect();
        let mut chosen_kind = kind_index;
        ui_kit::choice_row(ui, tr!("ui.drawing_manual_weld.kind"), "drawing_manual_weld_kind", &mut chosen_kind, &kind_labels);
        if chosen_kind != kind_index
            && let Some(kind) = choices.get(chosen_kind)
        {
            draft.kind = *kind;
        }
        let size_before = draft.size_mm.clone();
        ui_kit::text_row(ui, tr!("ui.drawing_manual_weld.size"), &mut draft.size_mm, tr!("ui.drawing_manual_weld.optional_hint"));
        if draft.kind == Kind::Fillet {
            let mut meaning = usize::from(draft.size_is_throat);
            let meaning_labels = [tr!("ui.drawing_manual_weld.size_leg"), tr!("ui.drawing_manual_weld.size_throat")];
            ui_kit::choice_row(ui, tr!("ui.drawing_manual_weld.size_meaning"), "drawing_manual_weld_size_meaning", &mut meaning, &meaning_labels);
            draft.size_is_throat = meaning == 1;
        }
        let length_before = draft.length_mm.clone();
        ui_kit::text_row(ui, tr!("ui.drawing_manual_weld.length"), &mut draft.length_mm, tr!("ui.drawing_manual_weld.optional_hint"));
        let contour_index = CONTOURS.iter().position(|c| *c == draft.contour).unwrap_or(0);
        let contour_labels: Vec<&'static str> = CONTOURS.iter().map(|c| contour_label(*c)).collect();
        let mut chosen_contour = contour_index;
        ui_kit::choice_row(ui, tr!("ui.drawing_manual_weld.contour"), "drawing_manual_weld_contour", &mut chosen_contour, &contour_labels);
        if let Some(contour) = CONTOURS.get(chosen_contour) {
            draft.contour = *contour;
        }
        ui.add_space(space);
        ui_kit::section_heading(ui, tr!("ui.drawing_manual_weld.section_marks"));
        ui.horizontal(|ui| {
            ui.checkbox(&mut draft.all_around, tr!("ui.drawing_manual_weld.all_around"));
            ui.checkbox(&mut draft.field_weld, tr!("ui.drawing_manual_weld.field_weld"));
        });
        let tail_before = draft.tail.clone();
        ui_kit::text_row(ui, tr!("ui.drawing_manual_weld.tail"), &mut draft.tail, tr!("ui.drawing_manual_weld.tail_hint"));
        ui.add_space(space);
        ui_kit::section_heading(ui, tr!("ui.drawing_manual_weld.section_standard"));
        if let Some(profile) = &active_profile {
            let convention = drawn_convention(profile, draft.system_b);
            ui_kit::row(ui, tr!("ui.drawing_manual_weld.drawn_as"), |ui| {
                ui_kit::text(ui, convention_label(convention), ui_kit::Text::Note("drawing_manual_weld_convention"));
            });
        }
        ui.checkbox(&mut draft.system_b, tr!("ui.drawing_manual_weld.system_b"));
        if is_aws && draft.system_b {
            ui_kit::text(ui, tr!("ui.drawing_manual_weld.system_b_aws_note"), ui_kit::Text::Note("drawing_manual_weld_aws_note"));
        }
        let after =
            (draft.arrow_side, draft.other_side, draft.kind, draft.size_is_throat, draft.contour, draft.all_around, draft.field_weld, draft.system_b);
        if after != before || draft.size_mm != size_before || draft.length_mm != length_before || draft.tail != tail_before {
            draft.refused = None;
        }
        if let Some(problem) = draft.problem() {
            ui.add_space(space);
            ui_kit::text(ui, &problem, ui_kit::Text::Note("drawing_manual_weld_problem"));
        }
        let ready = draft.build_weld().is_ok() && !draft.picking() && !draft.placing();
        ui.add_space(space);
        ui.separator();
        action = footer(ui, draft.editing.is_some(), ready);
    });
    app.drawing_workspace.weld = Some(draft);
    match action {
        Some(FooterAction::Cancel) => {
            close_panel(app);
        }
        Some(done @ (FooterAction::Finish | FooterAction::Apply | FooterAction::Ok)) if commit(app) && !matches!(done, FooterAction::Apply) => {
            close_panel(app);
        }
        Some(_) | None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_weld_picks_then_places_then_edits() {
        let mut draft = Draft::new();
        assert!(draft.picking() && !draft.placing());
        draft.picked = Some(Picked { view: 1, controls: json!({}), end: None });
        draft.view = Some(1);
        assert!(!draft.picking() && draft.placing());
        draft.at = Some([10.0, 20.0]);
        assert!(!draft.picking() && !draft.placing());
        draft.repick = true;
        assert!(draft.picking());
    }

    #[test]
    fn draft_builds_valid_fillet_and_roundtrips_through_load() {
        let mut draft = Draft::new();
        draft.size_mm = "5".into();
        draft.size_is_throat = true;
        draft.all_around = true;
        draft.field_weld = true;
        draft.tail = "GMAW".into();
        let weld = draft.build_weld().unwrap();
        assert_eq!(weld.arrow_side.as_ref().unwrap().size, Some(Size::Throat(5.0)));
        assert_eq!(weld.tail.as_deref(), Some("GMAW"));
        let mut reloaded = Draft::new();
        reloaded.load_from_weld(&weld);
        assert_eq!(reloaded.build_weld().unwrap(), weld);
    }

    #[test]
    fn draft_refuses_non_positive_size_and_empty_sides() {
        crate::i18n::install();
        let mut draft = Draft::new();
        assert!(draft.size_mm.is_empty());
        draft.size_mm = "-2".into();
        assert!(draft.build_weld().is_err());
        draft.size_mm = "4".into();
        draft.arrow_side = false;
        draft.other_side = false;
        assert!(draft.build_weld().is_err());
    }

    #[test]
    fn draft_preserves_unexposed_fields_on_edit() {
        let original = Weld {
            arrow_side: Some(WeldSide {
                kind: Kind::Fillet,
                size: Some(Size::UnequalLegs { first_mm: 5.0, second_mm: 8.0 }),
                length_mm: Some(40.0),
                intermittent: None,
                contour: Some(Contour::Flush),
                gap_mm: None,
                angle_deg: None,
            }),
            other_side: Some(WeldSide {
                kind: Kind::SquareButt,
                size: Some(Size::ButtPenetration(3.0)),
                length_mm: None,
                intermittent: None,
                contour: None,
                gap_mm: Some(1.5),
                angle_deg: None,
            }),
            all_round: false,
            field: false,
            tail: Some("GMAW".into()),
        };
        let mut draft = Draft::new();
        draft.load_from_weld(&original);
        // Editing tail or marks keeps both sides and unexposed fields intact.
        draft.tail = "TIG".into();
        draft.all_around = true;
        let updated = draft.build_weld().unwrap();
        assert_eq!(updated.arrow_side, original.arrow_side);
        assert_eq!(updated.other_side, original.other_side);
        assert_eq!(updated.tail.as_deref(), Some("TIG"));
        assert!(updated.all_round);
        // Editing length preserves arrow_side's unexposed size variant AND other_side's distinct definition.
        draft.length_mm = "50".into();
        let updated_len = draft.build_weld().unwrap();
        let arrow = updated_len.arrow_side.unwrap();
        assert_eq!(arrow.size, Some(Size::UnequalLegs { first_mm: 5.0, second_mm: 8.0 }));
        assert_eq!(arrow.length_mm, Some(50.0));
        let other = updated_len.other_side.unwrap();
        assert_eq!(other.kind, Kind::SquareButt);
        assert_eq!(other.size, Some(Size::ButtPenetration(3.0)));
        assert_eq!(other.gap_mm, Some(1.5));
        // Editing the displayed first leg keeps UnequalLegs' unexposed second leg.
        draft.size_mm = "6".into();
        let updated_size = draft.build_weld().unwrap();
        assert_eq!(updated_size.arrow_side.unwrap().size, Some(Size::UnequalLegs { first_mm: 6.0, second_mm: 8.0 }));
        // Editing a deep-penetration throat keeps its unexposed nominal_mm.
        let deep = Weld {
            arrow_side: Some(WeldSide {
                kind: Kind::Fillet,
                size: Some(Size::DeepPenetrationThroat { total_mm: 8.0, nominal_mm: 5.0 }),
                length_mm: None,
                intermittent: None,
                contour: None,
                gap_mm: None,
                angle_deg: None,
            }),
            other_side: None,
            all_round: false,
            field: false,
            tail: None,
        };
        let mut deep_draft = Draft::new();
        deep_draft.load_from_weld(&deep);
        deep_draft.size_mm = "9".into();
        assert_eq!(deep_draft.build_weld().unwrap().arrow_side.unwrap().size, Some(Size::DeepPenetrationThroat { total_mm: 9.0, nominal_mm: 5.0 }));
        // Unlisted saved kinds remain present in the choices and survive tail-only edits.
        for unlisted in [Kind::FlareVButt, Kind::ResistanceSpot, Kind::Stake] {
            let weld = Weld {
                arrow_side: Some(WeldSide {
                    kind: unlisted,
                    size: None,
                    length_mm: None,
                    intermittent: None,
                    contour: None,
                    gap_mm: None,
                    angle_deg: None,
                }),
                other_side: None,
                all_round: false,
                field: false,
                tail: None,
            };
            let mut unlisted_draft = Draft::new();
            unlisted_draft.load_from_weld(&weld);
            assert!(kind_choices(unlisted_draft.kind).contains(&unlisted));
            unlisted_draft.tail = "WPS-2".into();
            assert_eq!(unlisted_draft.build_weld().unwrap().arrow_side.unwrap().kind, unlisted);
        }
        // A groove weld preserves gap_mm and angle_deg across length edits too.
        let groove = Weld {
            arrow_side: Some(WeldSide {
                kind: Kind::SingleVButt,
                size: Some(Size::ButtPenetration(6.0)),
                length_mm: Some(30.0),
                intermittent: None,
                contour: None,
                gap_mm: Some(2.0),
                angle_deg: Some(60.0),
            }),
            other_side: None,
            all_round: false,
            field: false,
            tail: None,
        };
        let mut groove_draft = Draft::new();
        groove_draft.load_from_weld(&groove);
        groove_draft.length_mm = "45".into();
        let updated_groove = groove_draft.build_weld().unwrap().arrow_side.unwrap();
        assert_eq!(updated_groove.length_mm, Some(45.0));
        assert_eq!(updated_groove.gap_mm, Some(2.0));
        assert_eq!(updated_groove.angle_deg, Some(60.0));
    }
}
