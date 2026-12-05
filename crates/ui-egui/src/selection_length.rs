//! The length of the selected edges, in a corner of the viewport (#6560): select one or more
//! model edges or sketch curves and their length shows without opening Measure. A circle picked
//! as the two kernel halves of its rim counts once. The corner is a preference, lower right by
//! default (Preferences › Graphics, "Selection length").

use std::collections::BTreeSet;
use std::sync::Arc;

use egui::{FontId, Rect, RichText, pos2, vec2};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use crate::SolveApp;
use solidcraft_theme::Tokens;

/// More picks than this aren't summed every time the selection changes.
const MAX_ITEMS: usize = 500;

/// The length measured for a selection, kept while the selection and the model stay the same.
/// Only the measurement is kept: the text is formatted every frame, so a change of units or
/// length decimals shows at once.
#[derive(Clone)]
struct Cached {
    selection: Vec<Sel>,
    state: Arc<ModelState>,
    measured: Option<(f64, usize)>,
}

fn polyline_len(pts: &[Vec3]) -> f64 {
    pts.windows(2).filter_map(|w| Some(w.first()?.dist(*w.get(1)?))).sum()
}

/// The total length of `selection` and how many edges or curves it is, when the selection is only
/// edges and sketch curves. Nothing for an empty selection or one with anything else in it.
pub(crate) fn measure(app: &SolveApp, st: &ModelState, selection: &[Sel]) -> Option<(f64, usize)> {
    if selection.is_empty() || selection.len() > MAX_ITEMS {
        return None;
    }
    let mut edges = BTreeSet::new();
    let mut count = 0;
    let mut total = 0.0;
    for sel in selection {
        match sel {
            Sel::Edge { body, index, .. } => {
                let m = st.body(body)?.mesh();
                // A circle's rim is one edge to the user, however many kernel edges make it.
                let rim = m.circular_rim(*index);
                let rim = if rim.is_empty() { vec![*index] } else { rim };
                if rim.iter().any(|i| edges.contains(&(body.as_str(), *i))) {
                    continue;
                }
                count += 1;
                for i in rim {
                    edges.insert((body.as_str(), i));
                    total += polyline_len(m.edges.get(i)?);
                }
            }
            Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. } => {
                let measured = app.session.measure_items(std::slice::from_ref(sel));
                total += measured.get("items")?.get(0)?.get("length_mm")?.as_f64()?;
                count += 1;
            }
            _ => return None,
        }
    }
    (total.is_finite() && count > 0).then_some((total, count))
}

/// The readout's text for the current selection, or nothing to show.
#[cfg(test)]
pub(crate) fn text(app: &SolveApp) -> Option<String> {
    let st = app.session.world_state().ok()?;
    let (length, count) = measure(app, &st, &app.session.selection)?;
    Some(format_readout(app, length, count))
}

/// The readout for `length` over `count` edges, in the design's units and length decimals.
fn format_readout(app: &SolveApp, length: f64, count: usize) -> String {
    let length = crate::prefs::show_mm(app, length, 1);
    if count == 1 {
        solidcraft_ui_text::format("selection.length", &[("length", &length)])
    } else {
        solidcraft_ui_text::format("selection.length_total", &[("length", &length), ("count", &count.to_string())])
    }
}

/// Shows the readout in the corner the preferences choose (none when it is Off), built from the UI kit's viewport status
/// container and theme tokens, like the corner legends. Only while every selected item is an edge
/// or a sketch curve: other selections show nothing and don't place the model (a face lit during a
/// joint drag must not place the world again). Not while a command dialog is open: Measure and the
/// commands that take edges show their own values.
///
/// `legends` is the area the corner legends leave free (`viewport_details::legacy_legends`), where
/// the lower-left readout goes; `view` is the 3D view, for the other corners; `taken` is what the
/// readout keeps clear of (the navigation bar, the view cube, panels, the quick measurement, the
/// frame rate, operations). Where it goes is judged on room for a long total, not on this text,
/// so the readout keeps one place as edges are added to the selection. Returns where it is drawn.
pub(crate) fn show(app: &SolveApp, ui: &egui::Ui, legends: Rect, view: Rect, taken: &[Rect]) -> Option<Rect> {
    let corner = app.preferences.selection_length_corner;
    if corner == crate::prefs::SelectionLengthCorner::Off
        || app.dialog.is_some()
        || app.session.selection.is_empty()
        || app.session.selection.len() > MAX_ITEMS
    {
        return None;
    }
    if !app.session.selection.iter().all(|s| matches!(s, Sel::Edge { .. } | Sel::SketchCurve { .. } | Sel::ExternalSketchCurve { .. })) {
        return None;
    }
    let id = egui::Id::unique("sc_selection_length");
    // A model that cannot be placed has nothing to measure.
    let Ok(state) = app.session.world_state() else { return None };
    let cached = ui.ctx().data(|d| d.get_temp::<Cached>(id));
    let measured = match cached {
        Some(c) if c.selection == app.session.selection && Arc::ptr_eq(&c.state, &state) => c.measured,
        _ => {
            let measured = measure(app, &state, &app.session.selection);
            ui.ctx().data_mut(|d| d.insert_temp(id, Cached { selection: app.session.selection.clone(), state, measured }));
            measured
        }
    };
    let (length, count) = measured?;
    let text = format_readout(app, length, count);
    let t = Tokens::get();
    let font = FontId::proportional(t.font_body);
    let margin = t.space_8;
    let width_of = |text: String| ui.fonts_mut(|f| f.layout_no_wrap(text, font.clone(), t.text).size());
    let size = width_of(text.clone()) + vec2(2.0 * margin, 2.0 * margin);
    let room = width_of(format_readout(app, 9999.999, 99)).x + 2.0 * margin;
    let area = if corner == crate::prefs::SelectionLengthCorner::BottomLeft { legends } else { view };
    if !area.is_finite() || !area.is_positive() {
        return None;
    }
    let x = if corner.right() { area.right() - t.space_12 - size.x } else { area.left() + t.space_12 };
    let y = if corner.bottom() { area.bottom() - t.space_12 - size.y } else { area.top() + t.space_12 };
    let mut r = Rect::from_min_size(pos2(x, y), size);
    // The band a long total would take, from the side the readout is held to.
    let band = |r: Rect| {
        let w = room.max(r.width());
        if corner.right() {
            Rect::from_min_max(pos2(r.right() - w, r.top()), r.right_bottom())
        } else {
            Rect::from_min_max(r.left_top(), pos2(r.left() + w, r.bottom()))
        }
    };
    // Each step clears one rectangle, moving away from the corner past it the shorter way: up past
    // the navigation bar or the quick measurement, sideways past the browser or a side panel. So
    // this ends after at most two moves per rectangle.
    for _ in 0..=2 * taken.len() {
        let b = band(r);
        let Some(o) = taken.iter().find(|o| o.is_positive() && o.expand(t.space_4).intersects(b)) else { break };
        let sideways = if corner.right() { o.left() - t.space_8 - b.right() } else { o.right() + t.space_8 - b.left() };
        let up_down = if corner.bottom() { o.top() - t.space_8 - b.bottom() } else { o.bottom() + t.space_8 - b.top() };
        r = r.translate(if sideways.abs() < up_down.abs() { vec2(sideways, 0.0) } else { vec2(0.0, up_down) });
    }
    if !area.contains_rect(r) {
        return None;
    }
    let side = if corner.right() { crate::frame::Side::Right } else { crate::frame::Side::Left };
    let container = crate::ui_kit::Container::new(ui.ctx(), crate::ui_kit::Surface::ViewportStatus);
    let result = container
        .area(egui::Id::unique("sc_selection_length_area"))
        .movable(false)
        // Its first frame is sized at this size, not egui's default, so it isn't moved to fit that.
        .default_size(r.size())
        .constrain(false)
        .fixed_pos(r.min)
        .show(ui.ctx(), |ui| {
            let frame = container.frame(ui.ctx(), t.overlay, side).inner_margin(margin);
            container.show_frame(ui, frame, area, |ui| {
                // One line, as measured above: the place was worked out for this size.
                ui.add(egui::Label::new(RichText::new(text).font(font.clone()).color(t.text)).extend());
            });
        });
    let drawn = result.response.rect;
    crate::scenario::publish_target("viewport:selection_length", drawn);
    Some(drawn)
}
