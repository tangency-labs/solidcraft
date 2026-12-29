//! Temporary length and angle values for an existing line's endpoint drag.
//! Only the drag target changes. The ordinary live solve still owns the sketch,
//! and releasing the point never creates a driving dimension from the readout.

use super::*;
use crate::ui_kit::{Container, Surface};
use cad_geom::sketch::{line_dimensions, line_endpoint, line_matches_dimensions};
use solidcraft_engine::doc::{SolvedSketch, expr::Kind};
use solidcraft_engine::sketch::{ConstraintKind, Sketch};

fn line(sk: &Sketch, index: usize) -> Option<[usize; 2]> {
    let c = sk.curves.get(index)?;
    let CurveKind::Line { a, b } = c.kind else { return None };
    (!c.fixed && !c.infinite && c.link.is_none() && c.spline_guide_owner().is_none() && !sk.is_ellipse_axis(index)).then_some([a, b])
}

fn selected_line(app: &SolveApp, ss: &SolvedSketch) -> Option<usize> {
    let mut selected = app.session.selection.iter().filter_map(|s| match s {
        Sel::SketchCurve { sketch, id } if sketch.is_none_or(|s| s == ss.feature) => ss.sketch.curve_index(id),
        _ => None,
    });
    let i = selected.next()?;
    selected.next().is_none().then_some(i)
}

/// At a shared point only an explicit line selection says which length to edit.
fn owner(app: &SolveApp, ss: &SolvedSketch, point: usize) -> Option<usize> {
    let sk = &ss.sketch;
    let owns = |i| line(sk, i).is_some_and(|ends| ends.contains(&point));
    if let Some(i) = selected_line(app, ss).filter(|&i| owns(i)) {
        return Some(i);
    }
    let mut curves = sk.curves.iter().enumerate().filter(|(_, c)| match c.kind {
        CurveKind::Line { a, b } => a == point || b == point,
        _ => c.kind.uses(point),
    });
    let (i, _) = curves.next()?;
    (curves.next().is_none() && owns(i)).then_some(i)
}

fn movable(ss: &SolvedSketch, i: usize) -> bool {
    let sk = &ss.sketch;
    !sk.view.hide_points
        && !sk.view.three_d
        && i != 0
        && sk.points.get(i).is_some_and(|p| {
            p.link.is_none()
                && !sk.point_locked(i)
                && !ss.report.point_determined.get(i).copied().unwrap_or(false)
                && sk.closed_group_with(&p.id).is_none()
        })
}

pub(super) struct Drag {
    viewport: egui::ViewportId,
    ends: [usize; 2],
    original: [Vec2; 2],
    fixed: [bool; 2],
    axis: Option<bool>,
    field: usize,
    typed: [String; 2],
    checkpoint: u64,
}

pub(super) fn begin(app: &mut SolveApp, viewport: egui::ViewportId) -> Option<Drag> {
    let (id, _, None, _, false) = app.viewport.point_drag.as_ref()? else { return None };
    let world = crate::open_meshing::shown_world(app);
    let ss = world.sketch(crate::sketch_view::active_sketch(app)?)?;
    let sk = &ss.sketch;
    let tip = sk.resolve_point(id)?;
    if !movable(ss, tip) {
        return None;
    }
    let index = owner(app, ss, tip)?;
    let [a, b] = line(sk, index)?;
    let base = if a == tip { b } else { a };
    let original = [sk.point(base)?, sk.point(tip)?];
    let pair = |p, q| (p == a && q == b) || (p == b && q == a);
    let mut axis = None;
    let mut fixed = [false; 2];
    for c in sk.constraints.iter().filter(|c| !c.driven) {
        match c.kind {
            ConstraintKind::Horizontal { l } if l == index => axis = Some(true),
            ConstraintKind::Vertical { l } if l == index => axis = Some(false),
            ConstraintKind::HorizontalPoints { p, q } if pair(p, q) => axis = Some(true),
            ConstraintKind::VerticalPoints { p, q } if pair(p, q) => axis = Some(false),
            ConstraintKind::Length { l, .. } if l == index => fixed[0] = true,
            ConstraintKind::Distance { p, q, .. } if pair(p, q) => fixed[0] = true,
            ConstraintKind::LineAngle { l, .. } if l == index => fixed[1] = true,
            _ => {}
        }
    }
    fixed[1] |= axis.is_some();
    if fixed == [true, true] {
        return None;
    }
    let checkpoint = app.session.execute("edit.checkpoint", &json!({"held":true})).ok()?["checkpoint"].as_u64()?;
    Some(Drag { viewport, ends: [base, tip], original, fixed, axis, field: usize::from(fixed[0]), typed: Default::default(), checkpoint })
}

impl Drag {
    fn values(&self, app: &SolveApp) -> Option<[Option<f64>; 2]> {
        let mut values = [None; 2];
        for (i, kind) in [Kind::Length, Kind::Angle].into_iter().enumerate() {
            if !self.typed[i].is_empty() {
                let text = self.typed[i].trim();
                let decimal = text.replace(',', ".");
                let input = if decimal.parse::<f64>().is_ok() { &decimal } else { text };
                let value = crate::length_input::eval(&app.session.doc, input, kind).ok()?;
                if !value.is_finite() || (i == 0 && value <= 0.0) {
                    return None;
                }
                values[i] = Some(value);
            }
        }
        Some(values)
    }

    pub(super) fn typing(&self) -> bool {
        self.typed.iter().any(|v| !v.is_empty())
    }

    /// With one value supplied the other continues to come from the pointer.
    /// On an aligned line, keep the far end still even if the hand wanders off axis.
    pub(super) fn target(&self, app: &SolveApp, pointer: Vec2) -> Vec2 {
        let Some([mut length, mut angle]) = self.values(app) else { return self.original[1] };
        if self.fixed[0] {
            length = Some(line_dimensions(self.original).0);
        } else if self.fixed[1] && self.axis.is_none() {
            angle = Some(line_dimensions(self.original).1);
        }
        line_endpoint(self.original, pointer, self.axis, length, angle)
    }

    fn solved(&self, app: &SolveApp) -> Option<(Vec2, Vec2)> {
        let world = crate::open_meshing::session_world(&app.session);
        let ss = world.sketch(crate::sketch_view::active_sketch(app)?)?;
        Some((ss.sketch.point(self.ends[0])?, ss.sketch.point(self.ends[1])?))
    }

    fn matches(&self, app: &SolveApp) -> bool {
        let Some([length, angle]) = self.values(app) else { return false };
        let Some((base, tip)) = self.solved(app) else { return false };
        line_matches_dimensions([base, tip], length, angle)
    }
}

/// The first history command during a gesture gives up just that gesture.
/// Both immediate and deferred commands pass here before the undo stack moves.
/// Otherwise a later Escape could restore a checkpoint from before Undo.
pub(crate) fn take_history(app: &mut SolveApp, id: &str) -> bool {
    if app.viewport.endpoint_drag.is_none() || !(id.eq_ignore_ascii_case("edit.undo") || id.eq_ignore_ascii_case("edit.redo")) {
        return false;
    }
    cancel_drag(app);
    true
}

fn cancel_drag(app: &mut SolveApp) {
    let _ = app.session.execute("sketch.drag_end", &json!({}));
    end(app, true);
    app.viewport.point_drag = None;
    crate::drag_snap::reset_drag();
}

/// Reserve keys only for the canvas that owns this gesture, before CAD shortcuts.
pub(crate) fn keys(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let Some(drag) = app.viewport.endpoint_drag.as_ref() else { return false };
    if drag.viewport != ctx.viewport_id()
        || app.viewport.point_drag.is_none()
        || app.tool.is_some()
        || app.dialog.is_some()
        || crate::ui_kit::input_blocked()
        || ctx.text_edit_focused()
        || app.ui.palette_open
    {
        return false;
    }
    // Handle the chord here too. While a button is held, the toolbar can
    // defer keyboard commands. A tap may also release Ctrl in this frame.
    let history = ctx.input(|input| {
        input.events.iter().any(|e| {
            let egui::Event::Key { key, modifiers, pressed: true, .. } = e else { return false };
            modifiers.command
                && !modifiers.alt
                && crate::keymap::commands_for(app, &crate::keymap::key_name(*key, *modifiers))
                    .iter()
                    .any(|id| matches!(*id, "edit.undo" | "edit.redo"))
        })
    });
    if !history && ctx.input(|input| input.modifiers.command && !input.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))) {
        return false;
    }
    let Some(drag) = app.viewport.endpoint_drag.as_mut() else { return false };
    let mut cancel = history;
    let mut accept = false;
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            let value = &mut drag.typed[drag.field];
            match event {
                egui::Event::Key { modifiers, .. } if history && modifiers.command => return false,
                egui::Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => match key {
                    egui::Key::Escape => cancel = true,
                    egui::Key::Enter => accept = true,
                    // Always move focus. Digits intended for a fixed angle must
                    // never get appended to the length (or conversely).
                    egui::Key::Tab => drag.field = 1 - drag.field,
                    egui::Key::Backspace => {
                        value.pop();
                    }
                    egui::Key::Delete => value.clear(),
                    _ => {}
                },
                egui::Event::Text(text) | egui::Event::Paste(text) => {
                    if drag.fixed[drag.field] {
                        return false;
                    }
                    // Keep the complete expression: dropping separators or a unit
                    // from a paste could turn "1/2" into 12 or "1 in" into 1 mm.
                    if value.len().saturating_add(text.len()) <= 32 && !text.contains(char::is_control) {
                        value.push_str(text);
                    } else {
                        *value = "…".into();
                    }
                }
                _ => return true,
            }
            false
        });
    });
    if cancel {
        cancel_drag(app);
        app.esc_handled = true;
    }
    if cancel || accept {
        ctx.stop_dragging();
    }
    true
}

pub(crate) fn end(app: &mut SolveApp, cancel: bool) {
    let Some(drag) = app.viewport.endpoint_drag.take() else { return };
    let refused = !cancel && drag.typing() && !drag.matches(app);
    let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint":drag.checkpoint,"forget":!(cancel || refused)}));
    if refused {
        app.set_status(tr!("sketch.endpoint.refused"), true);
    }
}

/// Enlarge only the relevant ends. The normal sketch point hit test still
/// decides who takes the press, including the preference for movable points.
pub(super) fn show(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some(sid) = crate::sketch_view::active_sketch(app) else { return };
    if app.tool.is_some() || app.dialog.is_some() || crate::selection_mode::kinds(app) & crate::selection::SKETCH_POINTS == 0 {
        return;
    }
    let world = crate::open_meshing::shown_world(app);
    let Some(ss) = world.sketch(sid) else { return };
    let sk = &ss.sketch;
    let t = Tokens::get();
    let drag = app.viewport.endpoint_drag.as_ref();
    let (ends, hot) = if let Some(d) = drag {
        (d.ends, Some(d.ends[1]))
    } else {
        if sketch_dragging(app) || sk.view.hide_points || sk.view.three_d {
            return;
        }
        let (curve, hot) = match &app.viewport.hover {
            Some(Hit::SketchPoint { sketch, id, .. }) if *sketch == sid => {
                let p = sk.resolve_point(id);
                (p.and_then(|i| owner(app, ss, i)), p)
            }
            Some(Hit::SketchCurve { sketch, id, .. } | Hit::SketchMidpoint { sketch, id, .. }) if *sketch == sid => (sk.curve_index(id), None),
            _ => (selected_line(app, ss), None),
        };
        let Some(ends) = curve.and_then(|i| line(sk, i)) else { return };
        (ends, hot)
    };
    for i in ends {
        let Some(p) = sk.points.get(i) else { continue };
        if drag.is_none() && (!movable(ss, i) || !dragged_with(app, &p.id).is_empty() || owner(app, ss, i).and_then(|c| line(sk, c)) != Some(ends)) {
            continue;
        }
        let Some(at) = proj.to_screen(ss.plane.to_world(p.pos)) else { continue };
        if hot == Some(i) {
            painter.ctx().set_cursor_icon(if drag.is_some() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
            painter.circle(at, t.space_6, t.sel_edge, Stroke::new(1.5, t.panel));
        } else if drag.is_none() {
            painter.circle(at, t.space_4, t.panel, Stroke::new(2.0, t.sel_edge));
        }
        crate::scenario::publish_handle(&format!("sketch_endpoint:{}", p.id), at);
    }
    if let Some(drag) = drag
        && let Some((base, tip)) = drag.solved(app)
    {
        let project = |p| {
            proj.to_screen(ss.plane.to_world(p))
                .filter(|p| p.is_finite())
                .unwrap_or_else(|| painter.ctx().pointer_hover_pos().unwrap_or(proj.rect.center()))
        };
        readout(app, painter, drag, [project(base), project(tip)], [base, tip]);
    }
}

fn readout(app: &SolveApp, painter: &egui::Painter, drag: &Drag, segment: [Pos2; 2], ends: [Vec2; 2]) {
    let t = Tokens::get();
    let mut text = egui::text::LayoutJob::default();
    let (length, angle) = line_dimensions(ends);
    let degrees = angle.to_degrees();
    let precision = usize::from(app.preferences.angle_decimals).min(6);
    let live = [crate::prefs::show_mm(app, length, 1), format!("{degrees:.precision$}°")];
    let valid = !drag.typing() || drag.matches(app);
    for (i, label) in [tr!("ui.length"), tr!("ui.angle")].into_iter().enumerate() {
        let typed = &drag.typed[i];
        let value = if typed.is_empty() {
            live[i].clone()
        } else if typed.replace(',', ".").parse::<f64>().is_ok() {
            if i == 0 { format!("{typed} {}", crate::length_input::unit(&app.session.doc)) } else { format!("{typed}°") }
        } else {
            typed.clone()
        };
        let (background, color) = if !typed.is_empty() && !valid {
            (t.panel, t.error)
        } else if drag.field == i {
            (t.accent, t.on_accent)
        } else if drag.fixed[i] {
            (t.panel, t.text_dim)
        } else {
            (t.panel, t.text)
        };
        let suffix = if drag.fixed[i] { format!(" · {}", tr!("sketch.rectangle.fixed")) } else { String::new() };
        text.append(
            &format!(" {label}  {value}{suffix} "),
            if i == 0 { 0.0 } else { t.space_6 },
            egui::TextFormat { font_id: FontId::proportional(t.font_body), color, background, ..Default::default() },
        );
    }
    if !drag.fixed.contains(&true) || drag.fixed[drag.field] {
        text.append(tr!("sketch.endpoint.tab"), t.space_8, egui::TextFormat::simple(FontId::proportional(t.font_small), t.text_dim));
    }
    let ctx = painter.ctx();
    let host = Container::new(ctx, Surface::Canvas);
    let frame = host.frame(ctx, t.panel, crate::frame::Side::Right).inner_margin(t.space_6);
    if let Some(layout) = &app.viewport.layout {
        text.wrap.max_width = (layout.drawable.width() - frame.total_margin().sum().x - t.space_12).max(t.space_24);
    }
    let galley = painter.layout_job(text);
    let size = galley.size() + frame.total_margin().sum();
    let Some(pos) = crate::sketch_dims::endpoint_readout(app, segment, size, ctx.pointer_hover_pos()) else { return };
    host.area(egui::Id::unique("sketch_endpoint_values")).interactable(false).fixed_pos(pos).order(egui::Order::Background).show(ctx, |ui| {
        Container::show_backing(ui, frame, |ui| {
            let label = ui.label(galley);
            crate::scenario::publish_rect("sketch_endpoint:values", label.rect);
        });
    });
}
