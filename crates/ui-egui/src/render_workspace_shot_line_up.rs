//! Lining a shot's camera up with the product and picking what it focuses on (#45622). What is
//! picked and which command it runs are here; the engine works out the camera and the depth.
use super::{lens_state, result, selected, set_camera, set_lens};
use crate::ui_kit::BackingTooltipExt as _;
use crate::viewport::{Hit, Proj};
use crate::{SolveApp, ui_kit};
use egui::{Rect, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::cmd::{ShotReference, focus_plane, shot_faces, shot_focus_point, shot_reference, shot_reference_ends, shot_reference_seen};
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::{Sel, render::job::ThinLens};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::{GeometryPick, PickOutcome};
use std::sync::{Arc, Weak};

/// The box the next click in the picture fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Face,
    Reference,
    Focus,
}

/// The picks for one shot. They belong to the model they were made on and are saved nowhere.
#[derive(Clone, Debug, Default)]
pub(crate) struct State {
    shot: String,
    model: Weak<ModelState>,
    pub(crate) armed: Option<Slot>,
    face: Option<Sel>,
    reference: Vec<Sel>,
    /// The reference is to run up the picture rather than across it.
    up: bool,
}

/// Start afresh for another shot or after the model changed. The editor does it whichever of its
/// sections are open, as more than one holds a box.
pub(super) fn refresh(app: &mut SolveApp, shot: &str) {
    let model = Arc::downgrade(&crate::open_meshing::session_world(&app.session));
    let state = &mut app.render_workspace.view.frame.line_up;
    if state.shot != shot || !Weak::ptr_eq(&state.model, &model) {
        *state = State { shot: shot.into(), model, up: state.up, ..Default::default() };
    }
}

/// The box a click in the picture fills now, if one waits for a pick.
pub(crate) fn armed(app: &SolveApp) -> Option<Slot> {
    let view = &app.render_workspace.view;
    let state = &view.frame.line_up;
    state.armed.filter(|_| super::super::active(app) && !view.result && view.compare.is_none() && selected(app) == Some(&state.shot))
}

/// Whether edges and corners are picked in the picture, not faces alone.
pub(crate) fn picks_edges(app: &SolveApp) -> bool {
    matches!(armed(app), Some(Slot::Reference | Slot::Focus))
}

pub(crate) fn arm(app: &mut SolveApp, slot: Slot) {
    // One thing at a time takes the clicks.
    super::super::assign::cancel(app);
    let state = &mut app.render_workspace.view.frame.line_up;
    state.armed = (state.armed != Some(slot)).then_some(slot);
}

/// Escape ends the pick and leaves the shot as it was.
pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let waiting = armed(app).is_some();
    stop(app);
    waiting
}

/// Another tool takes the clicks from here on.
pub(crate) fn stop(app: &mut SolveApp) {
    app.render_workspace.view.frame.line_up.armed = None;
}

/// The picked faces, lit while a box waits for a pick.
pub(crate) fn lit(app: &SolveApp) -> Vec<Sel> {
    if armed(app).is_none() {
        return Vec::new();
    }
    let state = &app.render_workspace.view.frame.line_up;
    state.face.iter().chain(&state.reference).filter(|pick| matches!(pick, Sel::Face { .. })).cloned().collect()
}

/// The nearest of `hits` the waiting box takes.
pub(crate) fn candidate(app: &SolveApp, slot: Slot, hits: &[Hit]) -> Option<(Hit, Sel)> {
    hits.iter().find_map(|hit| {
        let sel = match (slot, hit) {
            (Slot::Face, Hit::Face { .. }) | (_, Hit::Face { .. } | Hit::Edge { .. } | Hit::Vertex { .. }) => crate::viewport::hit_sel(hit)?,
            _ => return None,
        };
        let takes = match slot {
            Slot::Face => shot_faces(&app.session, &sel),
            Slot::Reference => matches!(sel, Sel::Vertex { .. }) || shot_reference(&app.session, std::slice::from_ref(&sel)).is_some(),
            Slot::Focus => true,
        };
        takes.then(|| (hit.clone(), sel))
    })
}

/// Put a click in the waiting box. Only the focus acts at once: it has nothing else to ask for.
pub(crate) fn pick(app: &mut SolveApp, slot: Slot, sel: Sel) {
    let state = &mut app.render_workspace.view.frame.line_up;
    match slot {
        Slot::Face => {
            state.face = Some(sel);
            state.armed = state.reference.is_empty().then_some(Slot::Reference);
        }
        Slot::Reference => {
            let second = matches!((state.reference.as_slice(), &sel), ([first @ Sel::Vertex { .. }], Sel::Vertex { .. }) if *first != sel);
            if !second {
                state.reference.clear();
            }
            let first = !second && matches!(sel, Sel::Vertex { .. });
            state.reference.push(sel);
            state.armed = first.then_some(Slot::Reference);
        }
        Slot::Focus => {
            state.armed = None;
            let shot = state.shot.clone();
            let action = focus_on(app, &shot, &sel);
            result(app, action);
        }
    }
}

fn reference(app: &SolveApp) -> Option<ShotReference> {
    let picks = &app.render_workspace.view.frame.line_up.reference;
    (!picks.is_empty()).then(|| shot_reference(&app.session, picks)).flatten()
}

/// Give the engine the camera the picture is drawn with, which navigation may have moved. The
/// view is there already, so nothing glides.
fn hand_over_camera(app: &mut SolveApp) -> Result<(), String> {
    app.run("render.camera.set", json!({"camera":app.cam}))?;
    app.follow_view_request(false);
    Ok(())
}

fn align(app: &mut SolveApp, shot: &str, params: Value) -> Result<(), String> {
    hand_over_camera(app)?;
    let reply = match app.run("render.camera.align", params) {
        Ok(reply) => reply,
        // A reference that fills its box can only fail by pointing straight at the camera.
        Err(_) if reference(app).is_some() => return Err(tr!(app, "render.line_up_point").into()),
        Err(error) => return Err(error),
    };
    let camera = serde_json::from_value(reply["camera"].clone()).map_err(|error| error.to_string())?;
    set_camera(app, shot, camera)
}

fn run(app: &mut SolveApp, shot: &str, mode: &str, up: bool, flip: bool) -> Result<(), String> {
    let state = &app.render_workspace.view.frame.line_up;
    let face = state.face.iter().filter(|_| mode == "face");
    let items: Vec<&Sel> = face.chain(&state.reference).collect();
    let params = json!({"mode":mode, "items":items, "across":if up { "up" } else { "horizontal" }, "flip":flip});
    align(app, shot, params)
}

/// Turn the reference the other way round. One that already runs straight keeps the way it runs,
/// so the picture makes half a turn.
pub(crate) fn flip(app: &mut SolveApp) -> Result<(), String> {
    let Some(shot) = selected(app).map(str::to_owned) else { return Ok(()) };
    let seen = reference(app).and_then(|reference| shot_reference_seen(&app.cam, &reference));
    let up = match seen {
        Some([right, _]) if right.abs() < 1e-9 => true,
        Some([_, up]) if up.abs() < 1e-9 => false,
        _ => app.render_workspace.view.frame.line_up.up,
    };
    run(app, &shot, "level", up, true)
}

/// Set the lens's focus to the picked point's depth. The camera stays where it is.
fn focus_on(app: &mut SolveApp, shot: &str, sel: &Sel) -> Result<(), String> {
    hand_over_camera(app)?;
    let reply = match app.run("render.camera.focus", json!({"items":[sel]})) {
        Ok(reply) => reply,
        Err(_) if shot_focus_point(&app.session, sel).is_err() => return Err(tr!(app, "render.line_up_no_point").into()),
        Err(_) => return Err(tr!(app, "render.line_up_behind").into()),
    };
    let focus_distance_mm = reply["focus_distance_mm"].as_f64().ok_or_else(|| tr!(app, "render.line_up_behind").to_string())?;
    let lens = lens_state(app, shot).and_then(|state| state.lens).unwrap_or(app.render_workspace.view.studio.lens);
    set_lens(app, shot, Some(ThinLens { focus_distance_mm, ..lens }))
}

/// A box for picks in the picture. Returns whether its picks were cleared.
fn pick_box(app: &mut SolveApp, ui: &mut egui::Ui, slot: Slot, [label, help]: [&'static str; 2], text: Option<&str>, available: bool) -> bool {
    let (label, help) = (app.tr_by_id(label).to_owned(), app.tr_by_id(help).to_owned());
    let pick = GeometryPick {
        label: &label,
        prompt: text.unwrap_or(tr!(app, "ui.select")),
        help: &help,
        active: armed(app) == Some(slot),
        filled: text.is_some(),
        available,
        clearable: text.is_some(),
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    };
    let mut out = PickOutcome::default();
    crate::tool_form::geometry_pick(ui, &label, &pick, &mut out);
    if out.activate && !out.clear {
        arm(app, slot);
    }
    out.clear
}

/// A pick as its box shows it, in the words the dialogs use.
fn pick_name(pick: &Sel) -> Option<String> {
    Some(match pick {
        Sel::Face { body, index, .. } => {
            tr!("ui.surface_types_face", index = &solidcraft_engine::doc::face_numbers::number(*index).to_string(), body = body).to_string()
        }
        Sel::Edge { body, index, .. } => format!("{body} · {} {}", tr!("Edge"), index.saturating_add(1)),
        Sel::Vertex { body, point } => format!("{body} · {}", crate::snap_wake::label(*point)),
        _ => return None,
    })
}

fn names(picks: &[Sel]) -> Option<String> {
    let names: Vec<String> = picks.iter().filter_map(pick_name).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// The camera's lines for shifting the picture and for lining it up with a face and an edge.
pub(super) fn camera_rows(app: &mut SolveApp, ui: &mut egui::Ui, shot: &str) {
    let mut camera = app.cam;
    for (axis, label, target) in
        [(0, "render.line_up_shift_right", "render:shot:shift-right"), (1, "render.line_up_shift_up", "render:shot:shift-up")]
    {
        let Some(share) = camera.shift.get_mut(axis) else { continue };
        let most = solidcraft_viewport::MAX_PICTURE_SHIFT * 100.0;
        let mut percent = *share * 100.0;
        let response = ui_kit::row(ui, app.tr_by_id(label), |ui| ui_kit::number_field(ui, &mut percent, -most..=most, 0.5, " %"));
        crate::scenario::publish_target(target, response.rect);
        if response.changed() {
            *share = percent / 100.0;
        }
        response.backing_on_hover_text(tr!(app, "render.line_up_shift_hint"));
    }
    ui.horizontal_wrapped(|ui| {
        for (id, label, changed) in
            [("reset-shift", "render.line_up_reset_shift", camera.shift != [0.0; 2]), ("reset-roll", "render.line_up_reset_roll", camera.roll != 0.0)]
        {
            let response = ui_kit::icon_label_action(ui, app.tr_by_id(label), Some("reset"), changed, false);
            crate::scenario::publish_target(&format!("render:shot:{id}"), response.rect);
            if response.clicked() {
                if id == "reset-shift" {
                    camera.shift = [0.0; 2];
                } else {
                    camera.roll = 0.0;
                }
            }
        }
    });
    if camera != app.cam {
        let action = set_camera(app, shot, camera);
        result(app, action);
    }

    let (face, picks) = {
        let state = &app.render_workspace.view.frame.line_up;
        (state.face.clone(), state.reference.clone())
    };
    let text = names(face.as_slice());
    if pick_box(app, ui, Slot::Face, ["render.line_up_face", "render.line_up_face_hint"], text.as_deref(), true) {
        app.render_workspace.view.frame.line_up.face = None;
    }
    let text = names(&picks);
    if pick_box(app, ui, Slot::Reference, ["render.line_up_reference", "render.line_up_reference_hint"], text.as_deref(), true) {
        app.render_workspace.view.frame.line_up.reference.clear();
    }
    let mut runs = usize::from(app.render_workspace.view.frame.line_up.up);
    if ui_kit::row(ui, tr!(app, "render.line_up_runs"), |ui| {
        let options = [tr!(app, "render.line_up_across"), tr!(app, "render.line_up_up")];
        let targets = ["render:shot:runs:across", "render:shot:runs:up"];
        ui_kit::segmented(
            ui,
            &mut runs,
            &options,
            ui_kit::Segments { compact: true, workspace_accent: true, targets: &targets, ..Default::default() },
        )
    }) {
        app.render_workspace.view.frame.line_up.up = runs == 1;
    }
    let referenced = reference(app).is_some();
    let waits = matches!(picks.as_slice(), [Sel::Vertex { .. }]);
    let face_ready = face.is_some() && (referenced || picks.is_empty());
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        for (mode, label, hint, enabled) in [
            ("face", "render.line_up_square", "render.line_up_square_hint", face_ready),
            ("level", "render.line_up_level", "render.line_up_level_hint", referenced),
            ("uprights", "render.line_up_uprights", "render.line_up_uprights_hint", referenced),
        ] {
            let response = ui_kit::button(ui, app.tr_by_id(label), ui_kit::Button::Enabled(enabled));
            crate::scenario::publish_target(&format!("render:shot:line-up:{mode}"), response.rect);
            if response.clicked() {
                action = Some(mode);
            }
            response.backing_on_hover_text(app.tr_by_id(hint));
        }
    });
    if let Some(mode) = action {
        let action = run(app, shot, mode, runs == 1, false);
        result(app, action);
    }
    let note = if waits {
        Some("render.line_up_second_point")
    } else if !referenced && face.is_none() {
        Some("render.line_up_reason")
    } else {
        None
    };
    if let Some(note) = note {
        ui_kit::text(ui, app.tr_by_id(note), ui_kit::Text::Note(note));
    }
}

/// The lens's box for what is to be sharp.
pub(super) fn focus_row(app: &mut SolveApp, ui: &mut egui::Ui, available: bool) {
    if !available && armed(app) == Some(Slot::Focus) {
        cancel(app);
    }
    pick_box(app, ui, Slot::Focus, ["render.line_up_focus_on", "render.line_up_focus_hint"], None, available);
}

/// What the overlay shows over the picture: the way the reference runs, with a button that turns
/// it round, and where the focus plane cuts the product. It is never part of a saved image.
pub(super) fn overlay(app: &mut SolveApp, ui: &mut egui::Ui, frame: Rect, focus_mm: Option<f64>) {
    let Some(rect) = app.viewport.rect else { return };
    let proj: Proj = crate::viewport::projection(app, rect);
    let t = Tokens::get();
    let painter = ui.painter().with_clip_rect(proj.rect);
    if let Some(focus_mm) = focus_mm {
        let corners = focus_plane(&app.cam, focus_mm, &crate::viewport::model_bounds(app));
        let outline: Vec<_> = corners.iter().filter_map(|corner| proj.to_screen(*corner)).collect();
        if outline.len() == corners.len() && outline.len() > 2 {
            painter.add(egui::Shape::closed_line(outline, Stroke::new(1.5, t.warning)));
        }
    }
    if selected(app) != Some(&app.render_workspace.view.frame.line_up.shot) {
        return;
    }
    for pick in &app.render_workspace.view.frame.line_up.reference {
        if let Sel::Vertex { point, .. } = pick
            && let Some(at) = proj.to_screen(*point)
        {
            painter.circle_filled(at, t.space_4, t.sel_edge);
        }
    }
    let Some(reference) = reference(app).filter(|reference| shot_reference_seen(&app.cam, reference).is_some()) else { return };
    let [from, to] = shot_reference_ends(&app.cam, &reference);
    let (Some(from), Some(to)) = (proj.to_screen(from), proj.to_screen(to)) else { return };
    if !from.is_finite() || !to.is_finite() {
        return;
    }
    let stroke = Stroke::new(2.0, t.sel_edge);
    painter.line_segment([from, to], stroke);
    // The head is a quarter of the arrow it ends, so that one covers only the last fifth.
    let neck = from.lerp(to, 0.8);
    painter.arrow(neck, to - neck, stroke);
    // The button sits beyond the tip, clear of it.
    let at = from.lerp(to, 1.12);
    if !frame.contains(at) {
        return;
    }
    let mut turn = false;
    ui_kit::Container::navigation_card(ui.ctx(), egui::Id::unique("render_shot_flip"), at, egui::Align2::CENTER_CENTER, |ui| {
        let response = ui_kit::icon_action(ui, tr!(app, "render.line_up_flip"), "turn_around", true, false);
        crate::scenario::publish_target("render:shot:flip", response.rect);
        turn = response.clicked();
    });
    if turn {
        let action = flip(app);
        result(app, action);
    }
}
