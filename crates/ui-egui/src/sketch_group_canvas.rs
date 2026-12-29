//! What a sketch group shows on the canvas while its sketch is edited: one glyph beside its
//! origin, and a light outline round its curves while the pointer is over one of them or over the
//! glyph. A click on the glyph selects the group's members, a right-click opens the group's menu
//! and a double-click opens Group Properties. The constraints a group holds are hidden, or drawn faded
//! by [`HELD_FADE`] when the group shows them ([`hidden_set`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use egui::{Pos2, Stroke};
use solidcraft_engine::doc::SolvedSketch;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::selection::nearest_glyph;
use crate::viewport::{Hit, Proj};

/// The share of its usual colour a constraint glyph or dimension a group holds is drawn in.
pub(crate) const HELD_FADE: f32 = 0.45;

thread_local! {
    /// The group glyphs drawn last frame: the group's id and the glyph's centre.
    static DRAWN: RefCell<Vec<(String, Pos2)>> = const { RefCell::new(Vec::new()) };
    /// `DRAWN` of the other views ([`crate::per_view`]).
    static DRAWN_KEPT: RefCell<crate::per_view::Kept<(String, Pos2)>> = const { RefCell::new(crate::per_view::Kept::new()) };
}

/// The ids of the constraints the sketch's groups hold, looked up once a frame.
pub(crate) fn held_set(sk: &solidcraft_engine::sketch::Sketch) -> HashSet<&str> {
    sk.groups.iter().filter(|b| !b.is_open()).flat_map(|b| sk.group_held_constraint_ids(b)).collect()
}

/// The ids of the constraints held by groups that hide them: not drawn, hovered or picked.
pub(crate) fn hidden_set(sk: &solidcraft_engine::sketch::Sketch) -> HashSet<&str> {
    sk.groups.iter().filter(|b| !b.is_open() && !b.show_held).flat_map(|b| sk.group_held_constraint_ids(b)).collect()
}

/// Whether a group holds every constraint of a glyph's `group` (in [`held_set`] or
/// [`hidden_set`]).
pub(crate) fn held(held: &HashSet<&str>, group: &[String]) -> bool {
    !held.is_empty() && !group.is_empty() && group.iter().all(|id| held.contains(id.as_str()))
}

/// The group whose curve (a member or its axis) the pointer is over.
fn hovered_curve_group(app: &SolveApp, ss: &SolvedSketch) -> Option<String> {
    let Some(Hit::SketchCurve { sketch, id, .. }) = &app.viewport.hover else { return None };
    (*sketch == ss.feature).then(|| ss.sketch.group_of(id).map(|b| b.id.clone())).flatten()
}

/// Paint each group's glyph beside its origin, clear of the constraint glyphs at `taken`, and
/// the outline of the group under the pointer. `glyph` is the side of a glyph in pixels. Returns
/// the label of the glyph under the pointer and that glyph's centre.
pub(crate) fn paint(
    app: &SolveApp,
    ss: &SolvedSketch,
    painter: &egui::Painter,
    proj: &Proj,
    glyph: f32,
    hover: Option<Pos2>,
    taken: &[Pos2],
) -> Option<(String, Pos2)> {
    let sk = &ss.sketch;
    if sk.groups.is_empty() {
        DRAWN.with(|d| d.borrow_mut().clear());
        return None;
    }
    let tk = solidcraft_theme::Tokens::get();
    let index: HashMap<&str, usize> = sk.curves.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    let mut drawn: Vec<(String, Pos2)> = Vec::new();
    for group in &sk.groups {
        let Some(origin) = index.get(group.axis.as_str()).and_then(|a| sk.polyline(*a).first().copied()) else { continue };
        let Some(base) = proj.to_screen(ss.plane.to_world(origin)) else { continue };
        let free = |p: Pos2| nearest_glyph(taken.iter().copied().chain(drawn.iter().map(|(_, q)| *q)).map(|q| ((), q)), p, glyph + 1.0).is_none();
        // Below left of the origin and stepping left, as far as the view lets it; near an edge
        // it steps right, or goes above the origin, so the whole glyph stays in view.
        let fits = |p: Pos2| proj.rect.contains_rect(egui::Rect::from_center_size(p, egui::vec2(glyph, glyph)));
        let step = egui::vec2(glyph + 2.0, 0.0);
        let (below, above) = (base + egui::vec2(-0.7, 0.7) * (glyph * 1.1), base + egui::vec2(0.7, -0.7) * (glyph * 1.1));
        let tries: Vec<Pos2> = [(below, -1.0), (below, 1.0), (above, 1.0), (above, -1.0)]
            .into_iter()
            .flat_map(|(from, side)| (0..8).map(move |k| from + step * (side * k as f32)))
            .collect();
        let at = tries
            .iter()
            .copied()
            .find(|p| fits(*p) && free(*p))
            .or_else(|| tries.iter().copied().find(|p| fits(*p)))
            .unwrap_or_else(|| below.clamp(proj.rect.min + egui::Vec2::splat(glyph / 2.0), proj.rect.max - egui::Vec2::splat(glyph / 2.0)));
        drawn.push((group.id.clone(), at));
    }
    let on_glyph = hover.and_then(|h| nearest_glyph(drawn.iter().map(|(id, q)| (id.as_str(), *q)), h, glyph * 0.6));
    let tip = on_glyph.and_then(|(id, at)| sk.groups.iter().find(|b| b.id == id).map(|b| (label(b), at)));
    let lit = on_glyph.map(|(id, _)| id.to_string()).or_else(|| hovered_curve_group(app, ss));
    if let Some(group) = lit.as_deref().and_then(|id| sk.groups.iter().find(|b| b.id == id)) {
        let mut budget = solidcraft_engine::render::SamplingBudget::new(32_768, 65_536);
        let outline = Stroke::new(6.0, tk.sketch_group.gamma_multiply(0.3));
        for curve in group.curves.iter().chain(std::iter::once(&group.axis)).filter_map(|id| index.get(id.as_str())) {
            crate::tools::paint_curve(sk, *curve, &ss.plane, painter, proj, outline, &mut budget);
        }
    }
    for (id, at) in &drawn {
        let lit = lit.as_deref() == Some(id.as_str());
        let r = egui::Rect::from_center_size(*at, egui::vec2(glyph, glyph));
        painter.rect_filled(r, tk.radius_sm.saturating_sub(1), if lit { tk.accent_soft } else { tk.glyph_bg });
        painter.rect_stroke(
            r,
            tk.radius_sm.saturating_sub(1),
            Stroke::new(1.0, if lit { tk.sketch_group } else { tk.glyph_edge }),
            egui::StrokeKind::Inside,
        );
        crate::icons::paint_icon(painter, r.shrink(2.0 * glyph / 15.0), "c_group", 1.0);
        crate::scenario::publish_handle(&format!("sketch:group-glyph:{id}"), *at);
    }
    DRAWN.with(|d| *d.borrow_mut() = drawn);
    tip
}

/// A group glyph's label: the group's name, its scale and how many curves it holds, and that a
/// double-click edits it.
pub(crate) fn label(group: &solidcraft_engine::sketch::SketchGroup) -> String {
    let scale = solidcraft_ui_text::tr(match group.scale {
        solidcraft_engine::sketch::GroupScale::Fixed => "ui.group_glyph_scale_fixed",
        solidcraft_engine::sketch::GroupScale::Free => "ui.group_glyph_scale_free",
    });
    let count = group.curves.len();
    solidcraft_ui_text::format(
        if count == 1 { "ui.group_glyph_tip_one" } else { "ui.group_glyph_tip_other" },
        &[("name", &crate::sketch_group_tree::label(group)), ("scale", scale), ("count", &count.to_string())],
    )
}

/// The glyphs are those view `to` drew ([`crate::per_view`]).
pub(crate) fn turn_view(from: crate::per_view::View, to: crate::per_view::View) {
    crate::per_view::turn(&DRAWN, &DRAWN_KEPT, from, to);
}

/// Forget the glyphs, for a frame that draws none.
pub(crate) fn clear() {
    DRAWN.with(|d| d.borrow_mut().clear());
}

/// The group whose glyph is under a screen position (its id).
pub(crate) fn glyph_at(pos: Pos2) -> Option<String> {
    let reach = crate::sketch_tools::glyph_px_now() * 0.6;
    DRAWN.with(|d| nearest_glyph(d.borrow().iter().map(|(id, q)| (id.as_str(), *q)), pos, reach).map(|(id, _)| id.to_owned()))
}

/// Double-click on a group's glyph: Group Properties.
pub(crate) fn double_click(app: &mut SolveApp, pos: Pos2) -> bool {
    crate::viewport::sketch_group_glyph_at(app, pos, None).is_some_and(|id| crate::sketch_modify_ui::edit_group(app, &id))
}
