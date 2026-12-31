//! Quantise a gesture's exact translation delta in its frozen constraint frame, and a scale
//! gesture's factors in steps from one.
use super::*;
use solidcraft_kernel::form_maths::SnapFrame;
use solidcraft_ui_kit::BackingTooltipExt as _;

pub(super) struct State {
    pub enabled: bool,
    pub increment: String,
    pub scale_enabled: bool,
    pub scale_increment: String,
}
impl Default for State {
    fn default() -> Self {
        Self { enabled: false, increment: "1 mm".into(), scale_enabled: false, scale_increment: "0.1".into() }
    }
}
pub(super) struct Gesture {
    increment: f64,
    frame: SnapFrame,
}

fn invalid() -> String {
    tr!("forms.translation_snap.invalid").to_owned()
}
fn step(app: &SolveApp) -> Result<Option<f64>, String> {
    if !app.forms_prototype.translation_snap.enabled {
        return Ok(None);
    }
    let value =
        controls::number(app, &app.forms_prototype.translation_snap.increment, solidcraft_engine::doc::expr::Kind::Length).ok_or_else(invalid)?;
    if !(0.000001..=100_000.0).contains(&value) {
        return Err(invalid());
    }
    Ok(Some(value))
}
pub(super) fn pointer(app: &SolveApp, proj: &Proj, constraint: Option<Vec3>) -> Result<Option<Gesture>, String> {
    let Some(increment) = step(app)? else { return Ok(None) };
    let frame = if let Some(direction) = constraint {
        SnapFrame::axis(direction)
    } else {
        let (right, up, _) = proj.cam.basis();
        SnapFrame::plane([right, up])
    }
    .ok_or_else(invalid)?;
    Ok(Some(Gesture { increment, frame }))
}
pub(super) fn gizmo(
    app: &SolveApp,
    proj: &Proj,
    center: Vec3,
    dirs: [Vec3; 3],
    handle: crate::gizmo::Handle,
    translation: bool,
) -> Result<Option<Gesture>, String> {
    if !translation {
        return Ok(None);
    }
    let Some(increment) = step(app)? else { return Ok(None) };
    let frame = match handle {
        crate::gizmo::Handle::Axis(id) => SnapFrame::axis(*dirs.get(id).ok_or_else(invalid)?),
        crate::gizmo::Handle::Plane(id) => {
            if id > 2 {
                return Err(invalid());
            }
            SnapFrame::plane([dirs[(id + 1) % 3], dirs[(id + 2) % 3]])
        }
        crate::gizmo::Handle::Ball => {
            // Match gizmo::on_plane, including off-centre perspective projection.
            let at = proj.to_screen(center).ok_or_else(invalid)?;
            let basis = crate::gizmo::view_plane_basis(proj, at).ok_or_else(invalid)?;
            SnapFrame::plane(basis)
        }
        crate::gizmo::Handle::Ring(_) => return Ok(None),
    }
    .ok_or_else(invalid)?;
    Ok(Some(Gesture { increment, frame }))
}
pub(super) fn apply(gesture: Option<&Gesture>, delta: Vec3, free: bool) -> Result<Vec3, String> {
    if !delta.is_finite() {
        return Err(invalid());
    }
    let Some(gesture) = gesture.filter(|_| !free) else { return Ok(delta) };
    gesture.frame.quantise(delta, gesture.increment).ok_or_else(invalid)
}

fn scale_invalid() -> String {
    tr!("forms.scale_snap.invalid").to_owned()
}
fn scale_step(app: &SolveApp) -> Result<Option<f64>, String> {
    if !app.forms_prototype.translation_snap.scale_enabled {
        return Ok(None);
    }
    let value = controls::number(app, &app.forms_prototype.translation_snap.scale_increment, solidcraft_engine::doc::expr::Kind::Unitless)
        .ok_or_else(scale_invalid)?;
    if !(0.001..=100.0).contains(&value) {
        return Err(scale_invalid());
    }
    Ok(Some(value))
}
/// The scale step a gizmo gesture keeps until release: none unless it scales.
pub(super) fn scale_gizmo(app: &SolveApp, scale: bool) -> Result<Option<f64>, String> {
    if !scale {
        return Ok(None);
    }
    scale_step(app)
}
/// A scale request's factors stepped from one by the gesture's step; moves and turns as they are.
/// The step was checked when the gesture began, so only a factor can be refused: one that is not
/// finite, or too far from one to step, which the numeric fields' message covers.
pub(super) fn apply_scale(step: Option<f64>, value: transform_feedback::Value, free: bool) -> Result<transform_feedback::Value, String> {
    let (Some(step), transform_feedback::Value::Scale(factors)) = (step.filter(|_| !free), value) else { return Ok(value) };
    solidcraft_kernel::form_maths::quantise_factors(factors, step)
        .map(transform_feedback::Value::Scale)
        .ok_or_else(|| tr!("forms.prototype.invalid_number").to_owned())
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let active = app.forms_prototype.drag.is_some() || app.forms_prototype.gizmo_drag.is_some();
    ui.add_enabled_ui(!active, |ui| {
        let label = tr!(app, "forms.translation_snap.enabled").to_owned();
        let help = tr!(app, "forms.translation_snap.help").to_owned();
        let response = crate::ui_kit::checkbox(ui, &label, &mut app.forms_prototype.translation_snap.enabled).backing_on_hover_text(help);
        crate::scenario::publish_handle("forms_translation_snap", response.rect.center());
        if app.forms_prototype.translation_snap.enabled {
            let label = tr!(app, "forms.translation_snap.increment").to_owned();
            crate::ui_kit::expr_row(ui, &label, &mut app.forms_prototype.translation_snap.increment);
            if let Err(error) = step(app) {
                ui.colored_label(Tokens::get().warning, solidcraft_display_units::shown(&error));
            }
        }
    });
}
pub(super) fn show_scale(app: &mut SolveApp, ui: &mut egui::Ui) {
    let active = app.forms_prototype.drag.is_some() || app.forms_prototype.gizmo_drag.is_some();
    ui.add_enabled_ui(!active, |ui| {
        let label = tr!(app, "forms.scale_snap.enabled").to_owned();
        let help = tr!(app, "forms.scale_snap.help").to_owned();
        let response = crate::ui_kit::checkbox(ui, &label, &mut app.forms_prototype.translation_snap.scale_enabled).backing_on_hover_text(help);
        crate::scenario::publish_handle("forms_scale_snap", response.rect.center());
        if app.forms_prototype.translation_snap.scale_enabled {
            let label = tr!(app, "forms.scale_snap.increment").to_owned();
            crate::ui_kit::expr_row(ui, &label, &mut app.forms_prototype.translation_snap.scale_increment);
            if let Err(error) = scale_step(app) {
                ui.colored_label(Tokens::get().warning, solidcraft_display_units::shown(&error));
            }
        }
    });
}
