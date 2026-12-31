//! The near edge of a surface extrusion moves along the sketch normal (#45375).
//! The distance arrow starts there. Its direction and end condition are independent.

use super::{ARROW_TIP, ArrowLine, ArrowLook, Dialog, Kind, Proj, SolveApp, ValueKind, Vec3};
use crate::dialogs::{FROM_OBJECT, object_on, object_place};
use crate::dialogs_surface::Surf;
use egui::{Id, Pos2, Rect};

pub(super) fn id() -> Id {
    Id::unique("sc_surface_start")
}

/// Return the start for the distance arrow and the space its box must leave clear.
pub(super) fn show(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    at: Vec3,
    n: Vec3,
) -> Option<(Vec3, Pos2, Rect)> {
    let Kind::Surface(Surf::Extrude { start, offset_start, .. }) = &mut d.kind else { return None };
    if object_on(&d.inputs, FROM_OBJECT) {
        object_place(&app.session, &d.inputs, FROM_OBJECT)?;
    } else if !*offset_start {
        return None;
    }
    let doc = &app.session.doc;
    if !start.trim().is_empty() && !crate::dialog_pulled_parameter::may_pull(doc, start) {
        return None;
    }
    let offset = crate::length_input::eval_or_zero(doc, start, ValueKind::Length).ok()?;
    // The existing anchor includes both the reference height and the offset.
    // Move only the drawn axis sideways so the two grips stay apart even at zero.
    let origin = at - n * offset;
    let scale = super::arrow_scale(ui.ctx());
    let height = app.cam.half_height();
    let sight = proj.ray(proj.to_screen(origin)?).1;
    // No preferred side: keep the same handedness as the view turns and hide the grip end-on.
    let side = Vec3::from(cad_geom::dimension::outline_side(n.into(), sight.into(), [0.0; 3])?);
    let base = origin + side * super::px_length(proj, height, 2.0 * ARROW_TIP * scale);
    let bs = proj.to_screen(base)?;
    let line = ArrowLine {
        base,
        bs,
        n,
        l: offset,
        signed: true,
        clear_px: 0.0,
        keep_clear: true,
        look: ArrowLook::Plain,
        max: None,
        head_on_value: true,
        give_way: None,
        base_dot: false,
        rests: d.drag_undo.rests(),
        wall: None,
    };
    let before = start.clone();
    let drawn = super::drag_arrow_to(
        doc,
        ui,
        painter,
        proj,
        line,
        id(),
        height,
        super::grid_draw_context(app, proj),
        &[],
        app.preferences.length_decimals,
        start,
        super::second_inks(),
    );
    // A pull can snap to the same text or write a value whose tip is behind the camera.
    // Keep the numeric readout before restoring a parameter name, even without a tip.
    let shown = start.clone();
    super::main_size::pulled(ui.ctx(), doc, d, id(), &before);
    let (tip, ..) = drawn?;
    let moved = if shown == before { at } else { origin + n * crate::length_input::eval(doc, &shown, ValueKind::Length).ok()? };
    if crate::motion::primary_dragging(ui.ctx(), id()) && !d.drag_undo.rests() {
        super::note_at(painter, tip, &shown);
    }
    d.handle_grip = Some(super::arrow_tip_area(tip, scale));
    Some((moved, proj.to_screen(moved)?, super::arrow_grab(bs, tip, scale)))
}
