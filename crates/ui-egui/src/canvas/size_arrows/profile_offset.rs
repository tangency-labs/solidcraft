//! The solid Extrude's per-side allowance. It moves the outline in its own plane,
//! independently of the start and the direction in which the extrusion runs.

use cad_geom::size_walls::{SizeWall, profile_walls};
use egui::Pos2;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::{Kind as ValueKind, definition};

use super::{Size, Stand, arrow_id, pull, pulling};
use crate::SolveApp;
use crate::canvas::{
    ARROW_SHORTEST, SecondaryCanvasBox, SecondaryCanvasField, arrow_grab, arrow_scale, field_takes_keyboard, profile_plane, px_length, second_inks,
};
use crate::dialogs::{Dialog, Kind};
use crate::place_gizmo::primitive::sizes::Range;
use crate::viewport::Proj;

const KEY: &str = "profile_offset";

/// How much better another wall has to stand to be chosen over an earlier one. Opposite sides
/// of a rectangle score the same in a parallel view, and rounding would pick one or the other
/// anew on every zoom step.
const BETTER: f64 = 1.01;

/// Choose one accessible wall for the whole selection. A shared edge between two
/// picked regions disappears on extrusion, so never put the grip on that edge.
/// `kept`: the wall just pulled, which keeps the arrow while its value is typed.
fn choose(app: &SolveApp, proj: &Proj, d: &Dialog, scale: f32, mm: f64, kept: Option<SizeWall>) -> Option<SizeWall> {
    let picks = &d.inputs.first()?.items;
    let Sel::Profile { sketch, index } = picks.first()? else { return None };
    let plane = profile_plane(app, *sketch)?;
    let state = app.session.model.state();
    let profiles = &state.sketch(*sketch)?.profiles;
    let joined;
    let regions = if picks.len() == 1 {
        std::slice::from_ref(&profiles.get(*index)?.region)
    } else {
        let picked = picks
            .iter()
            .filter_map(|pick| match pick {
                Sel::Profile { sketch: id, index } if id == sketch => Some(profiles.get(*index)?.region.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        joined = solidcraft_engine::sketch::merge_regions(&picked);
        joined.as_slice()
    };
    let reach = px_length(proj, app.cam.half_height(), ARROW_SHORTEST * scale);
    let candidates = regions.iter().flat_map(|region| {
        profile_walls(plane, &region.outer, false).chain(region.holes.iter().flat_map(move |hole| profile_walls(plane, hole, true)))
    });
    // The fitted profile can put a tip under the ribbon. Check the same panels
    // and command window that cover the view, once per frame for all candidates.
    let covers = crate::shell::covered_rects(app);
    let mut best = None;
    for (wall, length) in candidates {
        let at = wall.at(mm);
        let (Some(tail), Some(tip)) = (proj.to_screen(at), proj.to_screen(at + wall.dir * reach)) else { continue };
        let span = (tip - tail).length();
        let grip = crate::canvas::arrow_tip_area(tip, scale);
        if span < super::SHORTEST || !proj.rect.contains(tip) || covers.iter().any(|r| r.intersects(grip)) {
            continue;
        }
        if kept == Some(wall) {
            return kept;
        }
        let score = length * f64::from(span);
        if best.is_none_or(|(was, _)| score > was * BETTER) {
            best = Some((score, wall));
        }
    }
    best.map(|(_, wall)| wall)
}

/// Keep the same side under the pointer until release, even if it leaves the view.
/// Keep the editor while typing a sign or a formula that has no draggable value.
#[derive(Clone, Copy)]
struct Pull {
    wall: SizeWall,
    tip: Pos2,
    held: bool,
}

pub(in crate::canvas) fn show(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
) -> Option<(egui::Rect, Option<SecondaryCanvasBox>)> {
    let Kind::Extrude { thin: false, profile_offset, .. } = &d.kind else { return None };
    let ctx = ui.ctx().clone();
    let id = arrow_id(KEY);
    let memory = id.with(d.opened);
    let old = ctx.data(|m| m.get_temp::<Pull>(memory));
    let field = id.with("value");
    let scale = arrow_scale(&ctx);
    let doc = &app.session.doc;
    let text = profile_offset.trim();
    let numeric = definition(text).map_or(text, |(_, rhs)| rhs);
    let mm = crate::length_input::eval_or_zero(doc, numeric, ValueKind::Length).ok();
    let mut grip = None;
    let mut active = old;
    if let Some(mm) = mm.filter(|v| v.is_finite())
        && (text.is_empty() || crate::dialog_pulled_parameter::may_pull(doc, text))
        && let Some(wall) = old.filter(|p| p.held).map(|p| p.wall).or_else(|| choose(app, proj, d, scale, mm, old.map(|p| p.wall)))
        && let Some(tail) = proj.to_screen(wall.at(mm))
    {
        let before = profile_offset.clone();
        let size = Size { key: KEY, wall, range: Range::SIGNED, mm: Some(mm), plain: true };
        let stand = Stand { wall: tail, clear: 0.0, runs: false };
        let drawn = pull(app, ui, painter, proj, d, &size, stand, second_inks(), grid_ctx);
        if matches!(&d.kind, Kind::Extrude { profile_offset, .. } if *profile_offset != before) {
            crate::dialog_pulled_parameter::pulled(doc, d, &before);
        }
        // A pull can change the offset before the new tip fails to project. Esc must still undo it.
        let held = pulling(&ctx, d, id);
        if let Some((from, tip)) = drawn {
            grip = Some(arrow_grab(from, tip, scale));
            if held || old.is_some() {
                active = Some(Pull { wall, tip, held });
            }
        }
    }
    let Some(mut now) = active else { return grip.map(|rect| (rect, None)) };
    let typing = ctx.memory(|m| m.has_focus(field) || m.had_focus_last_frame(field)) || (d.restore_value_focus && d.value_focus() == Some(field));
    if d.drag_undo.rests() || (!now.held && !old.is_some_and(|p| p.held) && !typing) {
        ctx.data_mut(|m| m.remove::<Pull>(memory));
        return grip.map(|rect| (rect, None));
    }
    now.held &= crate::motion::primary_dragging(&ctx, id);
    ctx.data_mut(|m| m.insert_temp(memory, now));
    field_takes_keyboard(&ctx, d, field, now.held, !now.held && old.is_some_and(|p| p.held));
    let editor = SecondaryCanvasBox {
        field: SecondaryCanvasField::ProfileOffset,
        ids: (id.with("area"), field),
        label: "ui.profile_offset",
        at: (now.tip + egui::vec2(14.0, 8.0), egui::Align2::LEFT_TOP),
        select_all: now.held,
    };
    Some((grip.unwrap_or_else(|| egui::Rect::from_two_pos(now.tip, now.tip)), Some(editor)))
}
