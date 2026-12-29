//! Offset Axis and Axis at Angle in the viewport: the axis they will make, the handles that drag
//! its distances and angles, and a box beside each handle for an exact value or an expression.
//! Where the handles stand and which way they go is the engine's answer
//! (`solidcraft_engine::cmd::axis_basis`), so they cannot point another way than the axis built.

use super::{
    BoxPlace, Proj, SolveApp, arrow_grab, box_place, box_takes_keyboard, drag_arrow, own_box_drag, rotation_handle, take_focus, value_box_in,
};
use crate::dialogs::{Dialog, Kind};
use cad_geom::torus_view::circle_point;
use cad_values::Vec3;
use egui::{Pos2, Stroke, vec2};
use solidcraft_engine::kernel::datum::{AxisFrame, axis_directions, line_at_angle, line_offset};
use solidcraft_theme::Tokens;

/// How far the preview of the axis reaches each way, in half heights of the view.
const REACH: f64 = 0.6;
/// The radius of the ring the tilt's handle rides, and of the turn's, in half heights.
const TILT_RING: f64 = 0.4;
const TURN_RING: f64 = 0.22;
/// How far from its base, in screen points, an arrow that starts at another arrow's tip begins:
/// half that tip and the reach of a stem.
const CLEAR_OF_TIP: f32 = 16.0;

/// What the window's values are measured in, kept for one set of picks and one model in one slot
/// for the window. The model is held weakly, so it is not kept alive for this.
#[derive(Clone)]
struct Basis {
    command: &'static str,
    picks: serde_json::Value,
    editing: Option<u64>,
    component: u64,
    world: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    found: Option<(AxisFrame, Vec<Vec3>)>,
}

/// The frame of the window's picks and the points its distance can start at. Worked out once per
/// set of picks and model.
fn basis(app: &SolveApp, ctx: &egui::Context, d: &Dialog) -> Option<(AxisFrame, Vec<Vec3>)> {
    let Kind::Construct { command, keys, values, .. } = &d.kind else { return None };
    let mut p = crate::dialogs::construct_references(app, d, keys).ok()?;
    // The values do not change the frame, and one half typed must not lose it.
    for v in values {
        p.insert(v.key.into(), serde_json::Value::from(0));
    }
    let picks = serde_json::Value::Object(p);
    let editing = d.editing.map(|(id, _)| id);
    let component = app.session.active_component;
    let world = std::sync::Arc::downgrade(&crate::open_meshing::session_world(&app.session));
    let slot = egui::Id::unique("sc_axis_values_basis");
    if let Some(kept) = ctx.data(|m| m.get_temp::<Basis>(slot))
        && kept.command == *command
        && kept.picks == picks
        && kept.editing == editing
        && kept.component == component
        && std::sync::Weak::ptr_eq(&kept.world, &world)
    {
        return kept.found;
    }
    let found = solidcraft_engine::cmd::axis_basis(&app.session, command, &picks, editing);
    ctx.data_mut(|m| m.insert_temp(slot, Basis { command, picks, editing, component, world, found: found.clone() }));
    found
}

/// Whether the window places an axis from another one.
pub(super) fn applies(d: &Dialog) -> bool {
    crate::dialogs::axis_values::measures(&d.kind)
}

/// A handle's value box: its value, and where the box goes.
struct Beside {
    key: &'static str,
    at: Pos2,
    dragged: bool,
    handle: egui::Id,
}

/// Where the value box of `key` goes: beside its handle at `tip`. A handle behind the eye
/// (perspective) has no place in the view: the box stays where it last was, or in the middle, so
/// the value can still be typed there.
fn box_at(ctx: &egui::Context, proj: &Proj, opened: u64, key: &'static str, tip: Option<Pos2>) -> Pos2 {
    let slot = egui::Id::unique(("sc_axis_box_at", opened, key));
    match tip {
        Some(tip) => {
            let at = tip + vec2(16.0, -30.0);
            ctx.data_mut(|m| m.insert_temp(slot, at));
            at
        }
        None => ctx.data(|m| m.get_temp(slot)).unwrap_or_else(|| proj.rect.center()),
    }
}

pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    let Some((frame, starts)) = basis(app, ui.ctx(), d) else { return };
    let Ok([along, across, out]) = axis_directions(&frame) else { return };
    // Where the distance along the axis is nothing, which is also where Offset Axis is dragged from.
    let Ok((zero, _)) = line_at_angle(&frame, &starts, 0.0, 0.0, 0.0) else { return };
    let letter = crate::dialogs::axis_values::origin_letter(d);
    let opened = d.opened;
    let doc = &app.session.doc;
    let half_height = app.cam.half_height();
    let decimals = app.preferences.length_decimals;
    let grid_ctx = super::grid_draw_context(app, proj);
    let focus = take_focus(ui.ctx(), d);
    let Kind::Construct { command, values, .. } = &mut d.kind else { return };
    // Text that does not evaluate (half typed) leaves its handle where it last was.
    let now = |ui: &egui::Ui, values: &[crate::dialogs::axis_values::AxisValue], key: &'static str| {
        let slot = egui::Id::unique(("sc_axis_value", opened, key));
        let read = values.iter().find(|v| v.key == key).and_then(|v| {
            if v.text.trim().is_empty() { Some(0.0) } else { crate::length_input::eval_built(doc, &v.text, v.kind).ok().filter(|n| n.is_finite()) }
        });
        match read {
            Some(n) => {
                ui.ctx().data_mut(|m| m.insert_temp(slot, n));
                n
            }
            None => ui.ctx().data(|m| m.get_temp::<f64>(slot)).unwrap_or(0.0),
        }
    };
    let mut handles = Vec::new();
    let mut boxes: Vec<Beside> = Vec::new();
    // An arrow that drags the length `key` from `base` along `n`.
    let mut arrow =
        |ui: &mut egui::Ui, values: &mut [crate::dialogs::axis_values::AxisValue], key, id: &'static str, base: Vec3, n: Vec3, clear: f32| {
            let l = now(ui, values, key);
            let Some(v) = values.iter_mut().find(|v| v.key == key) else { return };
            let before = v.text.clone();
            let handle = egui::Id::unique(id);
            let stem = proj.to_screen(base);
            let tip = stem
                .and_then(|bs| drag_arrow(doc, ui, painter, proj, base, bs, n, l, true, handle, half_height, grid_ctx, clear, decimals, &mut v.text));
            if let (Some(bs), Some(tip)) = (stem, tip) {
                handles.push(arrow_grab(bs, tip));
            }
            boxes.push(Beside { key, at: box_at(ui.ctx(), proj, opened, key, tip), dragged: v.text != before, handle });
        };
    let made = if *command == "construct.axis.offset" {
        arrow(ui, values, "across", "sc_manipulator", zero, across, 0.0);
        let a = now(ui, values, "across");
        // The same offset as the axis made, from where its arrows start.
        let from = AxisFrame { axis: (zero, frame.axis.1), ..frame };
        if let Ok((base, _)) = line_offset(&from, a, 0.0) {
            // It starts at the other arrow's tip: clear of it, so a press there takes that one.
            arrow(ui, values, "out", "sc_manipulator2", base, out, CLEAR_OF_TIP);
        }
        line_offset(&from, a, now(ui, values, "out")).ok()
    } else {
        arrow(ui, values, "distance", "sc_manipulator2", zero, along, 0.0);
        let Ok((centre, _)) = line_at_angle(&frame, &starts, now(ui, values, "distance"), 0.0, 0.0) else { return };
        let turn = now(ui, values, "turn");
        // A quarter turn from the axis is the other side of the angle the tilt sweeps.
        // A quarter turn further about the axis is square to both: what the tilt turns about.
        let quarter = std::f64::consts::FRAC_PI_2;
        let square_at = |turn: f64| line_at_angle(&frame, &starts, 0.0, quarter, turn).map(|(_, dir)| dir);
        if let (Ok(side), Ok(tilts_about)) = (square_at(turn), square_at(turn + quarter)) {
            let tilt = now(ui, values, "angle");
            for (key, name, e1, e2, axis, ring, angle) in
                [("angle", "axis_tilt", along, side, tilts_about, TILT_RING, tilt), ("turn", "axis_turn", across, out, along, TURN_RING, turn)]
            {
                let radius = half_height * ring;
                draw_ring(painter, proj, centre, e1, e2, radius);
                let Some(v) = values.iter_mut().find(|v| v.key == key) else { continue };
                let before = v.text.clone();
                let full = std::f64::consts::TAU;
                let end = rotation_handle(
                    ui,
                    painter,
                    proj,
                    centre,
                    e1,
                    e2,
                    axis,
                    radius,
                    angle,
                    1.0,
                    0.0,
                    (-full, full),
                    name,
                    crate::dialogs_move::Increments::Automatic,
                    &mut v.text,
                );
                handles.extend(end.map(|end| egui::Rect::from_center_size(end, vec2(28.0, 28.0))));
                let handle = egui::Id::unique(("sc_rotator", name));
                boxes.push(Beside { key, at: box_at(ui.ctx(), proj, opened, key, end), dragged: v.text != before, handle });
            }
        }
        line_at_angle(&frame, &starts, now(ui, values, "distance"), now(ui, values, "angle"), now(ui, values, "turn")).ok()
    };
    if let Some((on, dir)) = made {
        let reach = dir * (half_height * REACH);
        if let (Some(a), Some(b)) = (proj.to_screen(on - reach), proj.to_screen(on + reach)) {
            let stroke = Stroke::new(2.0, Tokens::get().accent);
            painter.extend(crate::ui_kit::dashed_line(&[a, b], painter.clip_rect(), stroke, 8.0, 5.0));
        }
    }
    own_box_drag(ui.ctx(), opened);
    let place = box_place(app, proj);
    // The box whose handle is held or was let go just now, and whether it was let go.
    let mut held = None;
    // In the window's order, so Tab goes through the boxes as it goes through the fields.
    for (i, v) in values.iter_mut().enumerate() {
        let Some(beside) = boxes.iter().find(|b| b.key == v.key) else { continue };
        let ids = if i == 0 {
            (egui::Id::unique("sc_canvas_area"), egui::Id::unique("sc_canvas_value"))
        } else {
            (egui::Id::unique(("sc_canvas_area_axis", v.key)), egui::Id::unique(("sc_canvas_value_axis", v.key)))
        };
        if ui.ctx().drag_stopped_id() == Some(beside.handle) {
            held = Some((ids.1, true));
        } else if beside.dragged || ui.ctx().is_being_dragged(beside.handle) {
            held = Some((ids.1, false));
        }
        let label = v.label_from(letter);
        let place = BoxPlace { handle_obstacles: &handles, ..place };
        value_box_in(ui, ids, label, &mut v.text, (beside.at, egui::Align2::LEFT_TOP), (i == 0 && focus) || beside.dragged, false, place);
        // The next boxes keep clear of this one as they do of the handles.
        handles.extend(ui.ctx().memory(|m| m.area_rect(ids.0)));
    }
    if let Some((field, released)) = held {
        box_takes_keyboard(ui.ctx(), d, field, !released, released);
    }
}

/// The circle a handle rides, drawn faintly so the sweep is seen.
fn draw_ring(painter: &egui::Painter, proj: &Proj, centre: Vec3, e1: Vec3, e2: Vec3, radius: f64) {
    let points: Vec<Pos2> = (0..=48)
        .filter_map(|i| {
            let angle = f64::from(i) * std::f64::consts::TAU / 48.0;
            proj.to_screen(circle_point(centre, e1, e2, radius, angle))
        })
        .collect();
    if points.len() > 1 {
        painter.add(egui::Shape::line(points, Stroke::new(1.0, Tokens::get().origin_plane_edge.linear_multiply(0.35))));
    }
}
