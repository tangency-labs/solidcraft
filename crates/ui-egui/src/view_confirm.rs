//! OK and Cancel in the view's corner (Preferences › Interface, #6709). While a dialog is open,
//! a check and a cross at the top right of the view do what the dialog's own OK and Cancel do,
//! and the check greys out whenever the dialog's OK does. While a sketch is open without a
//! dialog, they are Finish Sketch and Cancel Sketch, as on the ribbon, except that while a tool
//! is out the cross first cancels it, as one Esc does. The axis view moves down
//! below the pair while it is shown (`viewport_layout::Layout::with_content`), and the pair is
//! one of the shell's covered rects, so a click on it never picks or navigates.
//!
//! Done, beside the axis view, is for a pen or a finger, which have no Esc: it shows
//! while a sketch tool runs and the last press wasn't a mouse's. It leaves the tool and stays in
//! the sketch.

use crate::ui_kit::BackingTooltipExt as _;
use egui::{Rect, Sense, vec2};

use crate::SolveApp;
use crate::ui_kit::{Action, Container, Surface};
use solidcraft_theme::Tokens;

/// Each target's side: large enough to hit without aiming.
const TARGET: f32 = 40.0;

/// What the pair answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answers {
    /// The open dialog's OK and Cancel (also inside a sketch).
    Dialog,
    /// Finish Sketch and Cancel Sketch.
    Sketch,
}

fn answers(app: &SolveApp) -> Option<Answers> {
    if !app.preferences.view_confirm_corner || app.home.open || crate::render_workspace::active(app) {
        return None;
    }
    match &app.dialog {
        Some(dialog) => crate::dialogs::corner_confirms(dialog).then_some(Answers::Dialog),
        None => app.session.active_sketch.is_some().then_some(Answers::Sketch),
    }
}

/// The pair's size while it is shown, else zero: the view's layout keeps the corner for it.
pub(crate) fn size(app: &SolveApp) -> egui::Vec2 {
    if answers(app).is_none() {
        return egui::Vec2::ZERO;
    }
    shown_size()
}

/// The pair's size whenever it shows.
pub(crate) fn shown_size() -> egui::Vec2 {
    let t = Tokens::get();
    vec2(TARGET * 2.0 + t.space_4 * 3.0, TARGET + t.space_4 * 2.0)
}

/// Where the pair is while it is shown.
pub(crate) fn rect(app: &SolveApp) -> Option<Rect> {
    answers(app)?;
    app.viewport.layout.as_ref().map(|layout| layout.confirm).filter(|r| r.is_finite() && r.is_positive())
}

/// One of the pair: what it answers, where, its icon, the action its tooltip names and whether
/// it can be clicked.
struct Choice {
    action: Action,
    key: &'static str,
    icon: &'static str,
    label: &'static str,
    enabled: bool,
}

/// Draws the pair and Done, and answers a click on them.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    show_pair(app, ctx);
    show_done(app, ctx);
}

/// Where Done was painted, while there is a sketch tool for it to leave.
pub(crate) fn done_rect(app: &SolveApp) -> Option<Rect> {
    app.viewport.done.filter(|_| leavable(app))
}

/// Whether `pos` is on Done.
pub(crate) fn over_done(app: &SolveApp, pos: egui::Pos2) -> bool {
    done_rect(app).is_some_and(|done| done.contains(pos))
}

/// A sketch tool runs, with no dialog or page over it that has its own way out.
fn leavable(app: &SolveApp) -> bool {
    app.tool.is_some() && app.session.active_sketch.is_some() && app.dialog.is_none() && !app.home.open && !crate::render_workspace::active(app)
}

/// Beside the axis view, else beside the pair, else in the corner they would have: the nearest
/// free place to it, or none where the view has no room (the Sketch Palette still has its Done).
fn done_place(app: &SolveApp, size: egui::Vec2) -> Option<Rect> {
    use crate::panel_runtime::{egui_rect, logical_rect};
    let t = Tokens::get();
    let layout = app.viewport.layout.as_ref()?;
    let view = layout.viewport;
    let beside = [layout.axis_view, layout.confirm].into_iter().find(|r| r.is_finite() && r.is_positive());
    let min = match beside {
        Some(r) if r.center().x < view.center().x => r.right_top() + vec2(t.space_8, t.space_4),
        Some(r) => r.left_top() + vec2(-t.space_8 - size.x, t.space_4),
        None => view.right_top() + vec2(-t.space_8 - size.x, t.space_8),
    };
    let wanted = Rect::from_min_size(min, size);
    let center = solidcraft_engine::panels::Point { x: wanted.center().x, y: wanted.center().y };
    layout.usable.as_ref()?.place_footprint(logical_rect(wanted).size, center, t.space_4).map(egui_rect)
}

/// Draws Done and, on a tap, accepts an open dimension value and puts the tool down as the Sketch
/// Palette's Done does.
fn show_done(app: &mut SolveApp, ctx: &egui::Context) {
    // It comes and goes between presses, never under one: the tap that brings it out stays the
    // tool's, and a mouse click on a Done still showing counts.
    let pressing = ctx.input(|i| i.pointer.any_down() || i.pointer.any_released());
    let shown = if pressing { app.viewport.done.is_some() } else { app.pressed_by_hand };
    if pressing {
        ctx.request_repaint();
    }
    app.viewport.done = None;
    if !shown || !leavable(app) {
        return;
    }
    let icon = app.tool.as_ref().and_then(|tool| solidcraft_engine::find_command(tool.cmd)).map_or("finish", |spec| spec.icon);
    let label = tr!("ui.dialog_done");
    let width = crate::ui_kit::icon_label_width_in(&ctx.layer_painter(egui::LayerId::background()), label, Some(icon), true);
    let Some(rect) = done_place(app, vec2(width, TARGET)) else { return };
    let mut clicked = false;
    let area = Container::new(ctx, Surface::Navigation).area(egui::Id::unique("sc_view_done"));
    area.order(egui::Order::Middle).fixed_pos(rect.min).fade_in(false).show(ctx, |ui| {
        let button = crate::ui_kit::tall_icon_label_action(ui, label, icon, TARGET);
        clicked = button.clicked();
        if ui.is_visible() && !ui.is_sizing_pass() {
            app.viewport.done = Some(button.rect);
            crate::scenario::publish_target("view:done", button.rect);
            crate::scenario::publish_rect("view:done", button.rect);
        }
    });
    if clicked && crate::dim_view::accept_for_done(app) {
        crate::toolbar::finish_tool(app);
        // What the tool asked for next ("Dimension is still on…") is over with it.
        if app.tool.is_none() && app.status_is_tool_hint {
            app.status = None;
        }
    }
}

/// Draws the pair and answers a click. A dialog's answer waits for `dialogs::show` in this frame
/// (`ViewportState::corner`), which acts on it as on its own OK and Cancel; a sketch's runs at
/// once, the way the ribbon's Finish Sketch and Cancel do (a refusal shows as their errors do).
fn show_pair(app: &mut SolveApp, ctx: &egui::Context) {
    app.viewport.host_confirm = Some(Rect::NOTHING);
    let (Some(answers), Some(rect)) = (answers(app), rect(app)) else { return };
    let choices = match answers {
        Answers::Dialog => {
            let (ok, cancel) = app.dialog.as_ref().map_or(("OK", "Cancel"), |dialog| crate::dialogs::action_labels(&dialog.kind));
            [
                Choice {
                    action: Action::Ok,
                    key: "view:confirm:ok",
                    icon: "finish",
                    label: if ok.is_empty() { "OK" } else { ok },
                    enabled: app.viewport.corner_ok,
                },
                Choice { action: Action::Cancel, key: "view:confirm:cancel", icon: "close", label: cancel, enabled: true },
            ]
        }
        Answers::Sketch => {
            let command = |id: &str| solidcraft_engine::find_command(id).map(|spec| (spec.label, spec.info(&app.session).enabled));
            let (finish, finish_enabled) = command("sketch.finish").unwrap_or(("Finish Sketch", false));
            // While a tool or a drag is unfinished, the cross cancels that first, as one Esc does;
            // the next click cancels the sketch.
            let (cancel, cancel_enabled) =
                if crate::toolbar::unfinished(app) { ("Cancel", true) } else { command("sketch.cancel").unwrap_or(("Cancel Sketch", false)) };
            [
                Choice { action: Action::Ok, key: "view:confirm:ok", icon: "finish", label: finish, enabled: finish_enabled },
                Choice { action: Action::Cancel, key: "view:confirm:cancel", icon: "sketch_cancel", label: cancel, enabled: cancel_enabled },
            ]
        }
    };
    let t = Tokens::get();
    let container = Container::new(ctx, Surface::Navigation);
    let frame = container.frame(ctx, t.overlay, crate::frame::Side::Right);
    let mut clicked = None;
    let mut painted = false;
    container.area(egui::Id::unique("sc_view_confirm")).order(egui::Order::Middle).fixed_pos(rect.min).fade_in(false).show(ctx, |ui| {
        painted = ui.is_visible() && !ui.is_sizing_pass();
        let (outer, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
        Container::paint_frame(ui.painter(), frame, outer.shrink(frame.stroke.width));
        // The check, then the cross in the very corner, where a close sits on a title bar.
        for (index, choice) in choices.iter().enumerate() {
            let at = Rect::from_min_size(outer.min + vec2(t.space_4 + index as f32 * (TARGET + t.space_4), t.space_4), vec2(TARGET, TARGET));
            let response = ui.interact(at, ui.scope_id().with(choice.key), if choice.enabled { Sense::click() } else { Sense::hover() });
            if choice.enabled && response.hovered() {
                ui.painter().rect_filled(at, t.radius_sm, t.hover);
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            crate::icons::paint_icon(ui.painter(), at.shrink(t.space_6), choice.icon, if choice.enabled { 1.0 } else { 0.35 });
            let label = solidcraft_ui_text::tr_label(choice.label);
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, choice.enabled, label));
            if painted {
                crate::scenario::publish_target(choice.key, at);
            }
            if response.backing_on_hover_text(label).clicked() && choice.enabled {
                clicked = Some(choice.action);
            }
        }
    });
    app.viewport.host_confirm = Some(if painted { rect } else { Rect::NOTHING });
    if painted {
        crate::scenario::publish_rect("view:confirm", rect);
    }
    crate::scenario::publish_count("view:confirm:ok:enabled", f64::from(choices.first().is_some_and(|choice| choice.enabled)));
    match (answers, clicked) {
        (Answers::Dialog, Some(action)) => app.viewport.corner = Some(action),
        (Answers::Sketch, Some(Action::Ok)) => app.start_pinned("sketch.finish", None),
        // The guard cancels an unfinished tool first; only with nothing to cancel does the sketch go.
        (Answers::Sketch, Some(Action::Cancel)) if !crate::toolbar::cancel_unfinished(app) => app.start_pinned("sketch.cancel", None),
        _ => {}
    }
}
