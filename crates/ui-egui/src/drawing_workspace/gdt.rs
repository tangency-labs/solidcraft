//! The Drawing workspace's GD&T tools (#26059): Feature Control Frame and Datum Feature, one tool
//! each, in the Annotate tab's GD&T group.
//!
//! A new one is made in three steps, as the owner's spec has it: pick what it controls (a line of a
//! view: an edge, or a curved face's outline; or a size dimension), place it on the sheet, then fill
//! in the panel. The preview on the sheet follows every change; problems show in the panel, never in
//! a dialog. Finish adds it as one command (`drawing.gdt.frame.add` / `drawing.gdt.datum.add`), so it
//! is one undo step. Selecting or double-clicking a placed one opens the same panel on its values,
//! where any field, the pick and the place can change; OK and Apply run `drawing.gdt.frame.edit` /
//! `drawing.gdt.datum.edit`.
//!
//! Every field with options is the kit's searchable combobox ([`ui_kit::search_picker`]): each option
//! with its symbol, drawn with #7362's own geometry, found by its name or a common alias, and greyed
//! with the reason when the pick or the standard refuses it ([`choices`]).
//!
//! The model's own Datum Feature and Feature Control Frame tools (RFC 0025, `model_gdt`) show these
//! same fields ([`fields`]) on a [`Draft`] of their own: one editor for both. Its lengths are typed
//! and shown in the unit of the drawing or the design the frame goes on, and the commands take mm.

use cad_geom::det::DetMath;
use cad_values::{Seg2, Vec2};
use serde_json::{Value, json};
use solidcraft_engine::doc::display_units::{DecimalMarker, unit_scale};
use solidcraft_engine::doc::drawing::dimension::{EdgePick, Reference, Status};
use solidcraft_engine::doc::drawing::gdt::{Controls, axis_takes, choices};
use solidcraft_engine::doc::ids;
use solidcraft_engine::drawing_scene::{self, SheetObject};
use solidcraft_engine::geom::gdt::{self, Characteristic, DatumReference, Feature, MaterialModifier, Standard, Style, Zone, ZoneShape};
use solidcraft_engine::geom::paper::annotate::{ArrowShape, Leader, Terminator};
use solidcraft_engine::geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::hlr::Source;
use solidcraft_theme::Tokens;

use super::close_panel;
use crate::{
    SolveApp,
    drawing_sheet_page::{Marks, OnScreen},
    length_input,
    ui_kit::{self, BackingTooltipExt as _, Button},
};

/// How finely a preview's strokes are flattened, on paper.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;

/// Which of the two tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Frame,
    Datum,
}

/// What the tool picked: the view it is in, the `controls` the commands take, what it is to the
/// grammar (a surface, a diameter dimension or another size dimension), and whether a surface is a rim
/// or the wall of a whole round hole or boss (its axis for position or concentricity, #35507).
#[derive(Clone, Debug, PartialEq)]
struct Picked {
    view: u64,
    controls: Value,
    feature: Feature,
    round: bool,
    /// Where the leader ends, on paper from the sheet's corner: where it was picked. None for a size
    /// dimension, which takes no leader.
    end: Option<Vec2>,
}

/// One frame or datum feature being made or edited.
#[derive(Clone, Debug)]
pub struct Draft {
    pub(crate) kind: Kind,
    /// The placed one being edited.
    editing: Option<u64>,
    /// Its view and what it controls: the record's when editing, until picked again.
    view: Option<u64>,
    picked: Option<Picked>,
    /// What the pick is to the grammar, a rim or wall as the surface it shows: the record's when editing.
    pub(crate) feature: Feature,
    /// Whether the pick is a rim or the wall of a whole round hole or boss, whose axis a frame of
    /// position or concentricity controls ([`Draft::feature_for`]): the record's when editing.
    pub(crate) round: bool,
    /// The characteristic of a frame saved on a rim or wall as the surface it shows, which keeps that
    /// reading: the edit reads the pick again only for a new characteristic (an older position frame
    /// on a rim is picked again to be the axis). None once picked again.
    surface_for: Option<Characteristic>,
    /// Whether the saved axis it reopened with is of a hole or boss no longer whole.
    axis_lost: bool,
    /// Its place, in millimetres of paper from its view's centre.
    at: Option<[f64; 2]>,
    /// The next click on a view picks again / places again.
    repick: bool,
    moving: bool,
    pub(crate) characteristic: Characteristic,
    /// Whether the user chose it in Type, so a pick leaves it.
    pub(crate) type_chosen: bool,
    /// The length unit of its numbers: the drawing's on a sheet, the design's on the model.
    units: &'static str,
    /// The lengths of the frame being edited and those typed in another unit, in mm, each with the text
    /// its field shows for it: one keeps its size to the last digit until its field is typed in.
    saved_tolerance: Option<(String, f64)>,
    saved_projected: Option<(String, f64)>,
    tolerance: String,
    /// Words or a mark beside the tolerance, on a drawing: empty for none.
    tolerance_text: String,
    diameter: bool,
    material: Option<MaterialModifier>,
    projected: String,
    datums: [String; 3],
    /// Each datum compartment's own modifier, kept from the record (the panel doesn't offer one yet).
    datum_materials: [Option<MaterialModifier>; 3],
    pub(crate) letters: String,
    /// The last refusal from the engine, shown in the panel until a field changes.
    pub(crate) refused: Option<String>,
}

impl Draft {
    pub(crate) fn new(kind: Kind) -> Draft {
        Draft {
            kind,
            editing: None,
            view: None,
            picked: None,
            feature: Feature::Surface,
            round: false,
            surface_for: None,
            axis_lost: false,
            at: None,
            repick: false,
            moving: false,
            characteristic: Characteristic::Flatness,
            type_chosen: false,
            units: "mm",
            saved_tolerance: None,
            saved_projected: None,
            tolerance: "0.1".into(),
            tolerance_text: String::new(),
            diameter: false,
            material: None,
            projected: String::new(),
            datums: Default::default(),
            datum_materials: [None; 3],
            letters: String::new(),
            refused: None,
        }
    }

    /// A new one whose lengths are in `units`, starting with a round number of them.
    pub(crate) fn in_units(kind: Kind, units: &str) -> Draft {
        let (_, units) = unit_scale(units);
        Draft { units, tolerance: length_input::starting(units, 0.1), ..Draft::new(kind) }
    }

    /// The drawing or the design is in `units` now: lengths typed or shown in another keep their size.
    pub(crate) fn set_units(&mut self, units: &str) {
        let (_, units) = unit_scale(units);
        if units == self.units {
            return;
        }
        for (text, saved) in [(&mut self.tolerance, &mut self.saved_tolerance), (&mut self.projected, &mut self.saved_projected)] {
            match saved {
                Some((shown, mm)) if *shown == *text => {
                    *text = length_input::number(units, *mm);
                    *shown = text.clone();
                }
                _ => *saved = length_input::converted(self.units, units, text).map(|mm| (text.clone(), mm)),
            }
        }
        self.units = units;
    }

    /// Whether the next click on the sheet picks what it controls.
    fn picking(&self) -> bool {
        self.repick || (self.editing.is_none() && self.picked.is_none())
    }

    /// Whether the next click on the sheet places it.
    fn placing(&self) -> bool {
        !self.picking() && (self.moving || (self.editing.is_none() && self.at.is_none()))
    }

    /// What a frame of `characteristic` controls with the pick: a size dimension's feature of size
    /// ([`Feature::under`] says when that is a diameter's surface); a whole round hole's or boss's axis
    /// for position or concentricity, unless saved as the surface with that characteristic; else the
    /// surface it shows.
    fn feature_for(&self, characteristic: Characteristic) -> Feature {
        let axis = self.round && axis_takes(characteristic) && self.surface_for != Some(characteristic);
        if axis { Feature::DerivedFeatureOfSize } else { self.feature }
    }

    /// Whether it controls (or, a datum, is) a surface rather than a feature of size: a runout frame
    /// on a diameter dimension does.
    fn controls_surface(&self) -> bool {
        let feature = if self.kind == Kind::Frame { self.feature_for(self.characteristic).under(self.characteristic) } else { self.feature };
        feature == Feature::Surface
    }

    /// The fields of a placed frame: its type, zone and datums.
    pub(crate) fn set_frame(&mut self, characteristic: Characteristic, zone: &Zone, datums: &[DatumReference]) {
        self.characteristic = characteristic;
        self.tolerance = match self.units {
            "mm" => drawing_scene::gdt::tolerance_text(zone.value_mm).map(|(t, _)| t).unwrap_or_default(),
            units => length_input::number(units, zone.value_mm),
        };
        self.saved_tolerance = Some((self.tolerance.clone(), zone.value_mm));
        self.diameter = zone.shape != ZoneShape::Width;
        self.material = zone.material;
        self.projected = zone.projected_height_mm.map(|h| length_input::number(self.units, h)).unwrap_or_default();
        self.saved_projected = zone.projected_height_mm.map(|h| (self.projected.clone(), h));
        self.datums = Default::default();
        self.datum_materials = [None; 3];
        for (i, datum) in datums.iter().take(3).enumerate() {
            self.datums[i] = datum.identifier.clone();
            self.datum_materials[i] = datum.material;
        }
    }

    /// What is wrong with the fields as they stand, in `standard`: the fields' own problem first,
    /// then the engine's last refusal.
    pub(crate) fn problem(&self, standard: Standard) -> Option<String> {
        match self.kind {
            Kind::Frame => self.frame(standard).err(),
            Kind::Datum => {
                solidcraft_engine::doc::drawing::gdt::check_letters(&self.letters).err().map(|e| crate::i18n::tr_diagnostic(&e.to_string()))
            }
        }
        .or_else(|| self.refused.clone())
    }

    /// The tolerance and the projected height in mm, none for an empty height.
    fn numbers(&self) -> Result<(f64, Option<f64>), String> {
        let kept = |saved: &Option<(String, f64)>, text: &str| saved.as_ref().filter(|(shown, _)| shown == text).map(|(_, mm)| *mm);
        let value = kept(&self.saved_tolerance, &self.tolerance).or_else(|| length_input::typed(self.units, &self.tolerance));
        let value = value.ok_or_else(|| match self.units {
            "mm" => tr!("ui.drawing_gdt.tolerance_number").to_owned(),
            units => tr!("ui.drawing_gdt.tolerance_length", example = &length_input::example(units, 0.1)),
        })?;
        if self.projected.trim().is_empty() {
            return Ok((value, None));
        }
        let projected = kept(&self.saved_projected, &self.projected).or_else(|| length_input::typed(self.units, &self.projected));
        let projected = projected.ok_or_else(|| match self.units {
            "mm" => tr!("ui.drawing_gdt.projected_number").to_owned(),
            units => tr!("ui.drawing_gdt.projected_length", example = &length_input::example(units, 10.0)),
        })?;
        Ok((value, Some(projected)))
    }

    /// The label of a length's row, which names the unit unless it is mm.
    fn with_unit(&self, label: &str) -> String {
        if self.units == "mm" { label.to_owned() } else { format!("{label} ({})", self.units) }
    }

    /// The frame the fields make, in `standard`: or why they make none yet.
    pub(crate) fn frame(&self, standard: Standard) -> Result<gdt::Frame, String> {
        let (value, projected) = self.numbers()?;
        let datums = self
            .datums
            .iter()
            .zip(self.datum_materials)
            .filter(|(letters, _)| !letters.is_empty())
            .map(|(letters, material)| DatumReference { identifier: letters.clone(), material })
            .collect();
        let shape = if self.diameter { ZoneShape::Diameter } else { ZoneShape::Width };
        let frame = gdt::Frame {
            standard,
            characteristic: self.characteristic,
            feature: self.feature_for(self.characteristic),
            zone: Zone { value_mm: value, shape, material: self.material, projected_height_mm: projected },
            tolerance_text: self.tolerance_text.trim().to_owned(),
            datums,
        };
        frame.validate().map_err(|e| reason(e.0))?;
        Ok(frame)
    }
}

/// Why the rules refuse a choice, in the user's words: #7362's sentence for the common refusals,
/// else its own words through the diagnostics catalogue.
fn reason(why: &str) -> String {
    let key = match why {
        "this characteristic requires a derived feature of size in the supported subset" => "ui.drawing_gdt.why_needs_size",
        "this characteristic controls a surface in the supported subset" => "ui.drawing_gdt.why_needs_surface",
        gdt::RUNOUT_NEEDS_SURFACE => "ui.drawing_gdt.why_runout_needs_surface",
        "concentricity and symmetry are not supported by ASME Y14.5-2018" => "ui.drawing_gdt.why_iso_only",
        "form tolerances have no datum references" => "ui.drawing_gdt.why_form_no_datums",
        "this characteristic requires a datum reference" => "ui.drawing_gdt.why_needs_datum",
        "a diameter zone is not supported for this feature and characteristic" => "ui.drawing_gdt.why_no_diameter",
        "an in-frame projected height is supported only for ASME position" => "ui.drawing_gdt.why_projected",
        "the supported ISO concentricity/coaxiality indication uses a diameter zone" => "ui.drawing_gdt.why_concentricity_diameter",
        gdt::TOLERANCE_TEXT_RULE => "ui.drawing_gdt.why_tolerance_text",
        _ if why.starts_with("a material modifier is supported only") => "ui.drawing_gdt.why_material",
        _ => return crate::i18n::tr_diagnostic(why),
    };
    solidcraft_ui_text::tr_by_id(key).to_owned()
}

fn word(c: Characteristic) -> &'static str {
    match c {
        Characteristic::Straightness => "straightness",
        Characteristic::Flatness => "flatness",
        Characteristic::Roundness => "roundness",
        Characteristic::Cylindricity => "cylindricity",
        Characteristic::LineProfile => "line_profile",
        Characteristic::SurfaceProfile => "surface_profile",
        Characteristic::Parallelism => "parallelism",
        Characteristic::Perpendicularity => "perpendicularity",
        Characteristic::Angularity => "angularity",
        Characteristic::Position => "position",
        Characteristic::Concentricity => "concentricity",
        Characteristic::Symmetry => "symmetry",
        Characteristic::CircularRunout => "circular_runout",
        Characteristic::TotalRunout => "total_runout",
    }
}

/// A characteristic's name in the user's language.
pub(crate) fn name(c: Characteristic) -> &'static str {
    solidcraft_ui_text::tr_by_id(match c {
        Characteristic::Straightness => "ui.drawing_gdt.type.straightness",
        Characteristic::Flatness => "ui.drawing_gdt.type.flatness",
        Characteristic::Roundness => "ui.drawing_gdt.type.roundness",
        Characteristic::Cylindricity => "ui.drawing_gdt.type.cylindricity",
        Characteristic::LineProfile => "ui.drawing_gdt.type.line_profile",
        Characteristic::SurfaceProfile => "ui.drawing_gdt.type.surface_profile",
        Characteristic::Parallelism => "ui.drawing_gdt.type.parallelism",
        Characteristic::Perpendicularity => "ui.drawing_gdt.type.perpendicularity",
        Characteristic::Angularity => "ui.drawing_gdt.type.angularity",
        Characteristic::Position => "ui.drawing_gdt.type.position",
        Characteristic::Concentricity => "ui.drawing_gdt.type.concentricity",
        Characteristic::Symmetry => "ui.drawing_gdt.type.symmetry",
        Characteristic::CircularRunout => "ui.drawing_gdt.type.circular_runout",
        Characteristic::TotalRunout => "ui.drawing_gdt.type.total_runout",
    })
}

/// Common short names a search finds each characteristic by, beside its name.
fn aliases(c: Characteristic) -> &'static [&'static str] {
    match c {
        Characteristic::Straightness => &["str", "line", "straight"],
        Characteristic::Flatness => &["flat", "plane"],
        Characteristic::Roundness => &["round", "circularity", "circ"],
        Characteristic::Cylindricity => &["cyl"],
        Characteristic::LineProfile => &["profile", "prof"],
        Characteristic::SurfaceProfile => &["profile", "prof"],
        Characteristic::Parallelism => &["para", "parallel"],
        Characteristic::Perpendicularity => &["perp", "square", "normal"],
        Characteristic::Angularity => &["ang", "angle"],
        Characteristic::Position => &["pos", "tp", "true position", "location"],
        Characteristic::Concentricity => &["conc", "coaxiality", "coax"],
        Characteristic::Symmetry => &["sym"],
        Characteristic::CircularRunout => &["runout", "cr"],
        Characteristic::TotalRunout => &["runout", "tir", "tr"],
    }
}

fn standard_of(app: &SolveApp) -> Standard {
    app.session.drawing("drawing.inspect").map(|d| d.gdt_standard_in_use()).unwrap_or(Standard::AsmeY14_5_2018)
}

/// The open drawing's length unit, which a frame on its sheet writes its numbers in.
fn units_of(app: &SolveApp) -> String {
    app.session.drawing("drawing.inspect").map(|d| app.session.doc.drawing_units(d).to_owned()).unwrap_or_else(|_| "mm".to_owned())
}

/// The open drawing's decimal mark, which a frame on its sheet writes its numbers with.
fn marker_of(app: &SolveApp) -> DecimalMarker {
    app.session.drawing("drawing.inspect").map_or(DecimalMarker::Point, |d| d.decimal_marker())
}

/// Paints `layout` in `rect`, fitted and centred, in `ink`: #7362's strokes for a picker's symbol.
pub(crate) fn paint_layout(painter: &egui::Painter, rect: egui::Rect, layout: &gdt::Layout, ink: egui::Color32) {
    let size = layout.size_mm;
    if size.x <= 0.0 || size.y <= 0.0 {
        return;
    }
    let scale = (rect.width() as f64 / size.x).min(rect.height() as f64 / size.y);
    let origin = rect.center() - egui::vec2((size.x * scale) as f32 / 2.0, -(size.y * scale) as f32 / 2.0);
    let to = |p: Vec2| egui::pos2(origin.x + (p.x * scale) as f32, origin.y - (p.y * scale) as f32);
    let width = (rect.height() / 14.0).max(1.0);
    let stroke = egui::Stroke::new(width, ink);
    for item in &layout.items {
        match item {
            Item::Stroke { path, .. } => {
                for seg in path {
                    match *seg {
                        Seg2::Line { a, b } => {
                            painter.line_segment([to(a), to(b)], stroke);
                        }
                        Seg2::Arc { center, radius, start, sweep } => {
                            let steps = ((sweep.abs() / std::f64::consts::TAU) * 32.0).ceil().max(4.0) as usize;
                            let points = (0..=steps)
                                .map(|i| {
                                    let a = start + sweep * i as f64 / steps as f64;
                                    to(center + Vec2::new(a.det_cos(), a.det_sin()) * radius)
                                })
                                .collect();
                            painter.add(egui::Shape::line(points, stroke));
                        }
                        _ => {}
                    }
                }
            }
            Item::Fill { region } => {
                let points: Vec<egui::Pos2> = region.outer.segs.iter().map(|s| to(s.start())).collect();
                if points.len() >= 3 {
                    painter.add(egui::Shape::convex_polygon(points, ink, egui::Stroke::NONE));
                }
            }
            _ => {}
        }
    }
}

/// The icon a picker row paints for characteristic `c`.
fn symbol_icon(c: Characteristic) -> impl Fn(&egui::Painter, egui::Rect, egui::Color32) {
    let layout = gdt::symbol(c, Style::default()).ok();
    move |painter, rect, ink| {
        if let Some(layout) = &layout {
            paint_layout(painter, rect, layout, ink);
        }
    }
}

fn sign_icon(c: char, standard: Standard) -> impl Fn(&egui::Painter, egui::Rect, egui::Color32) {
    let layout = gdt::sign(c, standard, Style::default()).ok();
    move |painter, rect, ink| {
        if let Some(layout) = &layout {
            paint_layout(painter, rect, layout, ink);
        }
    }
}

/// Starts the tool, or the editor of placed frame or datum `editing`.
pub(super) fn start(app: &mut SolveApp, kind: Kind, editing: Option<u64>) {
    let mut draft = Draft::in_units(kind, &units_of(app));
    if let Some(id) = editing
        && let Ok(d) = app.session.drawing("drawing.inspect")
    {
        draft.editing = Some(id);
        let controls = match kind {
            Kind::Frame => d.feature_frame(id).map(|f| {
                draft.view = Some(f.view);
                draft.at = Some(f.at);
                draft.set_frame(f.characteristic, &f.zone, &f.datums);
                draft.tolerance_text = f.tolerance_text.clone();
                f.controls.clone()
            }),
            Kind::Datum => d.datum_feature(id).map(|x| {
                draft.view = Some(x.view);
                draft.at = Some(x.at);
                draft.letters = x.letters.clone();
                x.controls.clone()
            }),
        };
        draft.feature = controls.as_ref().map_or(Feature::Surface, |controls| d.controlled_feature(&controls.surface()));
        // A saved axis keeps it, whole or not (the frame's attention says when it isn't). A rim or
        // wall saved as a surface is one for a new characteristic that takes it (the edit reads the
        // pick again then), but not for the one it has: an older position frame on it is picked again.
        // Only a hole or boss that is there but no longer whole: a lost, suppressed or ambiguous
        // reference says so in the frame's attention, as any frame's does.
        draft.axis_lost = matches!(&controls, Some(c @ Controls::Axis(_))
            if c.reference().is_some_and(|r| matches!(app.session.doc.whole_round(&app.session.model, r), Err(Status::Unmeasurable(_)))));
        draft.round = match &controls {
            Some(Controls::Axis(_)) => true,
            Some(c @ (Controls::Edge { .. } | Controls::Face { .. })) if kind == Kind::Frame => {
                draft.surface_for = Some(draft.characteristic);
                c.reference().is_some_and(|r| app.session.doc.whole_round(&app.session.model, r).is_ok())
            }
            _ => false,
        };
    } else if kind == Kind::Datum {
        draft.letters = app.session.drawing("drawing.inspect").ok().and_then(|d| d.next_datum_letter()).unwrap_or_default();
    }
    app.drawing_workspace.gdt = Some(draft);
}

/// Whether the tool takes the sheet's clicks now: to pick, or to place.
pub(crate) fn takes_clicks(app: &SolveApp) -> bool {
    app.drawing_workspace.gdt.as_ref().is_some_and(|d| d.picking() || d.placing())
}

/// What a click at `point` on sheet `sheet` picks: a size dimension under it, else the view line.
fn pick(app: &mut SolveApp, sheet: u64, point: Vec2, band: f64, objects: &[SheetObject]) -> Result<Option<Picked>, String> {
    if let Some(hit) = drawing_scene::hit(objects, point, band).filter(|h| h.kind == ObjectKind::Dimension) {
        let d = app.session.drawing("drawing.inspect").map_err(|e| e.to_string())?;
        let Some(dimension) = d.dimension(hit.object) else { return Ok(None) };
        if !solidcraft_engine::doc::drawing::gdt::is_size(&dimension.kind) {
            return Err(tr!("ui.drawing_gdt.not_size").to_owned());
        }
        let feature = d.controlled_feature(&Controls::Dimension(hit.object));
        return Ok(Some(Picked { view: dimension.view, controls: json!({"dimension": ids::encode(hit.object)}), feature, round: false, end: None }));
    }
    let Some(hit) = drawing_scene::line_at(&mut app.session, sheet, point, band).map_err(|e| e.to_string())? else { return Ok(None) };
    let centre = app.session.drawing("drawing.inspect").ok().and_then(|d| d.view_centre(hit.view).ok()).unwrap_or(Vec2::ZERO);
    let controls = match hit.source {
        Source::Edge { edge, .. } => json!({"edge": {"body": hit.body.body, "index": edge, "path": hit.body.path}}),
        Source::Silhouette { face } => {
            let end = point - centre;
            json!({"face": {"face": {"body": hit.body.body, "index": face, "path": hit.body.path}, "end": [end.x, end.y]}})
        }
    };
    let round = whole_round(app, &hit.source, &hit.body.body, &hit.body.path);
    Ok(Some(Picked { view: hit.view, controls, feature: Feature::Surface, round, end: Some(point) }))
}

/// Whether the line picked is a rim or the wall of a whole round hole or boss, as the frame commands
/// read it ([`solidcraft_engine::doc::Document::whole_round`]).
fn whole_round(app: &SolveApp, source: &Source, body: &str, path: &[u64]) -> bool {
    let (doc, model) = (&app.session.doc, &app.session.model);
    let pick = |index: usize| EdgePick::Index { body: body.to_string(), index };
    match source {
        Source::Edge { edge, .. } => doc.edge_reference(model, &pick(*edge), path).is_ok_and(|e| doc.whole_round(model, Reference::Edge(&e)).is_ok()),
        Source::Silhouette { face } => {
            doc.face_reference(model, &pick(*face), path).is_ok_and(|f| doc.whole_round(model, Reference::Face(&f)).is_ok())
        }
    }
}

/// The tool on the sheet: it picks, then follows the pointer until a click places it, and draws the
/// frame or datum as it stands.
pub(crate) fn on_sheet(
    app: &mut SolveApp,
    painter: &egui::Painter,
    at: OnScreen,
    sheet: u64,
    point: Option<Vec2>,
    band: f64,
    objects: &[SheetObject],
    clicked: bool,
) {
    let Some(draft) = app.drawing_workspace.gdt.as_ref() else { return };
    if draft.picking() {
        if clicked && let Some(point) = point {
            let picked = pick(app, sheet, point, band, objects);
            if let Some(draft) = app.drawing_workspace.gdt.as_mut() {
                match picked {
                    Ok(Some(picked)) => {
                        let fresh = draft.editing.is_none() && draft.picked.is_none();
                        draft.feature = picked.feature;
                        draft.round = picked.round;
                        draft.surface_for = None;
                        draft.axis_lost = false;
                        draft.view = Some(picked.view);
                        // A type the user chose before the pick stays (#41117).
                        if fresh && draft.kind == Kind::Frame && !draft.type_chosen {
                            draft.characteristic =
                                if picked.feature == Feature::Surface { Characteristic::Flatness } else { Characteristic::Position };
                        }
                        draft.picked = Some(picked);
                        draft.repick = false;
                        draft.refused = None;
                    }
                    Ok(None) => draft.refused = Some(tr!("ui.drawing_gdt.nothing_there").to_owned()),
                    Err(why) => draft.refused = Some(why),
                }
            }
        }
        return;
    }
    let standard = standard_of(app);
    let numbers = (units_of(app), marker_of(app));
    let centre = |app: &SolveApp, view: u64| app.session.drawing("drawing.inspect").ok().and_then(|d| d.view_centre(view).ok());
    let Some(view) = draft.view else { return };
    let Some(view_centre) = centre(app, view) else { return };
    let placing = draft.placing();
    let place = match (placing, point, draft.at) {
        (true, Some(p), _) => Some(p - view_centre),
        (false, _, Some([x, y])) => Some(Vec2::new(x, y)),
        _ => None,
    };
    let Some(local) = place else { return };
    // A frame's place is its lower-left corner and the pointer holds its left middle.
    let local = if placing && draft.kind == Kind::Frame { local - Vec2::new(0.0, drawing_scene::gdt::TEXT_HEIGHT_MM) } else { local };
    if let Some(group) = preview(draft, standard, (&numbers.0, numbers.1), view_centre + local) {
        let scene = Scene { size_mm: Vec2::new(5000.0, 5000.0), groups: vec![group], fonts: Vec::new(), clips: Vec::new() };
        at.paint_preview(painter, &Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM), Vec2::ZERO, Tokens::get().accent);
    }
    if placing
        && clicked
        && let Some(draft) = app.drawing_workspace.gdt.as_mut()
    {
        draft.at = Some([local.x, local.y]);
        draft.moving = false;
    }
}

/// The draft as the sheet will draw it, with its corner at `corner` on paper: the frame or datum
/// box, its numbers in `units` with the decimal `marker`, and the leader to the pick while it is a new
/// pick.
fn preview(draft: &Draft, standard: Standard, (units, marker): (&str, DecimalMarker), corner: Vec2) -> Option<Group> {
    let style = Style { text_height_mm: drawing_scene::gdt::TEXT_HEIGHT_MM };
    let layout = match draft.kind {
        Kind::Frame => drawing_scene::gdt::frame_items_in(&draft.frame(standard).ok()?, units, marker).ok()?,
        Kind::Datum => gdt::DatumIdentifier { standard, letters: draft.letters.clone() }.layout(style).ok()?,
    };
    let corner = match draft.kind {
        Kind::Frame => corner,
        Kind::Datum => corner - Vec2::new(layout.size_mm.x / 2.0, 0.0),
    };
    let moved = |p: &Seg2| match *p {
        Seg2::Line { a, b } => Seg2::Line { a: a + corner, b: b + corner },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: center + corner, radius, start, sweep },
        other => other,
    };
    let mut items: Vec<Item> = layout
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
    if let Some(end) = draft.picked.as_ref().and_then(|p| p.end) {
        let (min, max) = (corner, corner + layout.size_mm);
        let start =
            Vec2::new(if end.x < min.x { min.x } else { max.x.min(end.x.max(min.x)) }, if end.y < min.y { min.y } else { (min.y + max.y) / 2.0 });
        if start.dist(end) > 4.5 {
            let terminator = match draft.kind {
                Kind::Frame => Terminator::Arrow { shape: ArrowShape::Filled, length_mm: 3.0, angle: 20f64.to_radians() },
                Kind::Datum => Terminator::Arrow { shape: ArrowShape::Filled, length_mm: 2.5, angle: 90f64.to_radians() },
            };
            items.extend(Leader { points: vec![end, start], landing_mm: None, terminator, width_mm: 0.25 }.items().ok()?);
        }
    }
    let kind = match draft.kind {
        Kind::Frame => ObjectKind::FeatureFrame,
        Kind::Datum => ObjectKind::DatumFeature,
    };
    Some(Group { object: 0, kind, items })
}

/// The tool's panel.
pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let standard = standard_of(app);
    let letters: Vec<String> =
        app.session.drawing("drawing.inspect").map(|d| d.datum_features.iter().map(|x| x.letters.clone()).collect()).unwrap_or_default();
    let Some(mut draft) = app.drawing_workspace.gdt.take() else { return };
    draft.set_units(&units_of(app));
    // A datum being edited: its own letters, and how many frames name them.
    let own = match draft.kind {
        Kind::Datum => draft.editing.and_then(|id| app.session.drawing("drawing.inspect").ok()?.datum_feature(id).map(|d| d.letters.clone())),
        Kind::Frame => None,
    };
    let naming = own.as_ref().map_or(0, |old| app.session.drawing("drawing.inspect").map(|d| d.frames_naming(old).len()).unwrap_or(0));
    let old_zones = app.session.drawing("drawing.inspect").is_ok_and(|d| d.keeps_saved_zones());
    let given = Given { standard, letters: &letters, own, naming, on_model: false, old_zones };
    let mut action = None;
    let mut chosen = None;
    super::inset(ui, |ui| {
        // What it controls, and the step the tool waits for.
        let step = if draft.picking() {
            match draft.kind {
                Kind::Frame => tr!("ui.drawing_gdt.pick_frame"),
                Kind::Datum => tr!("ui.drawing_gdt.pick_datum"),
            }
        } else if draft.placing() {
            tr!("ui.drawing_gdt.place")
        } else if draft.controls_surface() {
            tr!("ui.drawing_gdt.controls_surface")
        } else if draft.feature == Feature::Surface {
            // A rim or wall that isn't controlled as a surface is its hole's or boss's axis.
            if draft.axis_lost { tr!("ui.drawing_gdt.controls_axis_lost") } else { tr!("ui.drawing_gdt.controls_axis") }
        } else {
            tr!("ui.drawing_gdt.controls_size")
        };
        ui_kit::text(ui, step, ui_kit::Text::Note("drawing_gdt_step"));
        if !draft.picking() {
            ui.horizontal(|ui| {
                if ui_kit::button(ui, tr!("ui.drawing_gdt.pick_again"), Button::Small).clicked() {
                    draft.repick = true;
                }
                if !draft.placing() && ui_kit::button(ui, tr!("ui.drawing_gdt.move"), Button::Small).clicked() {
                    draft.moving = true;
                }
            });
        }
        ui.separator();
        chosen = fields(ui, &mut draft, &given);
        let ready = draft.problem(standard).is_none() && !draft.picking() && !draft.placing();
        ui.separator();
        action = footer(ui, draft.editing.is_some(), ready);
    });
    app.drawing_workspace.gdt = Some(draft);
    // ISO or ASME is the drawing's own choice, set at once (as Sheet Settings applies at once).
    if let Some(chosen) = chosen
        && let Err(error) = app.run("drawing.gdt.standard", json!({"standard": chosen}))
    {
        super::say_refused(app, "drawing.gdt.standard", &error);
    }
    match action {
        Some(Footer::Cancel) => {
            close_panel(app);
        }
        Some(done @ (Footer::Finish | Footer::Apply | Footer::Ok)) if commit(app, standard) && done != Footer::Apply => {
            close_panel(app);
        }
        Some(_) | None => {}
    }
}

/// What the fields read from where the frame or datum lives (a drawing, or a component of the
/// model): its standard and the datum letters it has; for a datum being edited, its own letters and
/// how many frames name them.
pub struct Given<'a> {
    pub(crate) standard: Standard,
    pub(crate) letters: &'a [String],
    pub(crate) own: Option<String>,
    pub(crate) naming: usize,
    /// On the model, not on a drawing: the words say so.
    pub(crate) on_model: bool,
    /// A sheet keeps the border it was saved with before the standard's zones: choosing the same
    /// standard again gives it the zones.
    pub(crate) old_zones: bool,
}

/// The fields of a frame (type, tolerance, modifiers, datums) or a datum (its letters), then the
/// standard, then what is wrong, if anything: the one editor the drawing's tools and the model's
/// show. Returns the standard picked (`asme` or `iso`) when that changes something; the caller sets it.
pub(crate) fn fields(ui: &mut egui::Ui, draft: &mut Draft, given: &Given<'_>) -> Option<&'static str> {
    match draft.kind {
        Kind::Frame => frame_fields(ui, draft, given),
        Kind::Datum => datum_fields(ui, draft, given),
    }
    let chosen = standard_field(ui, given.standard, given.old_zones);
    if let Some(problem) = draft.problem(given.standard) {
        ui_kit::text(ui, &problem, ui_kit::Text::Error("drawing_gdt_problem"));
    }
    chosen
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footer {
    Cancel,
    Finish,
    Apply,
    Ok,
}

/// Placing tools end with Finish; editors with Cancel, Apply and OK (D08).
fn footer(ui: &mut egui::Ui, editing: bool, ready: bool) -> Option<Footer> {
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut out = None;
            if editing {
                if ui.add_enabled_ui(ready, |ui| ui_kit::button(ui, tr!("ui.heading_ok"), Button::Primary)).inner.clicked() {
                    out = Some(Footer::Ok);
                }
                if ui.add_enabled_ui(ready, |ui| ui_kit::button(ui, tr!("ui.apply"), Button::Normal)).inner.clicked() {
                    out = Some(Footer::Apply);
                }
            } else if ui.add_enabled_ui(ready, |ui| ui_kit::button(ui, tr!("ui.drawing_panel.finish"), Button::Primary)).inner.clicked() {
                out = Some(Footer::Finish);
            }
            if ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked() {
                out = Some(Footer::Cancel);
            }
            out
        })
        .inner
    })
    .inner
}

fn frame_fields(ui: &mut egui::Ui, draft: &mut Draft, given: &Given<'_>) {
    let (standard, letters) = (given.standard, given.letters);
    // Type: every characteristic, with its symbol, greyed with the reason where the pick or the
    // standard refuses it. A hole's rim or wall is its axis for some types and a surface for the
    // rest, so each is asked of what it would control.
    let icons: Vec<_> = Characteristic::ALL.iter().map(|c| symbol_icon(*c)).collect();
    let reasons: Vec<Option<String>> = Characteristic::ALL
        .iter()
        .map(|c| {
            let open = choices(standard, draft.feature_for(*c), *c);
            open.characteristics.iter().find(|(of, _)| of == c).and_then(|(_, why)| why.as_deref().map(reason))
        })
        .collect();
    let rows: Vec<ui_kit::SearchChoice<'_>> = Characteristic::ALL
        .iter()
        .zip(&icons)
        .zip(&reasons)
        .map(|((c, icon), why)| ui_kit::SearchChoice {
            value: word(*c),
            label: name(*c),
            aliases: aliases(*c),
            icon: Some(icon),
            disabled: why.as_deref(),
            ..Default::default()
        })
        .collect();
    let current_icon = symbol_icon(draft.characteristic);
    let picked = ui_kit::row(ui, tr!("ui.drawing_gdt.type"), |ui| {
        ui_kit::search_picker(
            ui,
            ui_kit::SearchPicker {
                id: "drawing_gdt_type",
                handles: "drawing:gdt:type",
                current: name(draft.characteristic),
                current_value: word(draft.characteristic),
                hint: tr!("ui.drawing_gdt.search_type"),
                choices: &rows,
                heading: Some(tr!("ui.drawing_gdt.types")),
                current_icon: Some(&current_icon),
                ..Default::default()
            },
        )
        .inner
    });
    if let Some(ui_kit::Picked::Listed(value)) = picked
        && let Some(c) = Characteristic::ALL.iter().find(|c| word(**c) == value)
    {
        draft.characteristic = *c;
        draft.type_chosen = true;
        let now = choices(standard, draft.feature_for(*c), *c);
        // What the new type refuses is cleared, so the frame stays one the rules take.
        if now.diameter.is_some() {
            draft.diameter = false;
        }
        if now.diameter.is_none() && c == &Characteristic::Concentricity {
            draft.diameter = true;
        }
        if now.material.is_some() {
            draft.material = None;
        }
        if now.projected.is_some() {
            draft.projected.clear();
        }
        if now.datums.is_some() {
            draft.datums = Default::default();
        }
        draft.refused = None;
    }
    let open = choices(standard, draft.feature_for(draft.characteristic), draft.characteristic);
    // Tolerance, with ⌀ for a diameter zone.
    let start = length_input::starting(draft.units, 0.1);
    ui_kit::row(ui, &draft.with_unit(tr!("ui.drawing_gdt.tolerance")), |ui| {
        ui.horizontal(|ui| {
            let diameter_icon = sign_icon('⌀', standard);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(Tokens::get().control_height, Tokens::get().control_height), egui::Sense::hover());
            if draft.diameter {
                diameter_icon(ui.painter(), rect.shrink(4.0), Tokens::get().form_ink);
            }
            let (entered, typed) = ui_kit::text_field(ui, &mut draft.tolerance, &start);
            if typed {
                draft.saved_tolerance = None;
            }
            if entered {
                draft.refused = None;
            }
        });
    });
    // The lettering is capitals only, so what is typed becomes capitals.
    if !given.on_model
        && ui_kit::row(ui, tr!("ui.drawing_gdt.tolerance_text"), |ui| {
            ui_kit::text_field(ui, &mut draft.tolerance_text, tr!("ui.drawing_gdt.tolerance_text_hint")).1
        })
    {
        draft.tolerance_text.make_ascii_uppercase();
        draft.refused = None;
    }
    let response = ui.add_enabled_ui(open.diameter.is_none(), |ui| ui_kit::checkbox(ui, tr!("ui.drawing_gdt.diameter"), &mut draft.diameter)).inner;
    if let Some(why) = &open.diameter {
        response.backing_on_disabled_hover_text(reason(why));
    }
    // Modifier: none, Ⓜ or Ⓛ, each greyed with why where the rules refuse it.
    let material_why = open.material.as_deref().map(reason);
    let m_icon = sign_icon('Ⓜ', standard);
    let l_icon = sign_icon('Ⓛ', standard);
    let material_rows = [
        ui_kit::SearchChoice { value: "none", label: tr!("ui.drawing_gdt.modifier_none"), ..Default::default() },
        ui_kit::SearchChoice {
            value: "maximum",
            label: tr!("ui.drawing_gdt.modifier_maximum"),
            aliases: &["mmc", "mmr", "m", "maximum material"],
            icon: Some(&m_icon),
            disabled: material_why.as_deref(),
            ..Default::default()
        },
        ui_kit::SearchChoice {
            value: "least",
            label: tr!("ui.drawing_gdt.modifier_least"),
            aliases: &["lmc", "lmr", "l", "least material"],
            icon: Some(&l_icon),
            disabled: material_why.as_deref(),
            ..Default::default()
        },
    ];
    let (current, current_value) = match draft.material {
        None => (tr!("ui.drawing_gdt.modifier_none"), "none"),
        Some(MaterialModifier::Maximum) => (tr!("ui.drawing_gdt.modifier_maximum"), "maximum"),
        Some(MaterialModifier::Least) => (tr!("ui.drawing_gdt.modifier_least"), "least"),
    };
    let current_material_icon: Option<&dyn Fn(&egui::Painter, egui::Rect, egui::Color32)> = match draft.material {
        None => None,
        Some(MaterialModifier::Maximum) => Some(&m_icon),
        Some(MaterialModifier::Least) => Some(&l_icon),
    };
    let picked = ui_kit::row(ui, tr!("ui.drawing_gdt.modifier"), |ui| {
        ui_kit::search_picker(
            ui,
            ui_kit::SearchPicker {
                id: "drawing_gdt_modifier",
                handles: "drawing:gdt:modifier",
                current,
                current_value,
                hint: tr!("ui.drawing_gdt.search_modifier"),
                choices: &material_rows,
                heading: Some(tr!("ui.drawing_gdt.modifiers")),
                current_icon: current_material_icon,
                ..Default::default()
            },
        )
        .inner
    });
    if let Some(ui_kit::Picked::Listed(value)) = picked {
        draft.material = match value.as_str() {
            "maximum" => Some(MaterialModifier::Maximum),
            "least" => Some(MaterialModifier::Least),
            _ => None,
        };
        draft.refused = None;
    }
    // Ⓟ: a projected zone's height, where the rules allow it.
    let label = draft.with_unit(tr!("ui.drawing_gdt.projected"));
    let hint = if draft.units == "mm" { tr!("ui.drawing_gdt.projected_hint") } else { tr!("ui.height") };
    let projected =
        ui.add_enabled_ui(open.projected.is_none(), |ui| ui_kit::row(ui, &label, |ui| ui_kit::text_field(ui, &mut draft.projected, hint).1));
    if projected.inner {
        draft.saved_projected = None;
    }
    if let Some(why) = &open.projected {
        projected.response.backing_on_disabled_hover_text(reason(why));
    }
    // Datums: primary, secondary, tertiary, from the letters on the drawing.
    ui_kit::section_heading(ui, tr!("ui.drawing_gdt.datums"));
    let datums_why = open.datums.as_deref().map(reason);
    if letters.is_empty() && datums_why.is_none() {
        let none = if given.on_model { tr!("ui.model_gdt.no_datums") } else { tr!("ui.drawing_gdt.no_datums") };
        ui_kit::text(ui, none, ui_kit::Text::Note("drawing_gdt_no_datums"));
    }
    for (i, slot) in ["ui.drawing_gdt.primary", "ui.drawing_gdt.secondary", "ui.drawing_gdt.tertiary"].into_iter().enumerate() {
        // A letter already in another compartment is greyed: a datum is named once.
        let taken: Vec<Option<String>> = letters
            .iter()
            .map(|l| draft.datums.iter().enumerate().any(|(j, d)| j != i && d == l).then(|| tr!("ui.drawing_gdt.datum_taken").to_owned()))
            .collect();
        let mut rows = vec![ui_kit::SearchChoice { value: "", label: tr!("ui.drawing_gdt.datum_none"), ..Default::default() }];
        rows.extend(letters.iter().zip(&taken).map(|(l, why)| ui_kit::SearchChoice {
            value: l,
            label: l,
            disabled: datums_why.as_deref().or(why.as_deref()),
            ..Default::default()
        }));
        let current = if draft.datums[i].is_empty() { tr!("ui.drawing_gdt.datum_none") } else { draft.datums[i].as_str() };
        let enabled = datums_why.is_none() && (i == 0 || !draft.datums[i - 1].is_empty());
        let picked = ui_kit::row(ui, solidcraft_ui_text::tr_by_id(slot), |ui| {
            let id = format!("drawing_gdt_datum_{i}");
            let handles = format!("drawing:gdt:datum:{i}");
            ui_kit::search_picker(
                ui,
                ui_kit::SearchPicker {
                    id: &id,
                    handles: &handles,
                    current,
                    current_value: &draft.datums[i],
                    hint: tr!("ui.drawing_gdt.search_datum"),
                    choices: &rows,
                    heading: Some(tr!("ui.drawing_gdt.datum_letters")),
                    enabled,
                    ..Default::default()
                },
            )
            .inner
        });
        if let Some(ui_kit::Picked::Listed(value)) = picked {
            draft.datums[i] = value;
            if draft.datums[i].is_empty() {
                // A gap would move the later ones up a place: they go with it.
                for later in draft.datums.iter_mut().skip(i + 1) {
                    later.clear();
                }
            }
            draft.refused = None;
        }
    }
}

fn datum_fields(ui: &mut egui::Ui, draft: &mut Draft, given: &Given<'_>) {
    // Letters: every free one up to the first two-letter ones, the taken ones greyed.
    let (letters, own) = (given.letters, &given.own);
    let taken_why = if given.on_model { tr!("ui.model_gdt.letter_taken") } else { tr!("ui.drawing_gdt.letter_taken") };
    let all: Vec<String> = {
        let mut taken: Vec<&str> = Vec::new();
        let mut out = Vec::new();
        while out.len() < 26 {
            let Some(next) = solidcraft_engine::doc::drawing::gdt::next_letter(taken.iter().copied()) else { break };
            out.push(next);
            taken = out.iter().map(String::as_str).collect();
        }
        out
    };
    let reasons: Vec<Option<String>> =
        all.iter().map(|l| (letters.contains(l) && own.as_deref() != Some(l.as_str())).then(|| taken_why.to_owned())).collect();
    let rows: Vec<ui_kit::SearchChoice<'_>> = all
        .iter()
        .zip(&reasons)
        .map(|(l, why)| ui_kit::SearchChoice { value: l, label: l, disabled: why.as_deref(), ..Default::default() })
        .collect();
    let picked = ui_kit::row(ui, tr!("ui.drawing_gdt.letter"), |ui| {
        ui_kit::search_picker(
            ui,
            ui_kit::SearchPicker {
                id: "drawing_gdt_letter",
                handles: "drawing:gdt:letter",
                current: &draft.letters,
                current_value: &draft.letters,
                hint: tr!("ui.drawing_gdt.search_letter"),
                choices: &rows,
                custom: true,
                heading: Some(tr!("ui.drawing_gdt.datum_letters")),
                ..Default::default()
            },
        )
        .inner
    });
    match picked {
        Some(ui_kit::Picked::Listed(value)) | Some(ui_kit::Picked::Custom(value)) => {
            draft.letters = value.trim().to_uppercase();
            draft.refused = None;
        }
        None => {}
    }
    // Frames naming its old letter need attention once it changes: said before OK, never after.
    if let Some(old) = own.as_ref().filter(|old| **old != draft.letters)
        && given.naming > 0
    {
        let text = solidcraft_ui_text::format("ui.drawing_gdt.letter_change_warning", &[("count", &given.naming.to_string()), ("letter", old)]);
        ui_kit::text(ui, &text, ui_kit::Text::Note("drawing_gdt_letter_change"));
    }
}

/// ISO or ASME: the one picked when it is another, or the same one `again`, for the caller to set.
fn standard_field(ui: &mut egui::Ui, standard: Standard, again: bool) -> Option<&'static str> {
    ui.separator();
    let rows = [
        ui_kit::SearchChoice { value: "asme", label: tr!("ui.drawing_gdt.standard_asme"), aliases: &["ansi", "y14.5", "us"], ..Default::default() },
        ui_kit::SearchChoice {
            value: "iso",
            label: tr!("ui.drawing_gdt.standard_iso"),
            aliases: &["1101", "5459", "en", "din"],
            ..Default::default()
        },
    ];
    let (current, value) = match standard {
        Standard::AsmeY14_5_2018 => (tr!("ui.drawing_gdt.standard_asme"), "asme"),
        Standard::Iso1101_2017Iso5459_2024 => (tr!("ui.drawing_gdt.standard_iso"), "iso"),
    };
    let picked = ui_kit::row(ui, tr!("ui.drawing_gdt.standard"), |ui| {
        ui_kit::search_picker(
            ui,
            ui_kit::SearchPicker {
                id: "drawing_gdt_standard",
                handles: "drawing:gdt:standard",
                current,
                current_value: value,
                hint: tr!("ui.drawing_gdt.search_standard"),
                choices: &rows,
                heading: Some(tr!("ui.drawing_gdt.standards")),
                ..Default::default()
            },
        )
        .inner
    });
    match picked {
        Some(ui_kit::Picked::Listed(chosen)) if again || chosen != value => Some(if chosen == "iso" { "iso" } else { "asme" }),
        _ => None,
    }
}

/// A frame's values as `drawing.gdt.frame.*` and `annotation.frame.*` take them, the place apart:
/// its type, zone and datums. An edit takes `projected_height_mm` 0 as none; an add leaves it out.
pub(crate) fn frame_values(frame: &gdt::Frame) -> Value {
    let word_of = |m: Option<MaterialModifier>| m.map_or("none", |m| if m == MaterialModifier::Maximum { "maximum" } else { "least" });
    let datums: Vec<Value> = frame.datums.iter().map(|d| json!({"letters": d.identifier, "material": word_of(d.material)})).collect();
    json!({
        "characteristic": word(frame.characteristic),
        "tolerance_mm": frame.zone.value_mm,
        "diameter": frame.zone.shape == ZoneShape::Diameter,
        "material": word_of(frame.zone.material),
        "projected_height_mm": frame.zone.projected_height_mm.unwrap_or(0.0),
        "datums": datums,
    })
}

/// Runs the add or the edit the draft makes. Whether it went in; a refusal stays in the panel.
fn commit(app: &mut SolveApp, standard: Standard) -> bool {
    let Some(draft) = app.drawing_workspace.gdt.as_ref() else { return false };
    let (Some(view), Some(at)) = (draft.view, draft.at) else { return false };
    let controls = draft.picked.as_ref().map(|p| p.controls.clone());
    let (command, params) = match draft.kind {
        Kind::Frame => {
            let Ok(frame) = draft.frame(standard) else { return false };
            let mut fields = frame_values(&frame);
            fields["at"] = json!(at);
            fields["tolerance_text"] = json!(frame.tolerance_text);
            match draft.editing {
                Some(id) => {
                    let mut set = fields;
                    if let Some(controls) = controls {
                        set["controls"] = controls;
                    }
                    ("drawing.gdt.frame.edit", json!({"frame": ids::encode(id), "set": set}))
                }
                None => {
                    let mut params = fields;
                    params["view"] = json!(ids::encode(view));
                    params["controls"] = controls.unwrap_or(Value::Null);
                    if frame.zone.projected_height_mm.is_none()
                        && let Some(p) = params.as_object_mut()
                    {
                        p.remove("projected_height_mm");
                    }
                    ("drawing.gdt.frame.add", params)
                }
            }
        }
        Kind::Datum => match draft.editing {
            Some(id) => {
                let mut set = json!({"at": at, "letters": draft.letters});
                if let Some(controls) = controls {
                    set["controls"] = controls;
                }
                ("drawing.gdt.datum.edit", json!({"datum": ids::encode(id), "set": set}))
            }
            None => ("drawing.gdt.datum.add", json!({"view": ids::encode(view), "controls": controls, "at": at, "letters": draft.letters})),
        },
    };
    match app.run(command, params) {
        Ok(_) => true,
        Err(error) => {
            let prefix = format!("invalid parameters for `{command}`: ");
            let why = crate::i18n::tr_diagnostic(error.strip_prefix(&prefix).unwrap_or(&error));
            if let Some(draft) = app.drawing_workspace.gdt.as_mut() {
                draft.refused = Some(why);
            }
            false
        }
    }
}

/// What each number field here reads `typed` as, for `typed_number_tests`.
#[cfg(test)]
pub(super) fn typed_numbers(typed: &str) -> Vec<(&'static str, Option<f64>)> {
    let draft = Draft { tolerance: typed.into(), projected: typed.into(), ..Draft::new(Kind::Frame) };
    let read = draft.numbers().ok();
    vec![("tolerance", read.map(|(value, _)| value)), ("projected height", read.and_then(|(_, height)| height))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_frame_picks_then_places_then_fills_in() {
        let mut draft = Draft::new(Kind::Frame);
        assert!(draft.picking() && !draft.placing());
        draft.picked = Some(Picked { view: 1, controls: json!({}), feature: Feature::Surface, round: false, end: None });
        draft.view = Some(1);
        assert!(!draft.picking() && draft.placing());
        draft.at = Some([0.0, 0.0]);
        assert!(!draft.picking() && !draft.placing());
        draft.repick = true;
        assert!(draft.picking());
    }

    #[test]
    fn the_fields_make_the_frame_the_rules_take_or_say_why_not() {
        crate::i18n::install();
        let mut draft = Draft::new(Kind::Frame);
        let standard = Standard::AsmeY14_5_2018;
        assert_eq!(draft.frame(standard).unwrap().text().unwrap(), "⏥ | 0.1");
        draft.tolerance = "x".into();
        assert!(draft.frame(standard).is_err());
        draft.tolerance = "0,2".into();
        assert_eq!(draft.frame(standard).unwrap().text().unwrap(), "⏥ | 0.2", "a decimal comma");
        draft.tolerance = "0.05".into();
        draft.characteristic = Characteristic::Position;
        assert!(draft.frame(standard).is_err(), "position on a surface");
        draft.feature = Feature::DerivedFeatureOfSize;
        draft.diameter = true;
        draft.material = Some(MaterialModifier::Maximum);
        draft.datums[0] = "A".into();
        assert_eq!(draft.frame(standard).unwrap().text().unwrap(), "⌖ | ⌀0.05Ⓜ | A");
        assert!(!draft.controls_surface());
        // Runout on a size that isn't a diameter says what to pick; on a diameter it controls the surface.
        (draft.diameter, draft.material, draft.characteristic) = (false, None, Characteristic::TotalRunout);
        assert!(draft.frame(standard).unwrap_err().contains("diameter dimension"));
        draft.feature = Feature::DiameterOfSize;
        assert_eq!(draft.frame(standard).unwrap().text().unwrap(), "⌰ | 0.05 | A");
        assert!(draft.controls_surface());
    }

    /// #41117: a type chosen before the first pick stays, on an edge and on a size dimension; one the
    /// pick doesn't take stays too, and the panel says why. With none chosen a new frame starts as
    /// flatness on an edge and as position on a size.
    #[test]
    fn a_type_chosen_before_the_first_pick_stays() {
        use crate::scenario::Harness;
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1400, "height": 900}));
        h.app.run("solid.box", json!({"length": 100, "width": 80, "height": 20, "body_name": "Plate"})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        // The front view at 1:2 stands from 115 to 165 and from 175 to 185 on paper.
        let front = h.app.run("drawing.view.base", json!({"sheet": "Sheet 1", "scale": "1:2", "position_mm": [140, 180]})).unwrap()["view"].clone();
        let size = h.app.run("drawing.dimension.add", json!({"view": front, "kind": {"length": {"edge": [50, 0, 20]}}})).unwrap();
        let corners: Vec<[f64; 2]> = serde_json::from_value(size["layout"]["text_boxes"][0].clone()).unwrap();
        let on_size = corners.iter().fold([0.0, 0.0], |sum, p| [sum[0] + p[0] / 4.0, sum[1] + p[1] / 4.0]);
        let on_edge = [150.0, 175.0];
        crate::drawing_workspace::enter(&mut h.app, true).unwrap();
        for _ in 0..5_000 {
            h.frame();
            if h.call("ui.inspect", json!({}))["result"]["sheet_page"]["working"] == false {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(2);
        let press = |h: &mut Harness, name: &str| {
            let at = crate::scenario::rect_of(name).unwrap_or_else(|| panic!("missing {name}")).center();
            h.step(&json!({"click": [at.x, at.y]})).unwrap();
            h.frames(4);
        };
        let cases = [
            (Some(Characteristic::Parallelism), on_edge, Characteristic::Parallelism, Feature::Surface),
            (Some(Characteristic::Perpendicularity), on_size, Characteristic::Perpendicularity, Feature::DerivedFeatureOfSize),
            (Some(Characteristic::Roundness), on_size, Characteristic::Roundness, Feature::DerivedFeatureOfSize),
            (None, on_edge, Characteristic::Flatness, Feature::Surface),
            (None, on_size, Characteristic::Position, Feature::DerivedFeatureOfSize),
        ];
        for (chosen, at, characteristic, feature) in cases {
            // Started again, the tool has forgotten the type chosen before.
            assert!(crate::drawing_workspace::start(&mut h.app, "drawing.gdt"));
            h.frames(4);
            if let Some(chosen) = chosen {
                press(&mut h, "drawing:gdt:type");
                h.step(&json!({"text": word(chosen)})).unwrap();
                h.frames(4);
                press(&mut h, &format!("drawing:gdt:type:{}", word(chosen)));
            }
            let paper = crate::scenario::rect_of("sheet:paper").unwrap();
            let click = [paper.left() + paper.width() * at[0] as f32 / 420.0, paper.bottom() - paper.height() * at[1] as f32 / 297.0];
            h.step(&json!({"click": click})).unwrap();
            h.frames(2);
            let draft = h.app.drawing_workspace.gdt.as_ref().expect("the tool stays open");
            assert!(draft.picked.is_some(), "{chosen:?}: picked at {at:?}");
            assert_eq!((draft.characteristic, draft.feature), (characteristic, feature), "{chosen:?} chosen");
            if chosen == Some(Characteristic::Roundness) {
                let why = draft.problem(Standard::Iso1101_2017Iso5459_2024).expect("roundness is no size's");
                assert_eq!(why, tr!("ui.drawing_gdt.why_needs_surface"));
            }
        }
    }

    /// #35507: a hole's rim or wall is its axis for position and concentricity, and the surface it
    /// shows for any other characteristic.
    #[test]
    fn a_holes_rim_is_its_axis_for_position_and_concentricity_only() {
        let mut draft = Draft::new(Kind::Frame);
        draft.round = true;
        draft.characteristic = Characteristic::Position;
        draft.diameter = true;
        draft.material = Some(MaterialModifier::Maximum);
        draft.datums[0] = "A".into();
        assert_eq!(draft.frame(Standard::AsmeY14_5_2018).unwrap().text().unwrap(), "⌖ | ⌀0.1Ⓜ | A");
        assert_eq!(draft.feature_for(Characteristic::Concentricity), Feature::DerivedFeatureOfSize);
        for c in [Characteristic::Flatness, Characteristic::Cylindricity, Characteristic::Symmetry, Characteristic::Perpendicularity] {
            assert_eq!(draft.feature_for(c), Feature::Surface, "{c:?}");
        }
        draft.round = false;
        assert!(draft.frame(Standard::AsmeY14_5_2018).is_err(), "position on a line that is no rim");
    }

    /// #30321: the panel adds, reopens and takes away the text beside a tolerance.
    #[test]
    fn the_panel_keeps_the_text_beside_a_tolerance() {
        crate::i18n::install();
        let mut session = solidcraft_engine_app::session();
        let mut run = |command: &str, params: Value| session.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        run("solid.box", json!({"length": 40, "width": 30, "height": 5}));
        run("drawing.create", json!({}));
        let view = run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "2:1"}))["view"].clone();
        let view = ids::decode(view.as_str().unwrap()).unwrap();
        let mut app = SolveApp::new(session, crate::Services::default());
        let standard = standard_of(&app);
        start(&mut app, Kind::Frame, None);
        let draft = app.drawing_workspace.gdt.as_mut().unwrap();
        draft.picked = Some(Picked { view, controls: json!({"edge": [20, 0, 5]}), feature: Feature::Surface, round: false, end: None });
        (draft.view, draft.at) = (Some(view), Some([0.0, 40.0]));
        draft.tolerance_text = "5".into();
        let why = draft.problem(standard).unwrap();
        assert_eq!(why, tr!("ui.drawing_gdt.why_tolerance_text"));
        draft.tolerance_text = "TBD ".into();
        assert_eq!(draft.problem(standard), None);
        assert!(commit(&mut app, standard));
        let saved =
            |app: &SolveApp| app.session.drawing("test").unwrap().feature_frames.iter().map(|f| (f.id, f.tolerance_text.clone())).collect::<Vec<_>>();
        let [(id, text)] = saved(&app).try_into().unwrap();
        assert_eq!(text, "TBD");
        start(&mut app, Kind::Frame, Some(id));
        let draft = app.drawing_workspace.gdt.as_mut().unwrap();
        assert_eq!(draft.tolerance_text, "TBD");
        draft.tolerance_text.clear();
        assert!(commit(&mut app, standard));
        assert_eq!(saved(&app), [(id, String::new())]);
    }

    /// #46383: on a sheet in inches the panel's lengths are inches, as the frame on the sheet reads,
    /// and one typed with a unit keeps it. A frame opened and kept keeps its size to the last digit.
    #[test]
    fn a_sheet_in_inches_takes_its_tolerance_in_inches() {
        crate::i18n::install();
        let mut session = solidcraft_engine_app::session();
        let mut run = |command: &str, params: Value| session.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        run("solid.box", json!({"length": 40, "width": 30, "height": 5}));
        run("document.units", json!({"units": "in"}));
        run("drawing.create", json!({}));
        let view = run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "2:1"}))["view"].clone();
        let view = ids::decode(view.as_str().unwrap()).unwrap();
        let mut app = SolveApp::new(session, crate::Services::default());
        let standard = standard_of(&app);
        let saved = |app: &SolveApp| app.session.drawing("test").unwrap().feature_frames.iter().map(|f| (f.id, f.zone.value_mm)).collect::<Vec<_>>();
        start(&mut app, Kind::Frame, None);
        let draft = app.drawing_workspace.gdt.as_mut().unwrap();
        assert!((draft.frame(standard).unwrap().zone.value_mm - 0.127).abs() < 1e-12, "it starts with 0.005 in: {}", draft.tolerance);
        draft.picked = Some(Picked { view, controls: json!({"edge": [20, 0, 5]}), feature: Feature::Surface, round: false, end: None });
        (draft.view, draft.at) = (Some(view), Some([0.0, 40.0]));
        draft.tolerance = "0.01".into();
        assert!(commit(&mut app, standard));
        let [(id, size)] = saved(&app).try_into().unwrap();
        assert!((size - 0.254).abs() < 1e-12, "0.01 in is {size} mm");
        for (shown, typed) in [("0.01", "0.2 mm"), ("0.007874015748", "0.007874015748")] {
            start(&mut app, Kind::Frame, Some(id));
            let draft = app.drawing_workspace.gdt.as_mut().unwrap();
            assert_eq!(draft.tolerance, shown);
            draft.tolerance = typed.into();
            assert!(commit(&mut app, standard));
            assert_eq!(saved(&app), [(id, 0.2)], "{typed}");
        }
    }

    /// #46383: lengths keep their size when the drawing or the design changes its unit with the panel
    /// open, whether typed or the edited frame's. A refusal gives an example in the unit.
    #[test]
    fn lengths_keep_their_size_when_the_unit_changes() {
        crate::i18n::install();
        let mut draft = Draft::in_units(Kind::Frame, "in");
        (draft.tolerance, draft.projected) = ("0.01".into(), "10 mm".into());
        let typed = draft.numbers();
        draft.set_units("mm");
        assert_eq!((draft.tolerance.as_str(), draft.projected.as_str()), ("0.254", "10 mm"));
        assert_eq!(draft.numbers(), typed);
        // One typed in mm is the same number when the unit comes back, and one typed with a unit stays.
        draft.tolerance = "0.2".into();
        draft.set_units("in");
        draft.set_units("mm");
        assert_eq!((draft.tolerance.as_str(), draft.projected.as_str()), ("0.2", "10 mm"));
        assert_eq!(draft.numbers(), typed.map(|(_, projected)| (0.2, projected)));
        let zone = Zone { value_mm: 0.12345, shape: ZoneShape::Diameter, material: None, projected_height_mm: Some(12.7) };
        for units in ["mm", "in", "cm", "in"] {
            draft.set_units(units);
            draft.set_frame(Characteristic::Position, &zone, &[]);
            for other in ["in", "mm", "ft", units] {
                draft.set_units(other);
                assert_eq!(draft.numbers(), Ok((0.12345, Some(12.7))), "{units} to {other}: {}, {}", draft.tolerance, draft.projected);
            }
        }
        draft.projected = "x".into();
        assert_eq!(draft.numbers(), Err("Enter the projected height as a length, such as 0.5 in.".to_owned()));
        draft.tolerance = "x".into();
        assert_eq!(draft.numbers(), Err("Enter the tolerance as a length, such as 0.005 in.".to_owned()));
    }

    /// #30321: small letters typed into the panel's own field become the capitals the lettering has.
    #[test]
    fn small_letters_typed_beside_a_tolerance_become_capitals() {
        crate::i18n::install();
        let ctx = crate::fonts::test_context();
        let mut draft = Draft::new(Kind::Frame);
        let given = Given { standard: Standard::Iso1101_2017Iso5459_2024, letters: &[], own: None, naming: 0, on_model: false, old_zones: false };
        let frame = |draft: &mut Draft, events: Vec<egui::Event>| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 800.0));
            let input = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
            let _ = ui_kit::test_support::raw_frame(&ctx, input, |ui| {
                fields(ui, draft, &given);
            });
            ctx.data(|data| data.get_temp::<egui::Id>(egui::Id::unique("sc_focused_editor")))
        };
        // Tab from field to field: the first one typed into is the tolerance, the second the text.
        let (mut first, mut reached) = (None, false);
        for _ in 0..12 {
            let key = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
            frame(&mut draft, vec![key(true), key(false)]);
            let focused = frame(&mut draft, vec![]);
            first = first.or(focused);
            if focused != first {
                reached = true;
                break;
            }
        }
        assert!(reached, "Tab reaches the text beside the tolerance");
        frame(&mut draft, vec![egui::Event::Text("tbd".into())]);
        assert_eq!((draft.tolerance.as_str(), draft.tolerance_text.as_str()), ("0.1", "TBD"));
    }

    /// #35507: the editor reopens a frame on a hole's axis as one, a frame on its rim's surface as a
    /// rim a new characteristic can take as the axis, and an older position frame on the rim as a
    /// surface for position, to be picked again, but the axis for a change to concentricity.
    #[test]
    fn the_editor_reopens_a_holes_axis_and_its_rim_as_saved() {
        use std::sync::Arc;
        let mut session = solidcraft_engine_app::session();
        let mut run = |command: &str, params: Value| session.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        run("solid.box", json!({"length": 40, "width": 30, "height": 5, "body_name": "Plate"}));
        run("solid.hole", json!({"position": [10, 10, 5], "direction": [0, 0, -1], "diameter": 6.4, "depth": 5}));
        run("drawing.create", json!({}));
        let view = run("drawing.view.base", json!({"sheet": "Sheet 1", "view": "top", "scale": "2:1"}))["view"].clone();
        run("drawing.gdt.datum.add", json!({"view": view, "controls": {"edge": [20, 0, 5]}, "at": [0, -40], "letters": "A"}));
        let add = |run: &mut dyn FnMut(&str, Value) -> Value, characteristic: &str, extra: Value| {
            let mut p =
                json!({"view": view, "controls": {"edge": [13.2, 10, 5]}, "at": [30, 20], "characteristic": characteristic, "tolerance_mm": 0.1});
            if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
                p.extend(extra.clone());
            }
            ids::decode(run("drawing.gdt.frame.add", p)["frame"].as_str().unwrap()).unwrap()
        };
        let axis = add(&mut run, "position", json!({"diameter": true, "datums": [{"letters": "A"}]}));
        let flat = add(&mut run, "flatness", json!({}));
        let mut app = SolveApp::new(session, crate::Services::default());
        let reopened = |app: &mut SolveApp, id: u64| {
            start(app, Kind::Frame, Some(id));
            let draft = app.drawing_workspace.gdt.as_ref().unwrap();
            (draft.round, draft.feature_for(Characteristic::Position))
        };
        assert_eq!(reopened(&mut app, axis), (true, Feature::DerivedFeatureOfSize));
        assert!(!app.drawing_workspace.gdt.as_ref().unwrap().axis_lost);
        assert_eq!(reopened(&mut app, flat), (true, Feature::DerivedFeatureOfSize), "retyped to position, the rim is its axis");
        // The flatness frame as an older SolidCraft saved a position frame on the rim.
        let mut d = (**app.session.drawing("test").unwrap()).clone();
        let mut f = d.feature_frame(flat).unwrap().clone();
        f.characteristic = Characteristic::Position;
        let index = d.feature_frames.index_of(flat).unwrap();
        *d.feature_frames.get_mut(index).unwrap() = Arc::new(f);
        app.session.doc_mut().put_drawing(Arc::new(d));
        assert_eq!(reopened(&mut app, flat), (true, Feature::Surface), "picked again to be the axis");
        let draft = app.drawing_workspace.gdt.as_ref().unwrap();
        assert_eq!(draft.feature_for(Characteristic::Concentricity), Feature::DerivedFeatureOfSize, "the edit reads it again");
        // Cut the hole's wall open between its rims (a slot through its middle, its top rim kept
        // whole): the saved axis reopens as one, said to be of a hole no longer whole.
        let drawing = ids::encode(app.session.drawing("test").unwrap().id);
        for (command, params) in [
            ("drawing.close", json!({})),
            ("solid.box", json!({"length": 10, "width": 2, "height": 3, "corner": [10, 9, 1], "operation": "cut", "targets": ["Plate"]})),
            ("drawing.open", json!({"drawing": drawing})),
        ] {
            app.session.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        assert_eq!(reopened(&mut app, axis), (true, Feature::DerivedFeatureOfSize));
        assert!(app.drawing_workspace.gdt.as_ref().unwrap().axis_lost);
    }

    #[test]
    fn every_characteristic_has_a_name_an_alias_and_a_symbol() {
        crate::i18n::install();
        for c in Characteristic::ALL {
            assert!(!name(*c).is_empty() && !name(*c).starts_with("ui."), "{c:?}");
            assert!(!aliases(*c).is_empty());
            assert!(gdt::symbol(*c, Style::default()).is_ok());
        }
        assert!(aliases(Characteristic::Position).contains(&"pos"));
        assert!(aliases(Characteristic::Flatness).contains(&"flat"));
    }
}
