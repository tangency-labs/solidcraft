//! A single curve picked with a pen or finger offers its size through the dimension editor.
use super::*;
use solidcraft_engine::sketch::{CurveKind, Sketch};

fn selected(app: &SolveApp) -> Option<(u64, String)> {
    let sketch = app.session.active_sketch?;
    let [Sel::SketchCurve { id, sketch: owner }] = app.session.selection.as_slice() else { return None };
    owner.is_none_or(|owner| owner == sketch).then(|| (sketch, id.clone()))
}

fn direct_input(app: &SolveApp, ctx: &egui::Context) -> bool {
    use crate::input_sources::Source;
    if let Some(event) = app.pointers.frame().events.iter().rev().find(|e| e.phase == crate::input_sources::Phase::Up && e.is_primary && e.on_canvas)
    {
        return matches!(event.source, Source::Pen | Source::Touch);
    }
    app.pen_release.is_some() || ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Touch { phase: egui::TouchPhase::End, .. })))
}

/// Called after the shared picker has handled a click. Mouse selection clears the offer.
pub(crate) fn note_selection(app: &mut SolveApp, ctx: &egui::Context) {
    app.viewport.tap_size = direct_input(app, ctx).then(|| selected(app)).flatten();
}

struct Size {
    entity: String,
    kind: ConstraintKind,
    dimension_type: &'static str,
    anchor: Vec2,
    existing: Option<String>,
    param: Option<String>,
    driven: bool,
}

/// Read exact sketch geometry; display meshes never choose a size or an existing dimension.
fn size(sk: &Sketch, entity: &str) -> Option<Size> {
    let index = sk.curve_index(entity)?;
    let curve = sk.curves.get(index)?;
    if sk.groups.iter().any(|group| group.open.is_none() && group.curves.iter().any(|id| id == entity)) {
        return None;
    }
    let (mut kind, dimension_type, anchor) = match curve.kind {
        CurveKind::Line { a, b } if !curve.infinite => {
            let start = sk.point(a)?;
            let _ = sk.point(b)?;
            (ConstraintKind::Length { l: index, value: 0.0 }, "length", solidcraft_engine::sketch::point_along(sk, index, 0.5).unwrap_or(start))
        }
        CurveKind::Circle { c, .. } => {
            let center = sk.point(c)?;
            (ConstraintKind::Diameter { c: index, value: 0.0 }, "diameter", solidcraft_engine::sketch::point_along(sk, index, 0.0).unwrap_or(center))
        }
        CurveKind::Arc { c, a, .. } => {
            let _ = sk.point(c)?;
            (ConstraintKind::Radius { c: index, value: 0.0 }, "radius", sk.point(a)?)
        }
        _ => return None,
    };
    let value = solidcraft_engine::sketch::measure_dimension(sk, &kind)?;
    kind.set_value(value);
    let same_ends = |p: usize, q: usize| matches!(curve.kind, CurveKind::Line { a, b } if (p == a && q == b) || (p == b && q == a));
    let horizontal = sk.constraints.iter().any(|c| match c.kind {
        ConstraintKind::Horizontal { l } => l == index,
        ConstraintKind::HorizontalPoints { p, q } => same_ends(p, q),
        _ => false,
    });
    let vertical = sk.constraints.iter().any(|c| match c.kind {
        ConstraintKind::Vertical { l } => l == index,
        ConstraintKind::VerticalPoints { p, q } => same_ends(p, q),
        _ => false,
    });
    let measures = |kind: &ConstraintKind| match (kind, &curve.kind) {
        (ConstraintKind::Length { l, .. }, CurveKind::Line { .. }) => *l == index,
        (ConstraintKind::Distance { p, q, .. }, CurveKind::Line { .. }) => same_ends(*p, *q),
        (ConstraintKind::DistanceX { p, q, .. }, CurveKind::Line { .. }) => horizontal && same_ends(*p, *q),
        (ConstraintKind::DistanceY { p, q, .. }, CurveKind::Line { .. }) => vertical && same_ends(*p, *q),
        (ConstraintKind::Radius { c, .. } | ConstraintKind::Diameter { c, .. }, CurveKind::Circle { .. } | CurveKind::Arc { .. }) => *c == index,
        _ => false,
    };
    // Prefer a driving size if a reference dimension measures this item as well.
    let existing = sk.constraints.iter().filter(|c| measures(&c.kind)).min_by_key(|c| c.driven);
    Some(Size {
        entity: entity.to_string(),
        kind: existing.map_or(kind, |c| c.kind.clone()),
        dimension_type,
        anchor,
        existing: existing.map(|c| c.id.clone()),
        param: existing.and_then(|c| c.param.clone()),
        driven: existing.is_some_and(|c| c.driven),
    })
}

fn open(app: &mut SolveApp, size: Size, at: Vec2, screen: Pos2) -> bool {
    if let Some(id) = size.existing {
        return open_drawn_editor(
            app,
            Drawn {
                id,
                param: size.param,
                driven: None,
                text: Rect::from_center_size(screen, vec2(1.0, 1.0)),
                segs: vec![],
                marks: vec![],
                extension_segs: 0,
                at,
                straight: None,
            },
            true,
        );
    }
    let Some(sketch) = app.session.active_sketch else { return false };
    // A quick edit never adds a reference dimension when the size is already fixed.
    match draft_of_kind(app, sketch, &[size.entity], Some(at), DimensionOrientation::Aligned, false, None, Some(size.dimension_type)) {
        Ok((param, expr, draft)) if !draft.driven => {
            open_draft(param, expr, draft);
            true
        }
        _ => {
            app.set_status(tr!("ui.sketch_tap_size_fixed"), false);
            false
        }
    }
}

pub(crate) fn show(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj) {
    if app.viewport.tap_size.is_none() {
        return;
    }
    let mouse_used = app
        .pointers
        .frame()
        .events
        .iter()
        .rev()
        .find(|event| event.on_canvas)
        .is_some_and(|event| event.source == crate::input_sources::Source::Mouse);
    if selected(app) != app.viewport.tap_size || app.tool.is_some() || app.dialog.is_some() || mouse_used {
        app.viewport.tap_size = None;
        return;
    }
    if editing() || crate::viewport::sketch_dragging(app) {
        return;
    }
    let Some((sketch, entity)) = app.viewport.tap_size.as_ref() else { return };
    let state = crate::open_meshing::shown_world(app);
    let Some(solved) = state.sketch(*sketch) else { return };
    let Some(size) = size(&solved.sketch, entity) else { return };
    let Some(anchor) = proj.to_screen(solved.plane.to_world(size.anchor)) else { return };
    if !proj.rect.contains(anchor) {
        return;
    }
    let text = label(
        &size.kind,
        size.param.as_deref().and_then(|p| app.session.doc.param(p)).map(|p| p.expr.as_str()),
        size.driven,
        &app.session.doc.units,
        app.preferences.length_decimals,
        app.preferences.angle_decimals,
    );
    let text = canvas_label(text, &app.session.doc.units, app.ui.dimension_hide_design_unit);
    let drawable =
        app.viewport.layout.as_ref().map(|layout| layout.drawable).filter(|rect| rect.is_finite() && rect.is_positive()).unwrap_or(proj.rect);
    let at = (anchor + vec2(20.0, -56.0)).clamp(drawable.min, (drawable.max - vec2(100.0, 48.0)).max(drawable.min));
    let mut clicked = None;
    Container::new(ui.ctx(), Surface::Canvas).area(egui::Id::unique("sc_tap_size")).fixed_pos(at).order(egui::Order::Background).show(
        ui.ctx(),
        |ui| {
            crate::ui_kit::scope(ui, |ui| {
                let rect = ui.allocate_space(vec2(88.0, 44.0)).1;
                let response = crate::ui_kit::button_at(ui, "tap_size", rect, &text, crate::ui_kit::Button::Normal)
                    .backing_on_hover_text(tr!("ui.sketch_tap_size"));
                crate::scenario::publish_target("sketch:tap_size", response.rect);
                if response.clicked() && direct_input(app, ui.ctx()) {
                    clicked = Some(response.rect.center());
                }
            });
        },
    );
    if let Some(screen) = clicked {
        let (origin, direction) = proj.ray(screen);
        if let Some(at) = crate::sketch_cursor_readout::plane_point(&solved.plane, origin, direction) {
            open(app, size, at, screen);
        }
    }
}
