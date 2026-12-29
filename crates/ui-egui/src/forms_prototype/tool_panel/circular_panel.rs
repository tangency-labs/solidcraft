//! Make Circular: axis, sector count and what is kept for the shared modal preview.
use super::*;

/// Axis choices after the Form's own X, Y and Z axes.
const NAMED: usize = 3;
const CURRENT: usize = 4;

pub(super) struct Inputs {
    pub(super) axis: usize,
    /// The construction axes to choose by name, each with its feature id.
    pub(super) names: Vec<(String, u64)>,
    pub(super) name: usize,
    /// The axis the Form repeats around, when it is none of its own.
    current: Option<serde_json::Value>,
    pub(super) sectors: String,
    /// 0: average all sectors; 1: keep the sector of `point`.
    pub(super) keep: usize,
    /// The one Form point that was selected when the tool opened; its sector can be kept.
    pub(super) point: Option<usize>,
}
/// The construction axes to choose by name, each with its feature id.
pub(super) fn named_axes(app: &SolveApp) -> Vec<(String, u64)> {
    solidcraft_engine::view::construction_axes(&app.session).into_iter().map(|(feature, name, ..)| (name, feature)).collect()
}
/// The construction axis chosen in `names`, as a command's `line`.
pub(super) fn named_line(app: &SolveApp, names: &[(String, u64)], name: usize) -> Result<serde_json::Value, String> {
    let (name, feature) = names.get(name).ok_or_else(|| tr!(app, "forms.circular.axis_required").to_owned())?;
    // A construction axis goes by its feature id: its name may be read as another feature's id.
    Ok(json!(solidcraft_engine::Sel::pick_key(name, Some(*feature))))
}
/// The row for a construction axis by name, or that there is none to choose.
pub(super) fn show_names(app: &SolveApp, ui: &mut egui::Ui, handle: &'static str, names: &[(String, u64)], name: &mut usize) {
    if names.is_empty() {
        ui.add(egui::Label::new(tr!(app, "forms.circular.axis_required")).wrap());
        return;
    }
    let names: Vec<_> = names.iter().map(|(name, _)| name.as_str()).collect();
    let r = crate::ui_kit::choice_row(ui, tr!(app, "ui.feature_kind.construction_axis"), handle, name, &names);
    crate::scenario::publish_handle(handle, r.rect.center());
}
impl Inputs {
    pub(super) fn new(app: &SolveApp) -> Self {
        let names = named_axes(app);
        let form = app.session.forms_prototype.as_ref();
        let (mut axis, mut sectors, mut current) = (2, 4, None);
        if let Some((origin, direction, count)) = form.and_then(|f| f.symmetry_axis()) {
            sectors = count;
            axis = form.and_then(|f| f.symmetry.as_ref()).and_then(|s| s.own_axis()).unwrap_or(CURRENT);
            current = (axis == CURRENT).then(|| json!({"origin":[origin.x,origin.y,origin.z],"dir":[direction.x,direction.y,direction.z]}));
        }
        // Only a point that was selected as one: a face or an edge names several, and so do two points.
        let mut points = app.forms_prototype.elements.iter().filter_map(|element| if let Element::Vertex(id) = element { Some(*id) } else { None });
        let point = points.next().filter(|&id| points.next().is_none() && form.is_some_and(|f| id < f.cage.points.len()));
        Self { axis, names, name: 0, current, sectors: sectors.to_string(), keep: 0, point }
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let inputs = state.circular.as_ref().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let sectors = inputs
        .sectors
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|n| (2..=solidcraft_feature_forms::MAX_SECTORS).contains(n))
        .ok_or_else(|| tr!(app, "forms.circular.invalid_sectors").to_owned())?;
    let mut given = json!({"sectors":sectors,"keep":"average"});
    if inputs.keep == 1 {
        let point = inputs.point.ok_or_else(|| tr!(app, "forms.circular.point_required").to_owned())?;
        given["keep"] = json!("sector");
        given["sector_point"] = json!(point);
    }
    match inputs.axis {
        0..=2 => given["axis"] = json!(inputs.axis),
        CURRENT => given["line"] = json!(inputs.current),
        _ => given["line"] = named_line(app, &inputs.names, inputs.name)?,
    }
    Ok(json!({"make_circular":given}))
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(mut inputs) = state.circular.take() else {
        return;
    };
    let mut axes = vec![
        tr!(app, "forms.prototype.x"),
        tr!(app, "forms.prototype.y"),
        tr!(app, "forms.prototype.z"),
        tr!(app, "ui.feature_kind.construction_axis"),
    ];
    if inputs.current.is_some() {
        axes.push(tr!(app, "forms.symmetry.current"));
    }
    let r = crate::ui_kit::choice_row(ui, tr!(app, "ui.axis"), "forms_circular_axis", &mut inputs.axis, &axes);
    crate::scenario::publish_handle("forms_circular_axis", r.rect.center());
    if inputs.axis == NAMED {
        show_names(app, ui, "forms_circular_axis_name", &inputs.names, &mut inputs.name);
    }
    crate::ui_kit::expr_row(ui, tr!(app, "forms.circular.sectors"), &mut inputs.sectors);
    let keeps = [tr!(app, "forms.circular.keep_average"), tr!(app, "forms.circular.keep_sector")];
    let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.symmetry.keep"), "forms_circular_keep", &mut inputs.keep, &keeps);
    crate::scenario::publish_handle("forms_circular_keep", r.rect.center());
    if inputs.keep == 1 {
        let text = match inputs.point {
            Some(point) => tr!(app, "forms.circular.point_picked", point = &point.to_string()),
            None => tr!(app, "forms.circular.point_required").to_owned(),
        };
        ui.add(egui::Label::new(text).wrap());
    }
    ui.add(egui::Label::new(tr!(app, "forms.circular.help")).wrap());
    state.circular = Some(inputs);
}
