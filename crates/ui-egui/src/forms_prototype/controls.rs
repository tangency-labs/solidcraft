//! Forms editor fields and topology actions. Geometry changes go through engine commands.
use super::*;
use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_engine::doc::expr::Kind;
use solidcraft_engine::schema::forms_prototype::FinishOptions;

const OPERATIONS: [&str; 5] = ["new", "join", "cut", "intersect", "new_component"];
const NEW_COMPONENT: usize = crate::dialogs_new_component::NEW_COMPONENT;

#[derive(Clone, Copy)]
struct Closure {
    source: (u64, u64, u64),
    closed: Option<bool>,
}

pub(super) struct Fields {
    closure: std::cell::Cell<Option<Closure>>,
    #[cfg(test)]
    closure_scans: std::cell::Cell<usize>,
    dimensions: [String; 3],
    segments: [String; 3],
    radii: [String; 2],
    distance: String,
    sharpness: String,
    translation: [String; 3],
    rotation: [String; 3],
    scale: [String; 3],
    pub(super) tolerance: String,
    operation: usize,
    component_name: String,
    projection_direction: usize,
    /// Align points acts on control points (Flatten, Straighten, Pull).
    pub(super) projection_controls: bool,
}
impl Default for Fields {
    fn default() -> Self {
        Self {
            closure: Default::default(),
            #[cfg(test)]
            closure_scans: Default::default(),
            dimensions: ["40".into(), "40".into(), "40".into()],
            segments: ["2".into(), "2".into(), "2".into()],
            radii: ["20".into(), "7".into()],
            distance: "5".into(),
            sharpness: "10".into(),
            translation: std::array::from_fn(|_| "0".into()),
            rotation: std::array::from_fn(|_| "0".into()),
            scale: std::array::from_fn(|_| "1".into()),
            tolerance: "0.01 mm".into(),
            operation: 0,
            component_name: String::new(),
            projection_direction: 0,
            projection_controls: false,
        }
    }
}
// Known topology eligibility is queried for several buttons each frame. Keep
// the exact boundary result until the live Form identity or source changes.
// An invalid source remains unknown and is qualified by the engine on entry.
pub(super) fn source_closed(app: &SolveApp) -> Option<bool> {
    let form = app.session.forms_prototype.as_ref()?;
    let (identity, revision) = form.source_revision();
    let source = (app.session.uid, identity, revision);
    let fields = &app.forms_prototype.controls;
    if let Some(cached) = fields.closure.get()
        && cached.source == source
    {
        return cached.closed;
    }
    let closed = form.cage.boundary_loops().ok().map(|loops| loops.is_empty());
    fields.closure.set(Some(Closure { source, closed }));
    #[cfg(test)]
    fields.closure_scans.set(fields.closure_scans.get().saturating_add(1));
    closed
}
pub(super) fn number(app: &SolveApp, value: &str, kind: Kind) -> Option<f64> {
    let parsed = if let Ok(v) = value.parse::<f64>() {
        if matches!(kind, Kind::Angle) { v.to_radians() } else { v }
    } else {
        app.session.doc.eval(value, kind).ok()?
    };
    parsed.is_finite().then_some(parsed)
}
/// A typed share, such as `25 %`, or a length, such as `3 mm`.
pub(super) enum Measure {
    Share(f64),
    Length(f64),
}
pub(super) fn share_or_length(app: &SolveApp, text: &str) -> Option<Measure> {
    let text = text.trim();
    match text.strip_suffix('%') {
        Some(percent) => number(app, percent.trim(), Kind::Unitless).map(|percent| Measure::Share(percent / 100.0)),
        None => number(app, text, Kind::Length).map(Measure::Length),
    }
}
pub(super) fn tolerance(app: &SolveApp) -> Option<f64> {
    number(app, &app.forms_prototype.controls.tolerance, Kind::Length).filter(|v| (1e-6..=1.0).contains(v))
}
fn array(app: &SolveApp, values: &[String; 3], kind: Kind) -> Option<[f64; 3]> {
    Some([number(app, &values[0], kind)?, number(app, &values[1], kind)?, number(app, &values[2], kind)?])
}
pub(super) fn load(app: &mut SolveApp) {
    let Some(form) = app.session.forms_prototype.as_ref() else { return };
    if let Some(solidcraft_engine::doc::FeatureKind::Form { tolerance, .. }) =
        form.editing_feature.and_then(|id| app.session.doc.feature(id)).map(|feature| &feature.kind)
    {
        app.forms_prototype.controls.tolerance = tolerance.as_str().to_owned();
    }
    // A Form that started a component opens with its name.
    let doc = &app.session.doc;
    if let Some(component) = form.editing_feature.and_then(|id| doc.component_started_by(id))
        && let Some(component) = doc.components.iter().find(|c| c.id == component)
    {
        app.forms_prototype.controls.component_name.clone_from(&component.name);
    }
    if let Some(tolerance) = &form.finish_options.tolerance {
        app.forms_prototype.controls.tolerance.clone_from(tolerance);
    }
    load_operation(app);
}
/// The operation Finish uses: the staged one, else the saved Form's. Undo and Redo of Make
/// Independent Form change the staged one.
pub(super) fn load_operation(app: &mut SolveApp) {
    let Some(form) = app.session.forms_prototype.as_ref() else { return };
    let doc = &app.session.doc;
    let staged = form.finish_options.operation.as_deref().and_then(|name| OPERATIONS.iter().position(|&value| value == name));
    let saved = || {
        let id = form.editing_feature?;
        // A Form that started a component opens on New Component.
        if doc.component_started_by(id).is_some() {
            return Some(NEW_COMPONENT);
        }
        match &doc.feature(id)?.kind {
            solidcraft_engine::doc::FeatureKind::Form { operation, .. } => Some(match operation {
                solidcraft_engine::doc::Operation::NewBody => 0,
                solidcraft_engine::doc::Operation::Join => 1,
                solidcraft_engine::doc::Operation::Cut => 2,
                solidcraft_engine::doc::Operation::Intersect => 3,
            }),
            _ => None,
        }
    };
    if let Some(operation) = staged.or_else(saved) {
        app.forms_prototype.controls.operation = operation;
    }
}
pub(super) fn sync(app: &mut SolveApp) {
    if let Some(f) = &app.session.forms_prototype {
        let fields = &mut app.forms_prototype.controls;
        fields.dimensions = f.parameters.dimensions.map(|v| format!("{v:.4}"));
        fields.segments = f.parameters.segments.map(|n| n.to_string());
        fields.radii = f.parameters.radii.map(|v| v.to_string());
    }
}
fn labels(app: &SolveApp) -> [String; 3] {
    [msg!("forms.prototype.x"), msg!("forms.prototype.y"), msg!("forms.prototype.z")].map(|s| app.tr(s).to_owned())
}
fn inputs(ui: &mut egui::Ui, labels: &[String; 3], values: &mut [String; 3]) {
    for (label, value) in labels.iter().zip(values) {
        crate::ui_kit::expr_row(ui, label, value);
    }
}
pub(super) fn transform_mode(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        let response = crate::ui_kit::button(
            ui,
            tr!(app, "forms.prototype.move_mode"),
            if !app.forms_prototype.scale { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small },
        );
        crate::scenario::publish_target("forms_move_mode", response.rect);
        if response.clicked() {
            app.forms_prototype.scale = false;
        }
        let response = crate::ui_kit::button(
            ui,
            tr!(app, "forms.prototype.scale_mode"),
            if app.forms_prototype.scale { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small },
        );
        crate::scenario::publish_target("forms_scale_mode", response.rect);
        if response.clicked() {
            app.forms_prototype.scale = true;
        }
    });
}
pub(super) fn transform_frame(app: &mut SolveApp, ui: &mut egui::Ui) {
    let labels: [String; 3] =
        [msg!("forms.prototype.global"), msg!("forms.prototype.view"), msg!("forms.prototype.selection")].map(|s| app.tr(s).to_owned());
    let name = tr!(app, "forms.prototype.orientation").to_owned();
    crate::ui_kit::choice_row(
        ui,
        &name,
        "forms_orientation",
        &mut app.forms_prototype.orientation,
        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    if app.forms_prototype.orientation == 2
        && !app.forms_prototype.elements.is_empty()
        && let Err(key) = basis(app)
    {
        ui.colored_label(Tokens::get().warning, app.tr_by_id(key));
    }
    let labels: [String; 4] = [msg!("forms.prototype.view_plane"), msg!("forms.prototype.x"), msg!("forms.prototype.y"), msg!("forms.prototype.z")]
        .map(|s| app.tr(s).to_owned());
    let name = tr!(app, "forms.prototype.drag_constraint").to_owned();
    let mut axis = match app.forms_prototype.axis {
        Axis::View => 0,
        Axis::X => 1,
        Axis::Y => 2,
        Axis::Z => 3,
    };
    crate::ui_kit::choice_row(ui, &name, "forms_drag_constraint", &mut axis, &labels.iter().map(String::as_str).collect::<Vec<_>>());
    app.forms_prototype.axis = match axis {
        1 => Axis::X,
        2 => Axis::Y,
        3 => Axis::Z,
        _ => Axis::View,
    };
}
/// The choice in the symmetry row that only shows another plane or a circular symmetry.
const OTHER_SYMMETRY: usize = 4;
/// The symmetry row's choice: 0 off, 1 to 3 the Form's own YZ, XZ and XY planes.
fn symmetry_choice(symmetry: Option<&solidcraft_feature_forms::symmetry::Symmetry>) -> usize {
    symmetry.map_or(0, |s| s.own_plane().map_or(OTHER_SYMMETRY, |axis| axis + 1))
}
pub(super) fn symmetry(app: &mut SolveApp, ui: &mut egui::Ui) {
    let symmetry = app.session.forms_prototype.as_ref().and_then(|f| f.symmetry.as_ref());
    let sectors = symmetry.and_then(|s| s.circular).map(|c| c.sectors);
    let current = symmetry_choice(symmetry);
    let mut selected = current;
    let mut labels: Vec<String> = [msg!("forms.prototype.off"), msg!("forms.prototype.yz"), msg!("forms.prototype.xz"), msg!("forms.prototype.xy")]
        .map(|s| app.tr(s).to_owned())
        .into();
    if current == OTHER_SYMMETRY {
        labels.push(match sectors {
            Some(sectors) => tr!(app, "forms.circular.current", sectors = &sectors.to_string()),
            None => tr!(app, "forms.symmetry.other_plane").to_owned(),
        });
    }
    let label = tr!(app, "forms.prototype.symmetry").to_owned();
    crate::ui_kit::choice_row(ui, &label, "forms_symmetry", &mut selected, &labels.iter().map(String::as_str).collect::<Vec<_>>());
    if selected != current && selected != OTHER_SYMMETRY {
        run(app, "form.prototype.symmetry", json!({"axis":selected.checked_sub(1)}));
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.symmetry.make_symmetric_button"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_make_symmetric", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::MakeSymmetric);
    }
    let r = crate::ui_kit::button(ui, tr!(app, "forms.circular.make_circular_button"), crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_make_circular", r.rect.center());
    if r.clicked() {
        tool_panel::start(app, tool_panel::Mode::MakeCircular);
    }
    ui.horizontal(|ui| {
        if crate::ui_kit::button(ui, tr!(app, "forms.prototype.pivot"), crate::ui_kit::Button::Normal).clicked() {
            app.forms_prototype.setting_pivot = true;
        }
        if crate::ui_kit::button(ui, tr!(app, "forms.prototype.reset_pivot"), crate::ui_kit::Button::Normal).clicked() {
            app.forms_prototype.pivot = None;
            app.forms_prototype.setting_pivot = false;
        }
    });
}
pub(super) fn parameters(app: &mut SolveApp, ui: &mut egui::Ui) {
    let dimensions = tr!(app, "forms.prototype.dimensions").to_owned();
    let segments = tr!(app, "forms.prototype.segments").to_owned();
    let apply = tr!(app, "forms.prototype.apply_parameters").to_owned();
    let kind = app.session.forms_prototype.as_ref().map_or("box", |f| f.parameters.kind.as_str());
    let rows = parameter_rows(kind);
    let translated = |rows: ParameterRows| rows.iter().map(|&(i, key)| (i, app.tr_by_id(key).to_owned())).collect::<Vec<_>>();
    let (dimension_rows, segment_rows, radius_rows) = (translated(rows.0), translated(rows.1), translated(rows.2));
    let locked = app.session.forms_prototype.as_ref().is_some_and(|f| f.hierarchy.is_some() || f.parameters.build().is_ok_and(|c| c != f.cage));
    let mut clicked = false;
    ui.add_enabled_ui(!locked, |ui| {
        let fields = &mut app.forms_prototype.controls;
        if !dimension_rows.is_empty() {
            ui.label(dimensions);
        }
        for (index, label) in &dimension_rows {
            if let Some(value) = fields.dimensions.get_mut(*index) {
                crate::ui_kit::expr_row(ui, label, value);
            }
        }
        for (index, label) in &radius_rows {
            if let Some(value) = fields.radii.get_mut(*index) {
                crate::ui_kit::expr_row(ui, label, value);
            }
        }
        ui.label(segments);
        let eval = |s: &str| s.parse::<f64>().ok();
        for (index, label) in &segment_rows {
            if let Some(value) = fields.segments.get_mut(*index) {
                crate::ui_kit::count_row(ui, label, value, &crate::ui_kit::Count { min: 1, max: 16, eval: &eval });
            }
        }
        let response = crate::ui_kit::button(ui, apply, crate::ui_kit::Button::Normal);
        crate::scenario::publish_handle("forms_apply_parameters", response.rect.center());
        clicked = response.clicked();
    });
    if locked {
        ui.add(egui::Label::new(tr!(app, "forms.prototype.parameters_locked")).wrap());
    }
    if clicked {
        let f = &app.forms_prototype.controls;
        if let (Some(d), Some(s), Some(r0), Some(r1)) = (
            array(app, &f.dimensions, Kind::Length),
            array(app, &f.segments, Kind::Unitless),
            number(app, &f.radii[0], Kind::Length),
            number(app, &f.radii[1], Kind::Length),
        ) {
            if s.iter().all(|v| (1.0..=16.0).contains(v) && v.fract() == 0.0) && d.iter().all(|v| (0.1..=10_000.0).contains(v)) {
                if let Some(tolerance) = tolerance(app) {
                    finish::command(
                        app,
                        ui.ctx(),
                        "form.prototype.parameters",
                        json!({"dimensions":d,"segments":s.map(|v|v as usize),"radii":[r0,r1],"tolerance":tolerance}),
                    );
                } else {
                    app.set_status(tr!(app, "forms.prototype.invalid_number").to_owned(), true);
                }
            } else {
                app.set_status(tr!(app, "forms.prototype.invalid_number").to_owned(), true);
            }
        } else {
            app.set_status(tr!(app, "forms.prototype.invalid_number").to_owned(), true);
        }
    }
}
type ParameterRows = &'static [(usize, &'static str)];
fn parameter_rows(kind: &str) -> (ParameterRows, ParameterRows, ParameterRows) {
    const XYZ: ParameterRows = &[(0, "forms.prototype.x"), (1, "forms.prototype.y"), (2, "forms.prototype.z")];
    const DIAMETER: ParameterRows = &[(0, "forms.prototype.diameter")];
    const RADIAL_HEIGHT: ParameterRows = &[(0, "forms.prototype.radial"), (1, "forms.prototype.height")];
    match kind {
        "plane" | "face" => (&XYZ[..2], &XYZ[..2], &[]),
        "quadball" => (DIAMETER, &[(0, "forms.prototype.subdivisions")], &[]),
        "sphere" => (DIAMETER, &[(0, "forms.prototype.longitude"), (1, "forms.prototype.latitude")], &[]),
        "cylinder" | "pipe" => (&[(0, "forms.prototype.diameter"), (2, "forms.prototype.height")], RADIAL_HEIGHT, &[]),
        "torus" => (
            &[],
            &[(0, "forms.prototype.major_direction"), (1, "forms.prototype.minor_direction")],
            &[(0, "forms.prototype.major_radius"), (1, "forms.prototype.minor_radius")],
        ),
        "tube" => (&[(2, "forms.prototype.height")], RADIAL_HEIGHT, &[(0, "forms.prototype.outer_radius"), (1, "forms.prototype.inner_radius")]),
        _ => (XYZ, XYZ, &[]),
    }
}
pub(super) fn numeric(app: &mut SolveApp, ui: &mut egui::Ui) {
    if cfg!(target_arch = "wasm32") && surface::cap_selected(app) {
        ui.add(egui::Label::new(tr!(app, "forms.fill.cap_rim_editing")).wrap());
        return;
    }
    let labels = labels(app);
    let titles: [String; 3] =
        [msg!("forms.prototype.translation"), msg!("forms.prototype.rotation"), msg!("forms.prototype.scale")].map(|s| app.tr(s).to_owned());
    let apply = tr!(app, "forms.prototype.transform").to_owned();
    let edit_face = combine_preview::edit_face(app);
    let kept_help = tr!(app, "forms.edit_face.kept_help").to_owned();
    let fields = &mut app.forms_prototype.controls;
    let title = ui.label(&titles[0]);
    if edit_face {
        title.backing_on_hover_text(kept_help);
    }
    inputs(ui, &labels, &mut fields.translation);
    ui.label(&titles[1]);
    inputs(ui, &labels, &mut fields.rotation);
    ui.label(&titles[2]);
    inputs(ui, &labels, &mut fields.scale);
    let response = crate::ui_kit::button(ui, apply, crate::ui_kit::Button::Normal);
    crate::scenario::publish_handle("forms_apply_transform", response.rect.center());
    if response.clicked() {
        transform(app, ui.ctx());
    }
    kept_moves(app, ui);
}
/// The moves of an open Edit Face that keep their expressions, one line each.
fn kept_moves(app: &SolveApp, ui: &mut egui::Ui) {
    let Some(form) = app.session.forms_prototype.as_ref().filter(|form| !form.driven.is_empty()) else { return };
    ui.label(tr!(app, "forms.edit_face.kept_moves"));
    let locale = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let axes = labels(app);
    for shift in &form.driven {
        let count = shift.shares.len();
        let key = if count == 1 { "forms.selection.point_one" } else { "forms.selection.points" };
        let points = locale.format(key, &[("count", &count.to_string())]);
        let offsets: Vec<String> =
            axes.iter().zip(&shift.by).filter(|(_, by)| by.as_str().trim() != "0").map(|(axis, by)| format!("{axis} {by}")).collect();
        let line = tr!(locale, "forms.edit_face.kept_move", points = &points, offsets = &offsets.join(locale.text("forms.selection.separator")));
        let shown = ui.add(egui::Label::new(line).wrap());
        crate::scenario::publish_target("forms_kept_move", shown.rect);
    }
}
/// Whether the exact move is one an open Edit Face keeps as typed: a distance names a parameter.
fn keeps_expressions(app: &SolveApp) -> bool {
    combine_preview::edit_face(app)
        && app.forms_prototype.controls.translation.iter().any(|text| !solidcraft_engine::doc::expr::references(text).is_empty())
}
/// A distance typed for a move that keeps its expressions. A number without a unit is in mm here,
/// as the field says and as it is in the field's other uses; a kept expression reads one in the
/// design's unit, so in a design of another unit `lean + 1` is kept as `lean + 1 mm`. `None` when
/// the unit can't be written in (`max(lean, 1)`).
fn distance_in_mm(app: &SolveApp, text: &str) -> Option<serde_json::Value> {
    use solidcraft_engine::doc::{DocError, expr};
    if expr::references(text).is_empty() {
        return number(app, text, Kind::Length).map(|mm| json!(mm));
    }
    let doc = &app.session.doc;
    if matches!(doc.units.trim(), "" | "mm") {
        return Some(json!(text));
    }
    let (values, _) = doc.param_values();
    let look = |name: &str| values.get(name).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{name}`")));
    // Whatever its parameters come to, no number may be left to the design's unit.
    let given = |text: String| expr::eval_with_units_given(&text, &look).map(|value| (text, value));
    let (written, value) = expr::with_unit_on_added_numbers(text, "mm", 1.0, &look).and_then(given).or_else(|| given(text.to_owned()))?;
    if value.unitless() {
        // A count is that many mm, as a number is.
        let count = expr::definition(&written).map_or(written.as_str(), |(_, value)| value).trim().trim_start_matches('=');
        return Some(json!(format!("({count}) * 1 mm")));
    }
    Some(json!(written))
}
/// The exact move of an open Edit Face, kept as the expressions typed, with the points put at
/// `first` before it (the turn or scale beside it) in the same step.
fn move_by_expressions(app: &mut SolveApp, targets: soft_selection::Targets, dirs: [Vec3; 3], first: Option<Vec<[f64; 3]>>) {
    let texts = app.forms_prototype.controls.translation.clone();
    let Some(by) = texts.iter().map(|text| distance_in_mm(app, text)).collect::<Option<Vec<_>>>() else {
        app.set_status(tr!(app, "forms.edit_face.needs_unit").to_owned(), true);
        return;
    };
    let points = if targets.control { "control" } else { "surface" };
    let params = json!({"vertices": targets.indices, "weights": targets.weights, "by": by, "axes": dirs.map(|d| [d.x, d.y, d.z]), "points": points, "positions": first});
    run(app, "form.edit_face.move", params);
}
pub(super) fn output(app: &mut SolveApp, ui: &mut egui::Ui) {
    // Edit Face in Form mode makes an Edit Face, not a Form: no fit tolerance or boolean.
    // Its preview's refusal (a neighbour that can't follow, a lock) shows here before Finish.
    if app.session.forms_prototype.as_ref().is_some_and(|f| f.edit_face.is_some()) {
        if let Some(Err(error)) = combine_preview::result(app) {
            let detail = tr!("forms.prototype.combination_error", error = error);
            crate::ui_kit::text(ui, &detail, crate::ui_kit::Text::Note("form_combination_error"));
        }
        return;
    }
    let previous = (app.forms_prototype.controls.tolerance.clone(), app.forms_prototype.controls.operation);
    let profile = app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_some());
    let tolerance = tr!(app, "forms.prototype.tolerance").to_owned();
    let operation = tr!(app, "forms.prototype.operation").to_owned();
    let mut options: Vec<String> =
        [msg!("forms.prototype.new_body"), msg!("forms.prototype.join"), msg!("forms.prototype.cut"), msg!("forms.prototype.intersect")]
            .map(|s| app.tr(s).to_owned())
            .into();
    options.push(app.tr(msg!("cmd.component_create")).to_owned());
    // Staged Unweld and Weld objects must stay standalone New Body Forms.
    if app.session.forms_prototype.as_ref().is_some_and(|f| !f.parts.is_empty() || f.consumed_features().next().is_some()) {
        options.truncate(NEW_COMPONENT);
    }
    let name_label = tr!(app, "ui.component_name").to_owned();
    let name_hint = tr!(app, "ui.component_name_hint").to_owned();
    let fields = &mut app.forms_prototype.controls;
    crate::ui_kit::expr_row(ui, &tolerance, &mut fields.tolerance);
    if !profile {
        crate::ui_kit::choice_row(ui, &operation, "forms_operation", &mut fields.operation, &options.iter().map(String::as_str).collect::<Vec<_>>());
        if fields.operation == NEW_COMPONENT {
            crate::ui_kit::text_row(ui, &name_label, &mut fields.component_name, &name_hint);
        } else if fields.operation != 0 {
            let label = tr!(app, "forms.prototype.show_combination").to_owned();
            let response = crate::ui_kit::checkbox(ui, &label, &mut app.forms_prototype.show_combination);
            crate::scenario::publish_handle("forms_show_combination", response.rect.center());
            if let Some(Err(error)) = combine_preview::result(app) {
                let detail = tr!("forms.prototype.combination_error", error = error);
                crate::ui_kit::text(ui, &detail, crate::ui_kit::Text::Note("form_combination_error"));
            }
        }
    }
    let fields = &app.forms_prototype.controls;
    let update = FinishOptions {
        tolerance: (fields.tolerance != previous.0 && self::tolerance(app).is_some()).then(|| fields.tolerance.clone()),
        operation: if !profile && fields.operation != previous.1 { OPERATIONS.get(fields.operation).map(|name| (*name).to_owned()) } else { None },
        result: None,
    };
    if (update.tolerance.is_some() || update.operation.is_some())
        && let Err(error) = app.session.execute("form.prototype.finish_options", &json!(update))
    {
        app.set_status(error.to_string(), true);
    }
}
/// What Finish makes, Solid or Surface: the Model tab's Create Form starts on Solid, the Surface
/// tab's on Surface. A Form saved before the choice shows what its cage makes. Shown at the top of
/// the card, under the selection modes and the insertion switches, so the entry's choice is in view.
pub(super) fn result(app: &mut SolveApp, ui: &mut egui::Ui) {
    use solidcraft_engine::doc::forms::FormResult;
    let closed = source_closed(app);
    let Some(form) = app.session.forms_prototype.as_ref() else { return };
    let now = form.result.unwrap_or(if closed == Some(false) { FormResult::Surface } else { FormResult::Solid });
    let label = tr!(app, "forms.prototype.result").to_owned();
    let options = [tr!(app, "forms.prototype.result_solid").to_owned(), tr!(app, "forms.prototype.result_surface").to_owned()];
    let mut choice = usize::from(now == FormResult::Surface);
    let response = crate::ui_kit::choice_row(ui, &label, "forms_result", &mut choice, &options.iter().map(String::as_str).collect::<Vec<_>>());
    crate::scenario::publish_handle("forms_result", response.rect.center());
    let picked = if choice == 1 { FormResult::Surface } else { FormResult::Solid };
    if picked != now
        && let Err(error) = app.session.execute("form.prototype.finish_options", &json!({"result": picked.name()}))
    {
        app.set_status(error.to_string(), true);
    }
    if picked == FormResult::Solid && closed == Some(false) {
        let note = tr!(app, "forms.prototype.result_needs_closed").to_owned();
        crate::ui_kit::text(ui, &note, crate::ui_kit::Text::Note("form_result_needs_closed"));
    }
}
/// A cap removal rebuilds and validates CAD on the same worker as Finish.
pub(super) fn delete_selected_cap(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let Some(cap) = surface::selected_cap(app) else { return false };
    if let Some(reason) = tool_panel::topology_unavailable(app, "delete_faces") {
        app.set_status(app.tr_by_id(reason).to_owned(), true);
        return true;
    }
    let Some(tolerance) = tolerance(app) else {
        app.set_status(tr!(app, "forms.prototype.invalid_tolerance").to_owned(), true);
        return true;
    };
    finish::command(app, ctx, "form.prototype.topology", json!({"tool":"delete_faces","faces":[cap],"tolerance":tolerance}));
    true
}
pub(super) fn topology(app: &mut SolveApp, ui: &mut egui::Ui) {
    let distance = tr!(app, "forms.prototype.distance").to_owned();
    let sharpness = tr!(app, "forms.prototype.sharpness").to_owned();
    crate::ui_kit::expr_row(ui, &distance, &mut app.forms_prototype.controls.distance);
    crate::ui_kit::expr_row(ui, &sharpness, &mut app.forms_prototype.controls.sharpness);
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        for (tool, key) in [
            ("extrude_faces", "forms.prototype.extrude_faces"),
            ("extrude_edges", "forms.prototype.extrude_edges"),
            ("inset_faces", "forms.inset.inset_faces"),
            ("delete_faces", "forms.prototype.delete_faces"),
            ("delete_edges", "forms.prototype.delete_edges"),
            ("delete_points", "forms.prototype.delete_points"),
            ("add_face", "forms.prototype.add_face"),
            ("bevel_edges", "forms.bevel.bevel"),
            ("dissolve", "forms.prototype.dissolve"),
            ("slide_edge", "forms.slide.slide_edge"),
            ("spin_edge", "forms.spin.spin_edge"),
            ("fill_hole", "forms.prototype.fill_hole"),
            ("erase_and_fill", "forms.prototype.erase_and_fill"),
            ("bridge", "forms.prototype.bridge"),
            ("weld", "forms.prototype.weld"),
            ("merge_edge", "forms.merge_edge.merge_edge"),
            ("collapse", "forms.prototype.collapse"),
            ("unweld", "forms.prototype.unweld"),
            ("thicken", "forms.prototype.thicken"),
            ("match", "forms.prototype.match"),
            ("subdivide", "forms.prototype.subdivide"),
            ("crease", "forms.prototype.crease"),
            ("uncrease", "forms.prototype.uncrease"),
        ] {
            let reason = tool_panel::topology_unavailable(app, tool);
            // The button must take part in this row's wrap calculation.
            // An enabled child scope allocates only after drawing its content.
            let r = ui.add_enabled(reason.is_none(), |ui: &mut egui::Ui| crate::ui_kit::button(ui, app.tr_by_id(key), crate::ui_kit::Button::Normal));
            let r = if let Some(reason) = reason { r.backing_on_disabled_hover_text(app.tr_by_id(reason)) } else { r };
            crate::scenario::publish_target(&format!("forms_topology_{tool}"), r.rect);
            if r.clicked() {
                action = Some(tool);
            }
        }
    });
    if let Some(tool) = action {
        if let Some(reason) = tool_panel::topology_unavailable(app, tool) {
            app.set_status(app.tr_by_id(reason).to_owned(), true);
            return;
        }
        if let Some(mode) = tool_panel::topology_mode(tool) {
            tool_panel::start(app, mode);
            return;
        }
        if tool == "delete_faces" && delete_selected_cap(app, ui.ctx()) {
            return;
        }
        let faces: Vec<_> = surface::selected_faces(app).into_iter().collect();
        let edges: Vec<_> = app.forms_prototype.elements.iter().filter_map(|e| if let Element::Edge(v) = e { Some(*v) } else { None }).collect();
        if tool == "spin_edge" {
            // The edges stay selected where they went, so that another click turns them further, and the
            // active one, which Selection orientation follows, stays the active one.
            let active = edges.iter().position(|&edge| selection::active(app) == Some(Element::Edge(edge)));
            if let Some(reply) = reply(app, "form.prototype.topology", json!({"tool":tool,"edges":edges})) {
                let went: Vec<[usize; 2]> = serde_json::from_value(reply["spun_edges"].clone()).unwrap_or_default();
                app.forms_prototype.selection.active = active.and_then(|at| went.get(at)).copied().map(Element::Edge);
                app.forms_prototype.elements.extend(went.into_iter().map(Element::Edge));
                selection::sync(app);
            }
            return;
        }
        // Delete Edges and Delete Points are one command; both send the picked edges and points
        // (not the ends of the picked edges).
        let deleting = matches!(tool, "delete_edges" | "delete_points");
        let tool = if deleting { "delete_edges" } else { tool };
        let vertices: Vec<_> = if deleting {
            app.forms_prototype.elements.iter().filter_map(|e| if let Element::Vertex(v) = e { Some(*v) } else { None }).collect()
        } else if matches!(tool, "crease" | "uncrease") && !edges.is_empty() {
            Vec::new()
        } else {
            app.forms_prototype.selected.iter().copied().collect()
        };
        let distance = match tool {
            "extrude_faces" | "extrude_edges" => number(app, &app.forms_prototype.controls.distance, Kind::Length),
            "crease" => number(app, &app.forms_prototype.controls.sharpness, Kind::Unitless),
            _ => Some(0.0),
        };
        if let Some(distance) = distance {
            if matches!(tool, "extrude_faces" | "extrude_edges") {
                let dirs = match basis(app) {
                    Ok(dirs) => dirs,
                    Err(key) => {
                        app.set_status(app.tr_by_id(key).to_owned(), true);
                        return;
                    }
                };
                let direction = app.forms_prototype.axis.vector(constraint_axes(app, dirs)).unwrap_or(dirs[2]);
                let d = solidcraft_kernel::form_maths::translate(Vec3::ZERO, direction, distance);
                // Numeric extrusion has the same evaluated-surface displacement
                // contract as dragging. Keep legacy raw topology commands intact.
                let (faces, edges) = if tool == "extrude_faces" { (faces, Vec::new()) } else { (Vec::new(), edges) };
                finish::command(
                    app,
                    ui.ctx(),
                    "form.prototype.extrude_drag",
                    json!({"faces":faces,"edges":edges,"displacement":[d.x,d.y,d.z],"surface":!cage::on(app),"checkpoint":true}),
                );
                return;
            }
            let params = json!({"tool":tool,"faces":faces,"edges":edges,"vertices":vertices,"distance":distance});
            if matches!(tool, "crease" | "uncrease") && app.session.forms_prototype.as_ref().is_some_and(|form| form.hierarchy.is_some()) {
                finish::command(app, ui.ctx(), "form.prototype.topology", params);
                return;
            }
            if run(app, "form.prototype.topology", params) {
                app.forms_prototype.selected.clear();
                app.forms_prototype.elements.clear();
                app.forms_prototype.pivot = None;
            }
        } else {
            app.set_status(tr!(app, "forms.prototype.invalid_number").to_owned(), true);
        }
    }
}
pub(super) fn project(app: &mut SolveApp, ui: &mut egui::Ui) {
    let label = tr!(app, "forms.prototype.projection_direction").to_owned();
    let options: [String; 5] =
        ["forms.prototype.best_fit", "forms.prototype.x", "forms.prototype.y", "forms.prototype.z", "forms.prototype.oriented_normal"]
            .map(|s| app.tr_by_id(s).to_owned());
    crate::ui_kit::choice_row(
        ui,
        &label,
        "forms_projection_direction",
        &mut app.forms_prototype.controls.projection_direction,
        &options.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let label = tr!(app, "forms.prototype.projection_controls").to_owned();
    crate::ui_kit::checkbox(ui, &label, &mut app.forms_prototype.controls.projection_controls);
    let mut action = None;
    ui.horizontal(|ui| {
        for (label, handle, mode) in [
            (tr!(app, "forms.prototype.flatten"), "forms_flatten", tool_panel::Mode::Flatten),
            (tr!(app, "forms.prototype.straighten"), "forms_straighten", tool_panel::Mode::Straighten),
            (tr!(app, "forms.smooth.smooth"), "forms_smooth", tool_panel::Mode::Smooth),
        ] {
            let r = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal);
            crate::scenario::publish_handle(handle, r.rect.center());
            if r.clicked() {
                action = Some(mode);
            }
        }
    });
    ui.horizontal(|ui| {
        for (label, handle, mode) in [
            (tr!(app, "forms.pull.pull_button"), "forms_pull", tool_panel::Mode::Pull),
            (tr!(app, "forms.interpolate.interpolate"), "forms_interpolate", tool_panel::Mode::Interpolate),
        ] {
            let r = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal);
            crate::scenario::publish_handle(handle, r.rect.center());
            if r.clicked() {
                action = Some(mode);
            }
        }
    });
    // Wrapped: in some languages the two do not fit beside each other.
    ui.horizontal_wrapped(|ui| {
        for (label, handle, mode) in [
            (tr!(app, "forms.edit_curve.button"), "forms_edit_curve", tool_panel::Mode::EditCurve),
            (tr!(app, "forms.fit_circle.button"), "forms_fit_circle", tool_panel::Mode::FitCircle),
        ] {
            let r = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal);
            crate::scenario::publish_handle(handle, r.rect.center());
            if r.clicked() {
                action = Some(mode);
            }
        }
    });
    if let Some(mode) = action {
        tool_panel::start(app, mode);
    }
}
pub(super) fn projection_settings(app: &SolveApp) -> (usize, bool) {
    (app.forms_prototype.controls.projection_direction, app.forms_prototype.controls.projection_controls)
}
/// The boolean the Form finishes with, as an index into [`OPERATIONS`]. New Component makes new
/// bodies, so previews take it as New Body.
pub(super) fn operation(app: &SolveApp) -> usize {
    match app.forms_prototype.controls.operation {
        NEW_COMPONENT => 0,
        operation => operation,
    }
}
pub(super) fn commit_params(app: &SolveApp) -> Result<serde_json::Value, String> {
    let fields = &app.forms_prototype.controls;
    let tolerance = tolerance(app).ok_or_else(|| tr!(app, "forms.prototype.invalid_tolerance").to_owned())?;
    if app.session.forms_prototype.as_ref().is_some_and(|f| f.profile.is_some()) {
        return Ok(json!({"tolerance":tolerance}));
    }
    let operation = OPERATIONS.get(fields.operation).copied().unwrap_or("new");
    let mut params = json!({"tolerance":tolerance,"operation":operation});
    let started = app.session.forms_prototype.as_ref().and_then(|f| f.editing_feature).and_then(|id| app.session.doc.component_started_by(id));
    if let Some(map) = params.as_object_mut() {
        let name = fields.component_name.trim();
        if fields.operation == NEW_COMPONENT {
            if !name.is_empty() {
                map.insert("component_name".into(), json!(name));
            }
        } else if started.is_some() {
            map.insert("new_component".into(), json!(false));
        }
    }
    Ok(params)
}
pub(super) fn finish_params(app: &mut SolveApp) -> Result<serde_json::Value, String> {
    let mut params = commit_params(app)?;
    let tolerance = app.forms_prototype.controls.tolerance.clone();
    app.session.execute("form.prototype.finish_options", &json!({"tolerance":tolerance})).map_err(|error| error.to_string())?;
    // Preview/export need a numeric tolerance. Finish retains its validated
    // authored expression through the editor's durable finish options.
    if let Some(params) = params.as_object_mut() {
        params.remove("tolerance");
    }
    Ok(params)
}
fn transform(app: &mut SolveApp, ctx: &egui::Context) {
    let fields = &app.forms_prototype.controls;
    let (Some(t), Some(r), Some(s)) =
        (array(app, &fields.translation, Kind::Length), array(app, &fields.rotation, Kind::Angle), array(app, &fields.scale, Kind::Unitless))
    else {
        app.set_status(tr!(app, "forms.prototype.invalid_number").to_owned(), true);
        return;
    };
    if t.iter().chain(&r).chain(&s).any(|v| !v.is_finite()) || s.iter().any(|v| *v <= 0.0) {
        app.set_status(tr!(app, "forms.prototype.invalid_number").to_owned(), true);
        return;
    }
    let Some(triad) = triad(app) else {
        return;
    };
    let dirs = match basis(app) {
        Ok(dirs) => dirs,
        Err(key) => {
            app.set_status(app.tr_by_id(key).to_owned(), true);
            return;
        }
    };
    let center = triad.center;
    let targets = match soft_selection::targets(app, false) {
        Ok(targets) => targets,
        Err(error) => {
            app.set_status(error, true);
            return;
        }
    };
    // A distance that names a parameter is kept. Any turn or scale beside it is made first, about
    // the same centre, as one transform makes them.
    let kept = keeps_expressions(app);
    if kept && r.iter().all(|v| *v == 0.0) && s.iter().all(|v| *v == 1.0) {
        move_by_expressions(app, targets, dirs, None);
        return;
    }
    let t = if kept { [0.0; 3] } else { t };
    let positions: Option<Vec<_>> = targets
        .points
        .iter()
        .zip(&targets.weights)
        .map(|(&point, &weight)| solidcraft_kernel::form_maths::numeric(point, center, dirs, t, r, s, weight).map(|p| [p.x, p.y, p.z]))
        .collect();
    let Some(positions) = positions else {
        app.set_status(tr!(app, "forms.prototype.invalid_number").to_owned(), true);
        return;
    };
    if kept {
        move_by_expressions(app, targets, dirs, Some(positions));
        return;
    }
    let command = if targets.control { "form.prototype.set_vertices" } else { "form.prototype.set_surface_vertices" };
    let params = json!({"vertices":targets.indices,"positions":positions});
    if app.session.forms_prototype.as_ref().is_some_and(|form| form.needs_fitted_transform()) {
        #[cfg(not(target_arch = "wasm32"))]
        finish::command(app, ctx, command, params);
        #[cfg(target_arch = "wasm32")]
        transform_job::one_shot(app, ctx, if targets.control { FormTargetSpace::Control } else { FormTargetSpace::Surface }, params);
    } else {
        run(app, command, params);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    #[test]
    fn symmetry_row_names_only_the_forms_own_planes() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","segments":[2,1,1],"levels":0})).unwrap();
        let choice = |app: &SolveApp| symmetry_choice(app.session.forms_prototype.as_ref().and_then(|f| f.symmetry.as_ref()));
        assert_eq!(choice(&app), 0);
        app.run("form.prototype.make_symmetric", json!({"axis":1})).unwrap();
        assert_eq!(choice(&app), 2);
        // A plane at x = 5 has the YZ normal but is not the Form's YZ plane.
        app.run("form.prototype.make_symmetric", json!({"plane":{"origin":[5,0,0],"normal":[1,0,0]}})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().symmetry.as_ref().map(|s| (s.axis, s.origin)), Some((0, 5.0)));
        assert_eq!(choice(&app), OTHER_SYMMETRY);
        app.run("form.prototype.make_circular", json!({"axis":0,"sectors":2})).unwrap();
        assert_eq!(choice(&app), OTHER_SYMMETRY);
    }

    #[test]
    fn undo_and_redo_of_an_independent_form_show_the_finish_operation_they_bring_back() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("solid.box", json!({"length":10,"width":10,"height":2,"body_name":"Support","operation":"new"})).unwrap();
        let body = app.session.model.state().bodies[0].body.clone();
        let top = (0..body.face_count()).find(|&i| body.planar_face(i).is_some_and(|p| p.normal().z > 0.99)).unwrap();
        app.run("form.prototype.create", json!({"primitive":"box","size":4})).unwrap();
        app.run("form.prototype.finish_options", json!({"operation":"cut"})).unwrap();
        let operation = |app: &SolveApp| commit_params(app).unwrap()["operation"].clone();
        assert_eq!(operation(&app), "cut");
        app.run("form.surface", json!({"body":"Support","face":top,"segments":[2,2]})).unwrap();
        app.run("form.prototype.detach_surface", json!({})).unwrap();
        assert_eq!(operation(&app), "new");
        for _ in 0..2 {
            app.run("edit.undo", json!({})).unwrap();
        }
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().parameters.kind, "box");
        assert_eq!(operation(&app), "cut");
        for _ in 0..2 {
            app.run("edit.redo", json!({})).unwrap();
        }
        assert_eq!(operation(&app), "new");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn desktop_cap_numeric_transforms_use_the_command_worker_and_preserve_selection() {
        for mode in ["move", "rotate", "axis", "plane", "uniform"] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            let cap = super::super::tests::create_capped_form(&mut app);
            let source = app.session.forms_prototype.as_ref().unwrap().definition();
            let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].as_u64().unwrap();
            let center = triad(&app).unwrap().center;
            let targets = soft_selection::targets(&app, false).unwrap();
            match mode {
                "move" => app.forms_prototype.controls.translation[2] = "0.15 mm".into(),
                "rotate" => app.forms_prototype.controls.rotation[2] = "5 deg".into(),
                "axis" => app.forms_prototype.controls.scale[0] = "1.05".into(),
                "plane" => app.forms_prototype.controls.scale = ["1.05".into(), "0.95".into(), "1".into()],
                _ => app.forms_prototype.controls.scale = ["1.05".into(), "1.05".into(), "1.05".into()],
            }
            let expected: Vec<_> = targets
                .points
                .iter()
                .map(|&point| {
                    let delta = point - center;
                    match mode {
                        "move" => point + Vec3::Z * 0.15,
                        "rotate" => {
                            let (sin, cos) = 5.0f64.to_radians().det_sin_cos();
                            center + Vec3::new(delta.x * cos - delta.y * sin, delta.x * sin + delta.y * cos, delta.z)
                        }
                        "axis" => center + Vec3::new(delta.x * 1.05, delta.y, delta.z),
                        "plane" => center + Vec3::new(delta.x * 1.05, delta.y * 0.95, delta.z),
                        _ => center + delta * 1.05,
                    }
                })
                .collect();
            let ctx = egui::Context::default();
            let mut draw = |events| {
                let _ = crate::test_support::frame(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| numeric(&mut app, ui),
                );
            };
            draw(Vec::new());
            let at = crate::scenario::handle_at("forms_apply_transform").unwrap();
            draw(crate::test_support::pointer(at, true));
            draw(crate::test_support::pointer(at, false));
            assert!(app.forms_prototype.pending.is_some(), "{mode}: {:?}", app.status);
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
            finish::flush_for_test(&mut app).unwrap();
            let form = app.session.forms_prototype.as_ref().unwrap();
            for (&id, point) in targets.indices.iter().zip(expected) {
                assert!(form.surface.vertices[id].dist(point) < 1e-5, "{mode}, {id}: {:?}", app.status);
            }
            assert_eq!(form.inspect()["undo"], undo + 1, "{mode}");
            assert!(form.hierarchy.as_ref().unwrap().is_quad_cap_face(cap));
            assert_eq!(app.forms_prototype.elements, BTreeSet::from([Element::Face(cap)]));
            app.run("form.prototype.undo", json!({})).unwrap();
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
        }
    }

    /// The Translation fields say mm, in an inch design too: beside a parameter of 1 in, a number
    /// without a unit is that many mm, in the field that names it and in the others. Where the unit
    /// can't be written in, the move is refused and nothing moves.
    #[test]
    fn a_number_beside_a_parameter_is_in_mm_in_an_inch_design() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.language = "en".into();
        app.run("document.units", json!({"units": "in"})).unwrap();
        app.run("parameters.add", json!({"name": "lean", "expression": "1 in"})).unwrap();
        app.run("parameters.add", json!({"name": "limit", "expression": "5 mm"})).unwrap();
        app.run("parameters.add", json!({"name": "n", "expression": "4", "unit": ""})).unwrap();
        app.run("solid.cylinder", json!({"radius": "10 mm", "height": "20 mm", "base": [0, 0, 0], "axis": "Z", "body_name": "Can"})).unwrap();
        app.run("form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true})).unwrap();
        crate::forms_prototype::opened(&mut app);
        let points = app.session.forms_prototype.as_ref().unwrap().control_positions();
        app.forms_prototype.selected = (0..points.len()).filter(|&id| (points[id].z - 20.0).abs() < 1e-9).collect();
        app.forms_prototype.elements = app.forms_prototype.selected.iter().copied().map(Element::Vertex).collect();
        let ctx = egui::Context::default();
        // Both read the same in mm and in inches while `lean` is 1 in, but not at every length.
        for unclear in ["max(lean, 1)", "if(gt(lean, 3), lean, 0 mm)", "if(gt(lean, limit), lean, if(gt(limit, 3), 0 mm, lean))"] {
            app.forms_prototype.controls.translation = [unclear.into(), "0".into(), "0".into()];
            transform(&mut app, &ctx);
            assert_eq!(app.status.as_ref().map(|s| s.0.as_str()), Some("Write a unit after each number, such as 1 mm."), "{unclear}");
            assert!(app.session.forms_prototype.as_ref().unwrap().driven.is_empty());
        }
        for (x, y, z) in [("lean + 1", "1 + 1", "0"), ("2 * lean", "3", "0"), ("max(lean, 1 mm)", "pow(2, 2) * lean", "n + 1")] {
            app.forms_prototype.controls.translation = [x.into(), y.into(), z.into()];
            transform(&mut app, &ctx);
            assert!(app.status.is_none(), "{x}: {:?}", app.status);
        }
        let moved: Vec<[f64; 3]> = app.session.forms_prototype.as_ref().unwrap().driven.iter().map(|d| d.value.into()).collect();
        for (got, want) in moved.iter().zip([[26.4, 2.0, 0.0], [50.8, 3.0, 0.0], [25.4, 101.6, 5.0]]) {
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?}, want {want:?}");
        }
        assert_eq!(moved.len(), 3);
    }

    /// Edit Face's card, a cylinder's side (radius 10, height 20) with the points round its top
    /// picked: a plain distance moves them and keeps nothing; a distance that names a parameter goes
    /// on as typed, with a scale made first in the same click, and is listed. Finish makes the
    /// frustum with its top of radius 15 pushed over by 1 mm and the parameter, and it follows.
    #[test]
    fn an_exact_move_of_edit_face_keeps_a_distance_that_names_a_parameter() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.language = "en".into();
        app.run("parameters.add", json!({"name": "lean", "expression": "2 mm"})).unwrap();
        app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"})).unwrap();
        app.run("form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true})).unwrap();
        crate::forms_prototype::opened(&mut app);
        let points = app.session.forms_prototype.as_ref().unwrap().control_positions();
        let top: Vec<usize> = points.iter().enumerate().filter(|(_, p)| (p.z - 20.0).abs() < 1e-9).map(|(id, _)| id).collect();
        let ctx = egui::Context::default();
        let apply = |app: &mut SolveApp, by: &str, scale: &str| {
            app.forms_prototype.selected = top.iter().copied().collect();
            app.forms_prototype.elements = top.iter().copied().map(Element::Vertex).collect();
            app.forms_prototype.controls.translation[0] = by.into();
            app.forms_prototype.controls.scale = [scale.into(), scale.into(), "1".into()];
            let mut draw = |events| {
                let _ = crate::test_support::frame(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| numeric(app, ui),
                );
            };
            draw(Vec::new());
            let at = crate::scenario::handle_at("forms_apply_transform").unwrap();
            draw(crate::test_support::pointer(at, true));
            draw(crate::test_support::pointer(at, false));
            draw(Vec::new());
        };
        apply(&mut app, "1", "1");
        assert!(app.status.is_none(), "{:?}", app.status);
        assert!(app.session.forms_prototype.as_ref().unwrap().driven.is_empty(), "a plain distance keeps no expression");
        // Past the cage's reach: the scale beside the distance is refused with it.
        app.run("parameters.change", json!({"name": "lean", "expression": "200000 mm"})).unwrap();
        let before = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        apply(&mut app, "lean", "1.5");
        assert!(app.status.is_some(), "a move out of reach is refused");
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().cage, before);
        app.run("parameters.change", json!({"name": "lean", "expression": "2 mm"})).unwrap();
        apply(&mut app, "lean", "1.5");
        assert!(app.status.is_none(), "{:?}", app.status);
        let driven = app.session.forms_prototype.as_ref().unwrap().driven.clone();
        assert_eq!(driven.iter().map(|d| d.by[0].as_str()).collect::<Vec<_>>(), ["lean"]);
        assert!(crate::scenario::handle_at("forms_kept_move").is_some(), "the kept move is listed");
        app.run("form.prototype.commit", json!({})).unwrap();
        let leans = |app: &SolveApp, lean: f64| {
            let state = app.session.model.state();
            let body = state.body("Can").unwrap();
            let mass = solidcraft_kernel::measure(&body.body).unwrap();
            // The height part t up is a circle of radius 10 + 5t, over by t times the push, whatever
            // the push: the volume is pi h (r^2 + r R + R^2) / 3, and the centroid is over by the
            // push times (the integral of t (10 + 5t)^2) / (that of (10 + 5t)^2) = 43 / 76.
            let frustum = std::f64::consts::PI * 20.0 * (100.0 + 150.0 + 225.0) / 3.0;
            let over = (1.0 + lean) * 43.0 / 76.0;
            assert!((mass.centroid.x - over).abs() < 1e-5, "lean {lean}: centroid x = {}, want {over}", mass.centroid.x);
            let volume = mass.volume;
            assert!((volume - frustum).abs() <= 1e-6 * frustum, "{volume}, want {frustum}");
        };
        leans(&app, 2.0);
        app.run("parameters.change", json!({"name": "lean", "expression": "5 mm"})).unwrap();
        leans(&app, 5.0);
    }

    /// Soft selection and a kept expression together: the points round a cylinder's top (radius 10,
    /// height 20) are pushed over by `lean`, those round its base, 20 mm of a 40 mm radius away, by
    /// half of it. Every section stays the circle, so the volume stays pi r^2 h and the centroid is
    /// over by three quarters of `lean`, also after `lean` changes.
    #[test]
    fn an_expression_with_soft_selection_keeps_each_points_share() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("parameters.add", json!({"name": "lean", "expression": "2 mm"})).unwrap();
        app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"})).unwrap();
        app.run("form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true})).unwrap();
        crate::forms_prototype::opened(&mut app);
        let points = app.session.forms_prototype.as_ref().unwrap().control_positions();
        app.forms_prototype.selected = (0..points.len()).filter(|&id| (points[id].z - 20.0).abs() < 1e-9).collect();
        app.forms_prototype.elements = app.forms_prototype.selected.iter().copied().map(Element::Vertex).collect();
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "40 mm".into();
        app.forms_prototype.soft.falloff = 1;
        app.forms_prototype.controls.translation[0] = "lean".into();
        transform(&mut app, &egui::Context::default());
        assert!(app.status.is_none(), "{:?}", app.status);
        let shares = app.session.forms_prototype.as_ref().unwrap().driven[0].shares.clone();
        assert_eq!(shares.len(), points.len());
        for (id, share) in shares {
            let want = if points[id].z > 10.0 { 1.0 } else { 0.5 };
            assert!((share - want).abs() < 1e-9, "point {id}: {share}, want {want}");
        }
        app.run("form.prototype.commit", json!({})).unwrap();
        for lean in [2.0, 6.0] {
            app.run("parameters.change", json!({"name": "lean", "expression": format!("{lean} mm")})).unwrap();
            let state = app.session.model.state();
            let mass = solidcraft_kernel::measure(&state.body("Can").unwrap().body).unwrap();
            let cylinder = std::f64::consts::PI * 100.0 * 20.0;
            assert!((mass.volume - cylinder).abs() <= 1e-6 * cylinder, "lean {lean}: {}", mass.volume);
            assert!((mass.centroid.x - 0.75 * lean).abs() < 1e-5, "lean {lean}: {}", mass.centroid.x);
        }
    }

    /// Edit Face on a cylinder's side: from one point of its top, growing to one of Row and Column
    /// picks the 8 points round the top, to the other the 2 points of the line down the side. Region
    /// needs two points, and picks the block between them.
    #[test]
    fn edit_face_points_grow_to_a_row_a_column_and_a_region() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.language = "en".into();
        app.run("solid.cylinder", json!({"radius": 10, "height": 20, "base": [0, 0, 0], "axis": "Z", "body_name": "Can"})).unwrap();
        app.run("form.edit_face", json!({"face": [10, 0, 10], "body": "Can", "freeform": true})).unwrap();
        crate::forms_prototype::opened(&mut app);
        let points = app.session.forms_prototype.as_ref().unwrap().control_positions();
        // The points of each end in order round the axis, and the point below another.
        let ring = |z: f64| {
            let mut ids: Vec<usize> = (0..points.len()).filter(|&id| (points[id].z - z).abs() < 1e-9).collect();
            ids.sort_by(|&a, &b| points[a].y.det_atan2(points[a].x).total_cmp(&points[b].y.det_atan2(points[b].x)));
            ids
        };
        let (top, base) = (ring(20.0), ring(0.0));
        assert_eq!((top.len(), base.len()), (8, 8));
        let ctx = egui::Context::default();
        let grown = |app: &mut SolveApp, from: &[usize], button: &str| {
            app.forms_prototype.elements = from.iter().copied().map(Element::Vertex).collect();
            app.forms_prototype.selected = from.iter().copied().collect();
            let mut draw = |events| {
                let _ = crate::test_support::frame(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(260.0, 700.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| super::super::panel::net_lines(app, ui),
                );
            };
            draw(Vec::new());
            let pos = crate::scenario::handle_at(button).unwrap();
            draw(crate::test_support::pointer(pos, true));
            draw(crate::test_support::pointer(pos, false));
            app.forms_prototype.selected.clone()
        };
        let set = |ids: &[usize]| ids.iter().copied().collect::<BTreeSet<usize>>();
        for k in 0..8 {
            let one = [top[k]];
            let (row, column) = (grown(&mut app, &one, "forms_select_row"), grown(&mut app, &one, "forms_select_column"));
            let side = set(&[top[k], base[k]]);
            assert!((row == set(&top) && column == side) || (row == side && column == set(&top)), "{k}: {row:?} {column:?}");
            assert_eq!(grown(&mut app, &one, "forms_select_region"), set(&one), "one point has no region");
            // A point of the top and one of the base two places on: the three lines from one to the
            // other, on both ends, never the long way round.
            let (next, last) = ((k + 1) % 8, (k + 2) % 8);
            let block = grown(&mut app, &[top[k], base[last]], "forms_select_region");
            assert_eq!(block, set(&[top[k], top[next], top[last], base[k], base[next], base[last]]), "{k}");
        }
    }

    fn click_topology(app: &mut SolveApp, ctx: &egui::Context, tool: &str) {
        let mut draw = |events| {
            let _ = crate::test_support::frame(
                ctx,
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 700.0))), events, ..Default::default() },
                |ui| topology(app, ui),
            );
        };
        draw(Vec::new());
        let pos = crate::scenario::handle_at(&format!("forms_topology_{tool}")).unwrap();
        draw(vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        ]);
        draw(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
    }

    #[test]
    fn uncrease_does_not_read_the_distance_field() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","segments":[1,1,1],"levels":0})).unwrap();
        let edge = app.session.forms_prototype.as_ref().unwrap().cage.edges().unwrap()[0];
        app.run("form.prototype.topology", json!({"tool":"crease","edges":[edge],"distance":2.0})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        assert!(!form.cage.edge_creases.is_empty());
        app.forms_prototype.elements.insert(Element::Edge(edge));
        app.forms_prototype.controls.distance = "2 mm".into();

        click_topology(&mut app, &egui::Context::default(), "uncrease");

        assert!(app.session.forms_prototype.as_ref().unwrap().cage.edge_creases.is_empty());
    }

    /// The button with a picked edge is in the scenario `forms_spin_edge`.
    #[test]
    fn spin_edge_keeps_the_turned_edges_selected_and_a_refusal_keeps_the_pick() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"plane","dimensions":[30,20,1],"segments":[3,2,1],"levels":0})).unwrap();
        let ctx = egui::Context::default();
        let cage = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let source = cage(&app);
        let place = |v: usize| [source.points[v].x.round() as i64, source.points[v].y.round() as i64];
        let edge = |from, to| {
            let ends = [from, to].map(|at| (0..source.points.len()).find(|&v| place(v) == at).unwrap());
            Element::Edge([ends[0].min(ends[1]), ends[0].max(ends[1])])
        };
        assert_eq!(tool_panel::topology_unavailable(&app, "spin_edge"), Some("forms.prototype.select_edges_for_tool"));
        let middle = edge([-5, 0], [5, 0]);
        app.forms_prototype.elements.insert(middle);
        selection::sync(&mut app);
        for turned in [edge([-5, -10], [5, 10]), edge([-5, 10], [5, -10]), middle] {
            click_topology(&mut app, &ctx, "spin_edge");
            assert_eq!((app.forms_prototype.elements.clone(), app.status.is_none()), (BTreeSet::from([turned]), true));
        }
        // Of two edges the active one stays the active one.
        app.forms_prototype.elements = BTreeSet::from([edge([-15, 0], [-5, 0]), edge([5, 0], [15, 0])]);
        app.forms_prototype.selection.active = Some(edge([5, 0], [15, 0]));
        selection::sync(&mut app);
        click_topology(&mut app, &ctx, "spin_edge");
        let right = edge([5, -10], [15, 10]);
        assert_eq!(app.forms_prototype.elements, BTreeSet::from([edge([-15, -10], [-5, 10]), right]));
        assert_eq!(selection::active(&app), Some(right));
        app.run("form.prototype.undo", json!({})).unwrap();
        // Two edges of one face are refused, and stay picked.
        let picked = BTreeSet::from([edge([-5, 0], [-5, 10]), edge([5, 0], [5, 10])]);
        app.forms_prototype.elements.clone_from(&picked);
        selection::sync(&mut app);
        let before = cage(&app);
        click_topology(&mut app, &ctx, "spin_edge");
        let status = format!("{:?}", app.status);
        assert!(status.contains("lie on one face"), "{status}");
        assert_eq!((cage(&app), app.forms_prototype.elements.clone()), (before, picked));
    }

    /// The Delete edges button on a picked loop is in the scenario `forms_delete_edges`.
    #[test]
    fn delete_points_takes_a_mixed_pick_and_delete_edges_sends_only_the_picked_edge() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.run("form.prototype.create", json!({"primitive":"box","dimensions":[40,20,20],"segments":[2,1,1],"levels":0})).unwrap();
        let source = app.session.forms_prototype.as_ref().unwrap().cage.clone();
        let middle: Vec<_> = (0..source.points.len()).filter(|&v| source.points[v].x == 0.0).collect();
        let seams: Vec<_> = source.edges().unwrap().into_iter().filter(|e| e.iter().all(|v| middle.contains(v))).collect();
        let (edges, points) = (Some("forms.prototype.select_edges_for_tool"), Some("forms.prototype.select_points_for_tool"));
        let reasons = |app: &SolveApp| ["delete_edges", "delete_points"].map(|tool| tool_panel::topology_unavailable(app, tool));
        assert_eq!(reasons(&app), [edges, points]);
        // Neither button reads the Distance field.
        app.forms_prototype.controls.distance.clear();
        // One picked edge sends that edge only, not its two ends as points: the cage then names the six-sided
        // face, where the two ends would have been refused for keeping three edges.
        let ctx = egui::Context::default();
        app.forms_prototype.elements.insert(Element::Edge(seams[0]));
        selection::sync(&mut app);
        assert_eq!(reasons(&app), [None, points]);
        click_topology(&mut app, &ctx, "delete_edges");
        let status = format!("{:?}", app.status);
        assert!(status.contains("6 sides"), "{status}");
        app.forms_prototype.elements.clear();
        app.forms_prototype.elements.extend(middle.iter().map(|&v| Element::Vertex(v)));
        assert_eq!(reasons(&app), [edges, None]);
        app.forms_prototype.elements.insert(Element::Edge(seams[0]));
        selection::sync(&mut app);
        click_topology(&mut app, &ctx, "delete_points");
        assert!(app.forms_prototype.elements.is_empty() && app.forms_prototype.selected.is_empty());
        let cage = &app.session.forms_prototype.as_ref().unwrap().cage;
        assert_eq!((cage.points.len(), cage.faces.len()), (8, 6), "{:?}", app.status);
        // On a refined Form both buttons work too: a seam that Insert Edge added goes by its edge, and by its
        // two ends, and gives the face back.
        app.run("form.prototype.insert_edge", json!({"face":0,"axis":0})).unwrap();
        let faces = |app: &SolveApp| app.session.forms_prototype.as_ref().unwrap().logical.faces.iter().filter(|face| !face.is_empty()).count();
        assert_eq!(faces(&app), 7);
        let seam = app.session.forms_prototype.as_ref().unwrap().hierarchy.as_ref().unwrap().seam_endpoints(0, 0).unwrap();
        app.forms_prototype.elements.insert(Element::Edge([seam[0].min(seam[1]), seam[0].max(seam[1])]));
        selection::sync(&mut app);
        assert_eq!(reasons(&app), [None, points]);
        click_topology(&mut app, &ctx, "delete_edges");
        assert_eq!(faces(&app), 6, "{:?}", app.status);
        app.run("form.prototype.undo", json!({})).unwrap();
        assert_eq!(faces(&app), 7);
        app.forms_prototype.elements.extend(seam.map(Element::Vertex));
        selection::sync(&mut app);
        assert_eq!(reasons(&app), [edges, None]);
        click_topology(&mut app, &ctx, "delete_points");
        assert_eq!(faces(&app), 6, "{:?}", app.status);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn opening_topology_keeps_the_panel_width_and_the_refined_fill_button_clickable() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.language = "en".into();
        app.run("form.prototype.create", json!({"primitive":"face","dimensions":[9,9,1],"segments":[3,3,1],"levels":0})).unwrap();
        app.run("form.prototype.refine", json!({"faces":[4],"counts":[2,2]})).unwrap();
        let f = app.session.forms_prototype.as_ref().unwrap();
        let leaf = f.hierarchy.as_ref().unwrap().leaves.iter().position(|leaf| leaf.active && leaf.root == 4).unwrap();
        app.run("form.prototype.topology", json!({"tool":"delete_faces","faces":[leaf]})).unwrap();
        let hole = app.session.forms_prototype.as_ref().unwrap().definition();
        let rims = solidcraft_engine::doc::forms::match_openings(&hole.cage, hole.hierarchy.as_ref()).unwrap();
        let rim = rims.iter().find(|rim| rim.len() == 4).unwrap();
        let edge = [rim[0].min(rim[1]), rim[0].max(rim[1])];
        app.forms_prototype.elements.insert(Element::Edge(edge));
        selection::sync(&mut app);
        assert!(tool_panel::topology_unavailable(&app, "fill_hole").is_none());
        // Topology is under the card's More.
        app.forms_prototype.more_open_by_default = true;

        let ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&ctx);
        let draw = |app: &mut SolveApp, events| {
            crate::scenario::clear_handles();
            let mut viewport = egui::Rect::NOTHING;
            let _ = crate::test_support::frame(
                &ctx,
                egui::RawInput {
                    // Tall enough that the whole Topology section is in view: with Form Extrude's
                    // button and Smooth's above it, Fill Hole lies near y = 1300, and a click past
                    // the window's bottom edge finds nothing.
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1400.0))),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    // The Form card's column at the right, as the shell places it; the view is
                    // what is left of it.
                    let column = egui::Rect::from_min_max(egui::pos2(1600.0 - 340.0, 0.0), egui::pos2(1600.0, 1150.0));
                    let mut card = ui.new_child(egui::UiBuilder::new().max_rect(column));
                    card.set_clip_rect(column);
                    panel::show(app, &mut card);
                    viewport = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(column.left(), 1150.0));
                },
            );
            viewport
        };
        draw(&mut app, Vec::new());
        let closed = draw(&mut app, Vec::new());
        let header = crate::scenario::handle_at("forms.prototype.topology_section").unwrap();
        draw(&mut app, crate::test_support::pointer(header, true));
        draw(&mut app, crate::test_support::pointer(header, false));
        let opened = draw(&mut app, Vec::new());
        assert!((opened.right() - closed.right()).abs() < 1.0, "opening Topology must keep the card's width");
        let actions: std::collections::BTreeMap<_, _> = crate::scenario::rects("forms_topology_").into_iter().collect();
        assert_eq!(actions.len(), 23);
        assert!(actions.values().all(|rect| rect.left() >= opened.right() - 1.0 && rect.right() <= 1600.0));
        let first_row = actions.values().next().unwrap().top();
        assert!(actions.values().any(|rect| (rect.top() - first_row).abs() > 1.0));

        let fill = crate::scenario::handle_at("forms_topology_fill_hole").unwrap();
        draw(&mut app, crate::test_support::pointer(fill, true));
        draw(&mut app, crate::test_support::pointer(fill, false));
        assert_eq!(tool_panel::inspect(&app)["mode"], "forms.prototype.fill_hole");
        tool_panel::cancel(&mut app);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), hole);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn numeric_extrude_face_buttons_target_evaluated_points_like_drag_with_one_undo() {
        for fixture in ["box", "face", "placed", "refined_mirror"] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            let primitive = if fixture == "box" { "box" } else { "face" };
            app.session
                .execute("form.prototype.create", &json!({"primitive":primitive,"dimensions":[16,12,10],"segments":[4,3,3],"levels":1}))
                .unwrap();
            if fixture == "placed" {
                app.session
                    .execute(
                        "form.prototype.transform",
                        &json!({"matrix":solidcraft_engine::doc::rigid(Vec3::new(11.0,-7.0,3.0),Vec3::ZERO,Vec3::Y,0.4)}),
                    )
                    .unwrap();
            }
            if fixture == "refined_mirror" {
                app.session.execute("form.prototype.symmetry", &json!({"axis":0})).unwrap();
                let root = {
                    let form = app.session.forms_prototype.as_ref().unwrap();
                    form.logical.faces.iter().position(|face| face.iter().all(|&v| form.logical.points[v].x >= 4.0)).unwrap()
                };
                app.session.execute("form.prototype.refine", &json!({"faces":[root],"counts":[2,2]})).unwrap();
            }
            let form = app.session.forms_prototype.as_ref().unwrap();
            let source = form.definition();
            let face = if fixture == "refined_mirror" {
                form.logical
                    .faces
                    .iter()
                    .enumerate()
                    .skip(source.hierarchy.as_ref().unwrap().base.faces.len())
                    .find(|(_, face)| !face.is_empty() && face.iter().all(|&v| form.logical.points[v].x > 3.5))
                    .map(|(id, _)| id)
                    .unwrap()
            } else {
                form.logical
                    .faces
                    .iter()
                    .enumerate()
                    .filter(|(_, face)| face.len() == 4)
                    .max_by(|(_, a), (_, b)| {
                        let center = |face: &&Vec<usize>| face.iter().map(|&i| form.surface.vertices[i].z).sum::<f64>() / 4.0;
                        center(a).total_cmp(&center(b))
                    })
                    .map(|(id, _)| id)
                    .unwrap()
            };
            let original: Vec<_> = form.logical.faces[face].iter().map(|&id| form.surface.vertices[id]).collect();
            let undo = form.inspect()["undo"].as_u64().unwrap();
            let mut drag = app.session.scratch();
            drag.execute("form.prototype.extrude_drag", &json!({"faces":[face],"displacement":[0,0,2],"surface":true,"checkpoint":true})).unwrap();
            app.forms_prototype.elements.insert(Element::Face(face));
            selection::sync(&mut app);
            app.forms_prototype.pivot = Some(Vec3::new(3.0, 4.0, 5.0));
            app.forms_prototype.axis = Axis::Z;
            app.forms_prototype.controls.distance = "0.2 cm".into();
            let before = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
            click_topology(&mut app, &egui::Context::default(), "extrude_faces");
            assert!(app.forms_prototype.pending.is_some(), "{fixture}: {:?}", app.status);
            assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), before, "queued work cannot author a partial source");
            finish::flush_for_test(&mut app).unwrap();
            let form = app.session.forms_prototype.as_ref().unwrap();
            assert_eq!(form.definition(), drag.forms_prototype.as_ref().unwrap().definition(), "{fixture}: numeric/drag parity");
            assert!(!form.has_tool_preview(), "one-shot extrusion must not leave an Apply/Cancel preview open");
            assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
            for (&id, original) in form.logical.faces[face].iter().zip(original) {
                assert!(form.surface.vertices[id].dist(original + Vec3::Z * 2.0) < 1e-6, "{fixture}: cap must move evaluated2mm");
            }
            if let Some(symmetry) = &form.symmetry {
                symmetry.validate_reflection(&form.cage).unwrap();
            }
            let extruded = form.definition();
            assert!(app.forms_prototype.elements.is_empty());
            assert!(app.forms_prototype.selected.is_empty());
            assert!(app.forms_prototype.pivot.is_none());
            app.session.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
            app.session.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), extruded);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn numeric_edge_buttons_use_evaluated_boundary_and_trim_rim_targets() {
        for trimmed in [false, true] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
            let edge = if trimmed {
                app.session.execute("form.prototype.refine", &json!({"faces":[5],"counts":[2,2]})).unwrap();
                let old = app.session.forms_prototype.as_ref().unwrap().logical.faces[16].clone();
                app.session.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[16]})).unwrap();
                let form = app.session.forms_prototype.as_ref().unwrap();
                let h = form.hierarchy.as_ref().unwrap();
                old.iter()
                    .copied()
                    .zip(old.iter().copied().cycle().skip(1))
                    .take(old.len())
                    .find_map(|(a, b)| h.trim_attachments(&[[a, b]]).ok()?.into_iter().find(|t| t.root == 5).map(|t| t.edge))
                    .unwrap()
            } else {
                let ring = app.session.forms_prototype.as_ref().unwrap().cage.boundary_loops().unwrap().remove(0);
                [ring[0], ring[1]]
            };
            let edge = [edge[0].min(edge[1]), edge[0].max(edge[1])];
            let form = app.session.forms_prototype.as_ref().unwrap();
            let source = form.definition();
            let undo = form.inspect()["undo"].as_u64().unwrap();
            let original = form.surface.vertices.clone();
            let mut drag = app.session.scratch();
            drag.execute("form.prototype.extrude_drag", &json!({"edges":[edge],"displacement":[0,0,2],"surface":true})).unwrap();
            app.forms_prototype.elements.insert(Element::Edge(edge));
            selection::sync(&mut app);
            app.forms_prototype.axis = Axis::Z;
            app.forms_prototype.controls.distance = "2 mm".into();
            click_topology(&mut app, &egui::Context::default(), "extrude_edges");
            finish::flush_for_test(&mut app).unwrap();
            let form = app.session.forms_prototype.as_ref().unwrap();
            assert_eq!(form.definition(), drag.forms_prototype.as_ref().unwrap().definition(), "trimmed={trimmed}: {:?}", app.status);
            let wall = form.logical.faces.last().unwrap();
            for (old, new) in [(wall[0], wall[3]), (wall[1], wall[2])] {
                assert!(form.surface.vertices[new].dist(original[old] + Vec3::Z * 2.0) < 1e-6);
            }
            assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
            let extruded = form.definition();
            app.session.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), source);
            app.session.execute("form.prototype.redo", &json!({})).unwrap();
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), extruded);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn numeric_extrusion_invalid_distance_and_interior_edges_keep_source_selection_and_pivot() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":1})).unwrap();
        let face = app.session.forms_prototype.as_ref().unwrap().logical.faces[5].clone();
        app.forms_prototype.elements.insert(Element::Face(5));
        selection::sync(&mut app);
        app.forms_prototype.pivot = Some(Vec3::new(3.0, 4.0, 5.0));
        app.forms_prototype.controls.distance = "invalid distance".into();
        let source = solidcraft_engine::recovery::capture_bytes(&app.session).unwrap();
        let selected = app.forms_prototype.selected.clone();
        let elements = app.forms_prototype.elements.clone();
        let pivot = app.forms_prototype.pivot;
        click_topology(&mut app, &egui::Context::default(), "extrude_faces");
        assert!(app.forms_prototype.pending.is_none());
        assert!(app.status.as_ref().is_some_and(|(_, _, error)| *error));
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), source);
        assert_eq!(app.forms_prototype.selected, selected);
        assert_eq!(app.forms_prototype.elements, elements);
        assert_eq!(app.forms_prototype.pivot, pivot);
        app.forms_prototype.elements = BTreeSet::from([Element::Edge([face[0].min(face[1]), face[0].max(face[1])])]);
        selection::sync(&mut app);
        app.forms_prototype.controls.distance = "2 mm".into();
        let selected = app.forms_prototype.selected.clone();
        let elements = app.forms_prototype.elements.clone();
        click_topology(&mut app, &egui::Context::default(), "extrude_edges");
        assert!(app.forms_prototype.pending.is_some());
        finish::flush_for_test(&mut app).unwrap();
        assert!(app.status.as_ref().is_some_and(|(_, _, error)| *error));
        assert_eq!(solidcraft_engine::recovery::capture_bytes(&app.session).unwrap(), source);
        assert_eq!(app.forms_prototype.selected, selected);
        assert_eq!(app.forms_prototype.elements, elements);
        assert_eq!(app.forms_prototype.pivot, pivot);
    }

    #[test]
    fn closure_cache_tracks_the_live_tool_candidate_and_cancel_without_changing_source_history() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        assert_eq!(source_closed(&app), Some(false));
        assert_eq!(app.forms_prototype.controls.closure_scans.get(), 1);
        app.session.execute("form.prototype.tool.begin", &json!({})).unwrap();
        app.session.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"thicken","distance":1}})).unwrap();
        assert_eq!(source_closed(&app), Some(true), "the accepted editor's open source cannot stand in for the live closed candidate");
        assert_eq!(app.forms_prototype.controls.closure_scans.get(), 2);
        app.session.execute("form.prototype.tool.cancel", &json!({})).unwrap();
        assert_eq!(source_closed(&app), Some(false));
        assert_eq!(app.forms_prototype.controls.closure_scans.get(), 3);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
    }
    #[test]
    fn repeated_topology_eligibility_reuses_exact_closure_and_invalidates_after_source_history_or_replacement() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"segments":[1,1,1],"levels":0})).unwrap();
        let before = app.session.forms_prototype.as_ref().unwrap().inspect();
        for _ in 0..20 {
            assert_eq!(tool_panel::topology_unavailable(&app, "thicken"), Some("forms.prototype.open_surface_required"));
            assert_eq!(tool_panel::topology_unavailable(&app, "unweld"), Some("forms.prototype.unweld_seam_required"));
        }
        assert_eq!(app.forms_prototype.controls.closure_scans.get(), 1);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect(), before);
        app.session.execute("form.prototype.close", &json!({})).unwrap();
        app.session.execute("form.prototype.create", &json!({"primitive":"face","segments":[1,1,1],"levels":0})).unwrap();
        assert!(tool_panel::topology_unavailable(&app, "thicken").is_none());
        assert_eq!(app.forms_prototype.controls.closure_scans.get(), 2, "a replacement Form can have the same public revision");
        let point = app.session.forms_prototype.as_ref().unwrap().cage.points[0] + Vec3::Z;
        app.session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[point.x,point.y,point.z]]})).unwrap();
        assert!(tool_panel::topology_unavailable(&app, "thicken").is_none());
        assert_eq!(app.forms_prototype.controls.closure_scans.get(), 3);
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert!(tool_panel::topology_unavailable(&app, "thicken").is_none());
        assert_eq!(app.forms_prototype.controls.closure_scans.get(), 4);
        app.session.execute("form.prototype.close", &json!({})).unwrap();
        app.session.execute("form.prototype.create", &json!({"segments":[1,1,1],"levels":0})).unwrap();
        assert_eq!(tool_panel::topology_unavailable(&app, "thicken"), Some("forms.prototype.open_surface_required"));
        assert_eq!(app.forms_prototype.controls.closure_scans.get(), 5);
    }
    #[test]
    fn topology_entry_reasons_follow_the_selection_without_blocking_whole_form_tools() {
        let mut app = SolveApp::new(Default::default(), Default::default());
        assert_eq!(tool_panel::topology_unavailable(&app, "thicken"), Some("forms.prototype.active_form_required"));
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[4,6,1],"segments":[1,1,1],"levels":1})).unwrap();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        for tool in ["extrude_faces", "delete_faces", "subdivide", "erase_and_fill"] {
            assert_eq!(tool_panel::topology_unavailable(&app, tool), Some("forms.prototype.select_faces_for_tool"), "{tool}");
        }
        assert_eq!(tool_panel::topology_unavailable(&app, "extrude_edges"), Some("forms.prototype.select_boundary_edges_for_tool"));
        for tool in ["thicken", "fill_hole", "match", "bridge"] {
            assert!(tool_panel::topology_unavailable(&app, tool).is_none(), "{tool} can choose its inputs after entry");
        }
        app.forms_prototype.elements.insert(Element::Face(0));
        selection::sync(&mut app);
        for tool in ["extrude_faces", "delete_faces", "subdivide", "erase_and_fill"] {
            assert!(tool_panel::topology_unavailable(&app, tool).is_none(), "{tool}");
        }
        let face = &before.cage.faces[0];
        app.forms_prototype.elements.clear();
        app.forms_prototype.elements.insert(Element::Edge([face[0].min(face[1]), face[0].max(face[1])]));
        selection::sync(&mut app);
        assert!(tool_panel::topology_unavailable(&app, "extrude_edges").is_none());
        assert_eq!(tool_panel::topology_unavailable(&app, "extrude_faces"), Some("forms.prototype.select_faces_for_tool"));
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], 0);
        assert!(app.session.doc.features.is_empty());
    }
    #[test]
    fn plane_alias_and_programmatic_parameters_keep_the_primitive_and_numeric_controls_in_sync() {
        for kind in ["plane", "face", "tube"] {
            let mut app = SolveApp::new(Default::default(), Default::default());
            app.run("form.prototype.create", json!({"primitive":kind,"dimensions":[8,8,6],"segments":[4,2,1],"radii":[4,2],"levels":1})).unwrap();
            assert_eq!(app.forms_prototype.primitive, if kind == "tube" { 7 } else { 5 }, "{kind} must select its own displayed primitive");
            let before = app.session.forms_prototype.as_ref().unwrap().inspect();
            let original = (
                app.forms_prototype.controls.dimensions.clone(),
                app.forms_prototype.controls.segments.clone(),
                app.forms_prototype.controls.radii.clone(),
            );
            app.run("form.prototype.parameters", json!({"dimensions":[12,10,9],"segments":[6,3,1],"radii":[6,3]})).unwrap();
            let form = app.session.forms_prototype.as_ref().unwrap();
            let updated = form.inspect();
            assert_eq!(form.parameters.kind, kind, "display synchronization must not rewrite the authored alias");
            let expected = (
                form.parameters.dimensions.map(|v| format!("{v:.4}")),
                form.parameters.segments.map(|v| v.to_string()),
                form.parameters.radii.map(|v| v.to_string()),
            );
            assert_ne!(expected, original);
            assert_eq!(
                (
                    app.forms_prototype.controls.dimensions.clone(),
                    app.forms_prototype.controls.segments.clone(),
                    app.forms_prototype.controls.radii.clone()
                ),
                expected
            );
            for (command, source, fields) in [("form.prototype.undo", &before, &original), ("form.prototype.redo", &updated, &expected)] {
                app.run(command, json!({})).unwrap();
                // History counters change; the authored primitive and its parameters must return exactly.
                let form = app.session.forms_prototype.as_ref().unwrap();
                assert_eq!(form.inspect()["parameters"], source["parameters"]);
                assert_eq!(form.parameters.kind, kind);
                assert_eq!(app.forms_prototype.primitive, if kind == "tube" { 7 } else { 5 });
                assert_eq!(
                    (&app.forms_prototype.controls.dimensions, &app.forms_prototype.controls.segments, &app.forms_prototype.controls.radii),
                    (&fields.0, &fields.1, &fields.2)
                );
            }
        }
    }
}

#[cfg(test)]
mod soft_transform_tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn plane() -> SolveApp {
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.session.execute("form.prototype.create", &json!({"primitive":"face","dimensions":[20,20,1],"segments":[4,4,1],"levels":0})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let seed = form.surface.vertices.iter().enumerate().min_by(|(_, a), (_, b)| a.len2().total_cmp(&b.len2())).unwrap().0;
        app.forms_prototype.selected.insert(seed);
        app.forms_prototype.elements.insert(Element::Vertex(seed));
        app.forms_prototype.soft.enabled = true;
        app.forms_prototype.soft.radius = "9 mm".into();
        app.forms_prototype.controls.translation = ["0".into(), "0".into(), "2 mm".into()];
        app
    }

    #[test]
    fn numeric_soft_translation_keeps_logical_selection_and_one_undo_checkpoint() {
        let mut app = plane();
        app.session.execute("form.prototype.refine", &json!({"faces":[0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15],"counts":[2,2]})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let selected = app.forms_prototype.selected.clone();
        let elements = app.forms_prototype.elements.clone();
        let targets = soft_selection::targets(&app, false).unwrap();
        assert!(targets.weights.iter().any(|&w| w > 0.0 && w < 1.0));
        assert!(targets.weights.contains(&1.0));
        transform(&mut app, &egui::Context::default());
        let form = app.session.forms_prototype.as_ref().unwrap();
        for ((&id, &p), &weight) in targets.indices.iter().zip(&targets.points).zip(&targets.weights) {
            assert!(form.surface.vertices[id].dist(p + Vec3::Z * (2.0 * weight)) < 1e-6);
        }
        assert!(form.hierarchy.is_some());
        assert_eq!(form.hierarchy.as_ref().unwrap().leaves, before.hierarchy.as_ref().unwrap().leaves);
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        assert_eq!(app.forms_prototype.selected, selected);
        assert_eq!(app.forms_prototype.elements, elements);
        let after = form.definition();
        assert_ne!(before, after);
        assert!(app.session.doc.features.is_empty());
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        app.session.execute("form.prototype.redo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), after);
    }

    #[test]
    fn soft_sculpt_on_a_trimmed_form_keeps_skin_weights_and_refuses_wall_rim_targets() {
        let mut app = plane();
        app.session.execute("form.prototype.refine", &json!({"faces":[5],"counts":[2,2]})).unwrap();
        let child = app.session.forms_prototype.as_ref().unwrap().logical.faces[16].clone();
        app.session.execute("form.prototype.topology", &json!({"tool":"delete_faces","faces":[16]})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let hierarchy = form.hierarchy.as_ref().unwrap();
        let edge = child
            .iter()
            .zip(child.iter().cycle().skip(1))
            .take(child.len())
            .find_map(|(&a, &b)| hierarchy.trim_attachments(&[[a, b]]).ok()?.into_iter().find(|t| t.root == 5).map(|t| t.edge))
            .unwrap();
        let attachment = form.surface.vertices[edge[0]];
        let seed = form
            .logical
            .faces
            .iter()
            .flatten()
            .copied()
            .filter(|&id| form.selectable_control(id))
            .max_by(|&a, &b| form.surface.vertices[a].dist(attachment).total_cmp(&form.surface.vertices[b].dist(attachment)))
            .unwrap();
        app.forms_prototype.selected = BTreeSet::from([seed]);
        app.forms_prototype.elements = BTreeSet::from([Element::Vertex(seed)]);
        app.forms_prototype.soft.radius = "7.5 mm".into();
        let original = soft_selection::targets(&app, false).unwrap();
        assert!(original.weights.iter().any(|&w| w > 0.0 && w < 1.0));

        app.session.execute("form.prototype.extrude_drag", &json!({"edges":[edge],"displacement":[0,0,2]})).unwrap();
        let form = app.session.forms_prototype.as_ref().unwrap();
        let before = form.definition();
        let undo = form.inspect()["undo"].as_u64().unwrap();
        let rim = form.extruded_edges()[0];
        let targets = soft_selection::targets(&app, false).unwrap();
        assert_eq!(targets.influence, original.influence);
        transform(&mut app, &egui::Context::default());
        let form = app.session.forms_prototype.as_ref().unwrap();
        for ((&id, &p), &w) in targets.indices.iter().zip(&targets.points).zip(&targets.weights) {
            assert!(form.surface.vertices[id].dist(p + Vec3::Z * (2.0 * w)) < 1e-6);
        }
        assert_eq!(form.inspect()["undo"].as_u64(), Some(undo + 1));
        assert_eq!(
            form.hierarchy.as_ref().unwrap().validated_trim_wall().unwrap(),
            before.hierarchy.as_ref().unwrap().validated_trim_wall().unwrap()
        );
        app.session.execute("form.prototype.undo", &json!({})).unwrap();
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);

        for (point, radius) in [(seed, "100 mm"), (rim[0], "0.1 mm"), (rim[1], "0.1 mm")] {
            app.forms_prototype.selected = BTreeSet::from([point]);
            app.forms_prototype.elements = BTreeSet::from([Element::Vertex(point)]);
            app.forms_prototype.soft.radius = radius.into();
            assert_eq!(soft_selection::targets(&app, false).err().as_deref(), Some(solidcraft_ui_text::tr_by_id("forms.soft.trim_wall")));
            transform(&mut app, &egui::Context::default());
            let form = app.session.forms_prototype.as_ref().unwrap();
            assert_eq!(form.definition(), before);
            assert_eq!(form.inspect()["undo"].as_u64(), Some(undo));
            assert_eq!(app.forms_prototype.elements, BTreeSet::from([Element::Vertex(point)]));
        }
    }

    #[test]
    fn invalid_soft_numeric_edit_is_atomic_and_disabled_soft_preserves_sharp_editing() {
        let mut app = plane();
        app.forms_prototype.soft.radius = "-1 mm".into();
        let before = app.session.forms_prototype.as_ref().unwrap().definition();
        let undo = app.session.forms_prototype.as_ref().unwrap().inspect()["undo"].clone();
        transform(&mut app, &egui::Context::default());
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        assert_eq!(app.session.forms_prototype.as_ref().unwrap().inspect()["undo"], undo);
        app.forms_prototype.soft.enabled = false;
        let seed = *app.forms_prototype.selected.first().unwrap();
        let p = app.session.forms_prototype.as_ref().unwrap().surface.vertices[seed];
        transform(&mut app, &egui::Context::default());
        assert!(app.session.forms_prototype.as_ref().unwrap().surface.vertices[seed].dist(p + Vec3::Z * 2.0) < 1e-6);
    }

    /// The point of the 5 mm grid of [`plane`] on the X axis at `x`.
    fn on_axis(app: &SolveApp, x: f64) -> usize {
        let points = &app.session.forms_prototype.as_ref().unwrap().cage.points;
        points.iter().position(|p| p.dist(Vec3::X * x) < 1e-9).unwrap()
    }
    /// A numeric edit of [`plane`], also refined, while the point at x = 5 is frozen: the frozen control stays
    /// and the surface at each other point given by its `x` lands on its target.
    fn check_frozen_transform(setup: impl Fn(&mut SolveApp), expected: &[(f64, Vec3)]) {
        for refined in [false, true] {
            let mut app = plane();
            if refined {
                let faces: Vec<_> = (0..16).collect();
                app.session.execute("form.prototype.refine", &json!({"faces":faces,"counts":[2,2]})).unwrap();
            }
            app.forms_prototype.pivot = Some(Vec3::ZERO);
            app.forms_prototype.orientation = 0;
            app.forms_prototype.controls.translation = ["0".into(), "0".into(), "0".into()];
            setup(&mut app);
            let ids: Vec<_> = expected.iter().map(|&(x, _)| on_axis(&app, x)).collect();
            let frozen = on_axis(&app, 5.0);
            app.session.execute("form.prototype.freeze", &json!({"vertices":[frozen]})).unwrap();
            let before = app.session.forms_prototype.as_ref().unwrap().cage.points[frozen];
            transform(&mut app, &egui::Context::default());
            let form = app.session.forms_prototype.as_ref().unwrap();
            // A refined Form holds it through a solve, which rounds.
            let moved = form.cage.points[frozen].dist(before);
            assert!(moved <= if refined { 1e-12 } else { 0.0 }, "refined={refined}: {moved}");
            for (id, (x, target)) in ids.into_iter().zip(expected) {
                let at = form.surface.vertices[id];
                assert!(at.dist(*target) < 1e-6, "refined={refined}, x={x}: {at:?} instead of {target:?}");
            }
        }
    }

    #[test]
    fn numeric_move_rotation_and_scale_of_a_selection_leave_its_frozen_point() {
        // About the origin, the point at x = -5 goes to (-5, 0, 2), (0, -5, 0) and (-10, 0, 0).
        let cases: [(fn(&mut SolveApp), Vec3, Vec3); 3] = [
            (|app| app.forms_prototype.controls.translation[2] = "2 mm".into(), Vec3::new(-5.0, 0.0, 2.0), Vec3::Z * 2.0),
            (|app| app.forms_prototype.controls.rotation[2] = "90".into(), Vec3::new(0.0, -5.0, 0.0), Vec3::ZERO),
            (|app| app.forms_prototype.controls.scale[0] = "2".into(), Vec3::new(-10.0, 0.0, 0.0), Vec3::ZERO),
        ];
        for (change, outer, middle) in cases {
            let setup = |app: &mut SolveApp| {
                app.forms_prototype.soft.enabled = false;
                app.forms_prototype.selected = [-5.0, 0.0, 5.0].map(|x| on_axis(app, x)).into();
                app.forms_prototype.elements = app.forms_prototype.selected.iter().copied().map(Element::Vertex).collect();
                change(app);
            };
            check_frozen_transform(setup, &[(-5.0, outer), (0.0, middle)]);
        }
    }

    #[test]
    fn soft_selection_moves_the_points_around_and_behind_a_frozen_one() {
        // Linear falloff over 20 mm: 2 mm at the middle, 1.5 mm at 5 mm and 1 mm at 10 mm, also behind the frozen point.
        let setup = |app: &mut SolveApp| {
            app.forms_prototype.soft.radius = "20 mm".into();
            app.forms_prototype.soft.falloff = 1;
            app.forms_prototype.controls.translation[2] = "2 mm".into();
        };
        let lifted = [(0.0, 2.0), (-5.0, 1.5), (10.0, 1.0)].map(|(x, z)| (x, Vec3::new(x, 0.0, z)));
        check_frozen_transform(setup, &lifted);
    }

    #[test]
    fn numeric_rotation_scale_translation_share_the_authored_pivot_and_falloff() {
        for soft in [true, false] {
            let mut app = plane();
            app.forms_prototype.soft.enabled = soft;
            if !soft {
                let n = app.session.forms_prototype.as_ref().unwrap().cage.points.len();
                app.forms_prototype.selected = (0..n).collect();
                app.forms_prototype.elements = (0..n).map(Element::Vertex).collect();
            }
            let center = Vec3::new(0.3, -0.7, 1.0);
            app.forms_prototype.pivot = Some(center);
            app.forms_prototype.orientation = 0;
            app.forms_prototype.controls.scale = ["2".into(), "0.5".into(), "1.5".into()];
            app.forms_prototype.controls.rotation = ["0".into(), "0".into(), "90".into()];
            app.forms_prototype.controls.translation = ["1 mm".into(), "2 mm".into(), "3 mm".into()];
            let targets = soft_selection::targets(&app, false).unwrap();
            assert_eq!(targets.control, !soft);
            let before = app.session.forms_prototype.as_ref().unwrap().definition();
            let expected: Vec<_> = targets
                .points
                .iter()
                .zip(&targets.weights)
                .map(|(&p, &w)| {
                    let d = p - center;
                    let (a, b, z) = (d.x * (1.0 + w), d.y * (1.0 - 0.5 * w), d.z * (1.0 + 0.5 * w));
                    let (sin, cos) = (std::f64::consts::FRAC_PI_2 * w).det_sin_cos();
                    center + Vec3::new(a * cos - b * sin, a * sin + b * cos, z) + Vec3::new(1.0, 2.0, 3.0) * w
                })
                .collect();
            transform(&mut app, &egui::Context::default());
            let form = app.session.forms_prototype.as_ref().unwrap();
            let positions = if targets.control { form.control_positions() } else { form.surface.vertices.clone() };
            for (&id, expected) in targets.indices.iter().zip(expected) {
                assert!(positions[id].dist(expected) < 1e-6, "soft={soft}, logical vertex {id}");
            }
            assert_eq!(form.inspect()["undo"], 1);
            assert_eq!(app.forms_prototype.pivot, Some(center));
            app.session.execute("form.prototype.undo", &json!({})).unwrap();
            assert_eq!(app.session.forms_prototype.as_ref().unwrap().definition(), before);
        }
    }
}
