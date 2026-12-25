//! Pull: target body and faces, which points, direction, offset and reach for the shared modal
//! preview.
use super::*;

/// Direction choices: the nearest point of the target, the Form's normal, then world X, Y, Z.
const NEAREST: usize = 0;
const NORMAL: usize = 1;

pub(super) struct Inputs {
    /// Picked faces of the chosen target body; empty means all of its faces.
    pub(super) faces: BTreeSet<usize>,
    pub(super) direction: usize,
    pub(super) offset: String,
    /// Points farther than this stay; empty for no limit.
    pub(super) reach: String,
    /// Keep the offset over the evaluated Form between the pulled points too.
    pub(super) clearance: bool,
}
impl Inputs {
    pub(super) fn new() -> Self {
        Self { faces: BTreeSet::new(), direction: NEAREST, offset: "0 mm".into(), reach: String::new(), clearance: true }
    }
}
pub(super) fn params(app: &SolveApp, state: &State) -> Result<serde_json::Value, String> {
    let inputs = state.pull.as_ref().ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())?;
    let (body, _) = state.supports.get(state.support).ok_or_else(|| tr!(app, "forms.pull.target_required").to_owned())?;
    let offset = controls::number(app, &inputs.offset, solidcraft_engine::doc::expr::Kind::Length)
        .filter(|v| (-1000.0..=1000.0).contains(v))
        .ok_or_else(|| tr!(app, "forms.pull.invalid_offset").to_owned())?;
    // Control points or points on the evaluated Form: the panel's shared choice, preset from the
    // Align points section as Flatten and Straighten are.
    let mut given = json!({"body":body,"points":if state.controls{"control"}else{"surface"},"offset":offset,"clearance":inputs.clearance});
    if !state.vertices.is_empty() {
        given["vertices"] = json!(state.vertices);
    }
    if !inputs.faces.is_empty() {
        given["faces"] = json!(inputs.faces);
    }
    match inputs.direction {
        NEAREST => {}
        NORMAL => given["direction"] = json!("normal"),
        axis => {
            let mut vector = [0.0; 3];
            *vector.get_mut(axis - 2).ok_or_else(|| tr!(app, "forms.prototype.invalid_number").to_owned())? = 1.0;
            given["direction"] = json!(vector);
        }
    }
    if !inputs.reach.trim().is_empty() {
        let reach = controls::number(app, &inputs.reach, solidcraft_engine::doc::expr::Kind::Length)
            .filter(|v| *v > 0.0)
            .ok_or_else(|| tr!(app, "forms.pull.invalid_reach").to_owned())?;
        given["max_distance"] = json!(reach);
    }
    Ok(json!({"pull":given}))
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, state: &mut State) {
    let Some(mut inputs) = state.pull.take() else {
        return;
    };
    let bodies: Vec<_> = state.supports.iter().map(|(name, _)| name.as_str()).collect();
    let old = state.support;
    let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.pull.target_body"), "forms_pull_body", &mut state.support, &bodies);
    crate::scenario::publish_handle("forms_pull_body", r.rect.center());
    if old != state.support {
        inputs.faces.clear();
    }
    let faces = if inputs.faces.is_empty() {
        tr!(app, "forms.pull.all_faces").to_owned()
    } else {
        tr!(app, "forms.pull.faces_picked", count = &inputs.faces.len().to_string())
    };
    ui.add(egui::Label::new(faces).wrap());
    ui.horizontal(|ui| {
        let label = if state.picking_support { tr!(app, "forms.pull.picking_faces") } else { tr!(app, "forms.pull.pick_faces") };
        let r =
            crate::ui_kit::button(ui, label, if state.picking_support { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small });
        crate::scenario::publish_handle("forms_pull_pick_faces", r.rect.center());
        if r.clicked() {
            state.picking_support = !state.picking_support;
        }
        let r = crate::ui_kit::button(ui, tr!(app, "forms.pull.clear_faces"), crate::ui_kit::Button::Enabled(!inputs.faces.is_empty()));
        crate::scenario::publish_handle("forms_pull_all_faces", r.rect.center());
        if r.clicked() {
            inputs.faces.clear();
        }
    });
    let points = if state.vertices.is_empty() {
        tr!(app, "forms.pull.all_points").to_owned()
    } else {
        tr!(app, "forms.pull.selected_points", count = &state.vertices.len().to_string())
    };
    ui.add(egui::Label::new(points).wrap());
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.pull.controls"), &mut state.controls);
    crate::scenario::publish_handle("forms_pull_controls", r.rect.center());
    let directions = [
        tr!(app, "forms.pull.nearest"),
        tr!(app, "forms.pull.form_normal"),
        tr!(app, "forms.prototype.x"),
        tr!(app, "forms.prototype.y"),
        tr!(app, "forms.prototype.z"),
    ];
    let r = crate::ui_kit::choice_row(ui, tr!(app, "forms.pull.direction"), "forms_pull_direction", &mut inputs.direction, &directions);
    crate::scenario::publish_handle("forms_pull_direction", r.rect.center());
    crate::ui_kit::expr_row(ui, tr!(app, "forms.pull.offset"), &mut inputs.offset);
    crate::ui_kit::expr_row(ui, tr!(app, "forms.pull.reach"), &mut inputs.reach);
    let r = crate::ui_kit::checkbox(ui, tr!(app, "forms.pull.clearance"), &mut inputs.clearance);
    crate::scenario::publish_handle("forms_pull_clearance", r.rect.center());
    ui.add(egui::Label::new(tr!(app, "forms.pull.help")).wrap());
    if let Some(report) = shown(state) {
        for (line, good) in lines(app, report) {
            let tokens = Tokens::get();
            let color = if good { tokens.text } else { tokens.warning };
            ui.add(egui::Label::new(egui::RichText::new(line).color(color)).wrap());
        }
    }
    state.pull = Some(inputs);
}
/// The report of the preview on screen; none while its inputs are not the panel's.
pub(super) fn shown(state: &State) -> Option<&serde_json::Value> {
    state.report.as_ref().filter(|_| state.desired.is_some() && state.desired == state.applied && state.error.is_none())
}
/// The pull's result in words, and whether each line is good news.
pub(super) fn lines(app: &SolveApp, report: &serde_json::Value) -> Vec<(String, bool)> {
    let mm = |value: &serde_json::Value| value.as_f64().map_or_else(|| "?".to_owned(), |v| format!("{v:.3}"));
    let clearance = &report["clearance"];
    let distance = mm(&clearance["minimum"]);
    let mut out = vec![match (clearance["verdict"].as_str(), clearance["reason"].as_str()) {
        (Some("kept"), _) => (tr!(app, "forms.pull.result_kept", tolerance = &mm(&clearance["tolerance"])), true),
        (Some("broken"), _) => (tr!(app, "forms.pull.result_broken", distance = &distance), false),
        (Some("not_measured"), Some("sheet")) => (tr!(app, "forms.pull.not_measured_sheet").to_owned(), false),
        (Some("not_measured"), _) => (tr!(app, "forms.pull.not_measured_form").to_owned(), false),
        _ => (tr!(app, "forms.pull.result_unproven", distance = &distance), false),
    }];
    match clearance["rest"]["verdict"].as_str() {
        Some("kept") => out.push((tr!(app, "forms.pull.rest_kept").to_owned(), true)),
        Some("broken") => out.push((tr!(app, "forms.pull.rest_broken", distance = &mm(&clearance["rest"]["minimum"])), false)),
        Some("unproven") => out.push((tr!(app, "forms.pull.rest_unproven").to_owned(), false)),
        _ => {}
    }
    if let Some(count) = clearance["raised"].as_u64().filter(|&n| n > 0) {
        out.push((tr!(app, "forms.pull.raised", count = &count.to_string(), raise = &mm(&clearance["largest_raise"])), true));
    }
    if clearance.get("tried").is_some() {
        out.push((tr!(app, "forms.pull.tried").to_owned(), false));
    }
    let skipped = report["skipped_points"].as_array().map(Vec::as_slice).unwrap_or_default();
    if !skipped.is_empty() {
        let reasons: BTreeSet<&str> = skipped
            .iter()
            .map(|point| match point["reason"].as_str() {
                Some("out_of_reach") => tr!(app, "forms.pull.skip_reach"),
                Some("occluded") => tr!(app, "forms.pull.skip_occluded"),
                Some("no_crossing") => tr!(app, "forms.pull.skip_no_crossing"),
                Some("offset_unreachable" | "across_sheet" | "mirror_plane") => tr!(app, "forms.pull.skip_offset"),
                Some("locked") => tr!(app, "forms.pull.skip_locked"),
                Some("frozen") => tr!(app, "forms.pull.skip_frozen"),
                _ => tr!(app, "forms.pull.skip_other"),
            })
            .collect();
        let reasons = reasons.into_iter().collect::<Vec<_>>().join("; ");
        out.push((tr!(app, "forms.pull.skipped", count = &skipped.len().to_string(), reasons = &reasons), false));
    }
    out
}
/// The places to mark in the view: where the pulled part and the rest miss the offset.
pub(super) fn marks(report: &serde_json::Value) -> Vec<Vec3> {
    let clearance = &report["clearance"];
    [clearance, &clearance["rest"]]
        .into_iter()
        .filter(|part| matches!(part["verdict"].as_str(), Some("broken" | "unproven")))
        .filter_map(|part| {
            let [x, y, z] = serde_json::from_value::<[f64; 3]>(part["at"].clone()).ok()?;
            Some(Vec3::new(x, y, z))
        })
        .collect()
}
/// Pick target faces in the viewport (a click toggles a face; a face of another body switches
/// the target), outline the hovered and the picked faces, and mark where the preview misses its
/// offset.
pub(super) fn pointer(app: &SolveApp, ui: &egui::Ui, proj: &Proj, input: &crate::navigation::CameraInput, state: &mut State) {
    for at in shown(state).map(marks).unwrap_or_default().into_iter().filter_map(|at| proj.to_screen(at)) {
        ui.painter().circle_stroke(at, 7.0, Stroke::new(2.5, Tokens::get().warning));
        ui.painter().circle_filled(at, 2.5, Tokens::get().warning);
    }
    let Some(inputs) = state.pull.as_mut() else { return };
    let entries = &app.forms_prototype.context.entries;
    let supports = &state.supports;
    let hit = if state.picking_support && input.inside && input.mode.is_none() {
        input.hover.and_then(|pos| {
            let (origin, direction) = proj.ray(pos);
            entries
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| {
                    let name = entry.name.as_ref()?;
                    let source = supports.iter().position(|(body, _)| body == name)?;
                    let (depth, Some(face)) = surface::visible_hit(app, &entry.mesh, entry.index.as_ref()?, origin, direction)? else { return None };
                    Some((depth, i, source, face as usize))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
        })
    } else {
        None
    };
    if input.primary_pressed
        && let Some((_, _, source, face)) = hit
    {
        if state.support != source {
            state.support = source;
            inputs.faces.clear();
        }
        if !inputs.faces.insert(face) {
            inputs.faces.remove(&face);
        }
    }
    let chosen = supports.get(state.support).map(|(name, _)| name);
    for (i, entry) in entries.iter().enumerate() {
        let hovered = hit.filter(|h| h.1 == i).map(|h| h.3);
        let picked = entry.name.as_ref() == chosen && chosen.is_some() && !inputs.faces.is_empty();
        if hovered.is_none() && !picked {
            continue;
        }
        for (edge, curve) in entry.mesh.edges.iter().enumerate() {
            let hover = hovered.is_some_and(|face| entry_faces(&entry.mesh, edge, face));
            if hover || (picked && inputs.faces.iter().any(|&face| entry_faces(&entry.mesh, edge, face))) {
                outline(ui, proj, curve, hover);
            }
        }
    }
}
