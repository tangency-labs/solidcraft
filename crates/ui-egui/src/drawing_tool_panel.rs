//! A drawing tool as its own card: the tool's icon and name at the top, its fields through the
//! shared form renderer, its actions at the bottom (D08: an editor's Cancel, Apply and OK, a placing
//! tool's Finish). It floats on the side the drawing's panel docks to and can be dragged, as
//! Redefine Sketch Plane's card does (`sketch_attachment_ui::panel`). Escape and the close button
//! are Cancel. A carded drawing tool is not shown in the drawing's docked panel as well.
//!
//! The card and each tool's fields live in `*_tool_panel` sources, outside the drawing workspace's
//! window bodies, which never build tool forms themselves (`new_tool_panel_bodies_use_the_shared_renderer`).

use crate::SolveApp;
use crate::dialogs::tool_body::{DesktopToolBody, ToolBody as _, desktop_fields};
use crate::tool_form::Field;
use crate::tool_form::host::{SecondaryAction, ToolActions, ToolHeader, ToolHost};
use crate::ui_kit;

/// What a card shows besides its fields.
pub(crate) struct Card<'a> {
    /// The card's id: its window, its remembered drag and its scenario handles.
    pub(crate) key: &'static str,
    /// The command whose icon heads the card.
    pub(crate) command: &'a str,
    pub(crate) title: &'a str,
    /// The buttons at the bottom, and whether the accepting one can be pressed.
    pub(crate) actions: ToolActions<'a>,
}

/// A placing tool's card (D08): its fields, then Finish, which like Cancel puts the tool away. A tool
/// that makes one thing from several picks also has Apply (`apply`: whether it can be pressed),
/// which makes it and keeps the tool in hand. The answer: Apply, or Cancel when Finish, Escape or the
/// close button was pressed, else none.
pub(crate) fn placing(
    app: &mut SolveApp,
    ctx: &egui::Context,
    key: &'static str,
    command: &str,
    title: &str,
    apply: Option<bool>,
    body: impl FnOnce(&mut SolveApp, &mut DesktopToolBody<'_>),
) -> Option<ui_kit::Action> {
    let secondary = apply.map(|_| SecondaryAction::ApplyAndContinue("Apply"));
    let valid = apply.unwrap_or(true);
    let actions = ToolActions { accept: None, cancel: "ui.drawing_panel.finish", secondary, valid, applying: false };
    show(app, ctx, Card { key, command, title, actions }, body)
}

/// A placing tool's card that says only what the next click does (`step`, a message id), then
/// Finish: Center Mark's and Insert Image's.
pub(crate) fn hint(
    app: &mut SolveApp,
    ctx: &egui::Context,
    key: &'static str,
    command: &str,
    title: &str,
    step: &'static str,
) -> Option<ui_kit::Action> {
    placing(app, ctx, key, command, title, None, |_, body| body.fields(vec![Field::hint(step, solidcraft_ui_text::tr_by_id(step))]))
}

/// Draws `card` this frame, with `body` filling its fields. The answer: the button pressed (OK,
/// Apply or Cancel), or none while the card stays open.
pub(crate) fn show(
    app: &mut SolveApp,
    ctx: &egui::Context,
    card: Card<'_>,
    body: impl FnOnce(&mut SolveApp, &mut DesktopToolBody<'_>),
) -> Option<ui_kit::Action> {
    let viewport = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !viewport.is_finite() || !viewport.is_positive() {
        return None;
    }
    let side = if app.preferences.drawing_panel_side == "left" { crate::frame::Side::Left } else { crate::frame::Side::Right };
    let top = crate::shell::panel_top(app, viewport, viewport.bottom(), side);
    let docked = egui::pos2(side.anchor_x(viewport), top);
    let moved = crate::frame::dock_offset(ctx, card.key);
    let drag_bounds = crate::shell::tool_drag_rect(app, viewport);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let frame = ui_kit::Panel::feature_frame(ctx, app.ui.layout, side);
    let panel = ui_kit::Panel::new(card.title, egui::Id::unique(card.key), anchor, drag_bounds, side, frame);
    let spec = solidcraft_engine::find_command(card.command);
    let header = ToolHeader { icon: spec.as_ref().map_or("", |s| s.icon), title: card.title };
    let host = ToolHost::new(panel, header, card.actions, card.key, moved, docked);
    // An Esc the sheet already used this frame (the first Esc, which drops a tool's picks) is not
    // Cancel as well, though the card's buttons read every Esc as Cancel.
    let esc = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    let esc_used = esc && app.esc_handled;
    let mut answer = None;
    let mut painted = false;
    let response = host.panel.window(ctx).show(ctx, |ui| {
        painted = ui.is_visible() && !ui.is_sizing_pass();
        let (closed, action) = host.show(ui, None, |ui| {
            desktop_fields(ui, |fields| body(app, fields));
            ui_kit::ComputeStatus { text: None, busy: false, applying: false }
        });
        answer = if closed { Some(ui_kit::Action::Cancel) } else { Some(action).filter(|action| *action != ui_kit::Action::None) };
    });
    // The card covers the sheet under it, as a model tool's card covers the view.
    app.viewport.dialog_rect = response.filter(|_| painted).map(|r| r.response.rect);
    if let Some(rect) = app.viewport.dialog_rect {
        crate::scenario::publish_rect("dialog:outer", rect);
        crate::scenario::publish_rect("dialog:card", rect);
    }
    if esc_used {
        return answer.filter(|action| *action != ui_kit::Action::Cancel);
    }
    if esc {
        app.esc_handled = true;
        answer = Some(ui_kit::Action::Cancel);
    }
    answer
}
