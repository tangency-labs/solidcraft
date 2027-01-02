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
use crate::tool_form::host::{SecondaryAction, ToolActions, ToolHeader, ToolHost};
use crate::tool_form::{Content, Field};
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

/// A placing tool's card (D08): its fields, then Finish, which keeps what the tool made and puts it
/// away. A tool that makes one thing from several picks also has Apply (`apply`: whether it can be
/// pressed), which makes it and keeps the tool in hand. The answer: Apply, Ok for Finish, Cancel for
/// Escape or the close button, else none.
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

/// The Dimension card's direction rows, the same as its docked panel's and in the same order.
#[derive(Clone)]
pub(crate) struct LockRows {
    pub(crate) options: Vec<&'static str>,
    pub(crate) selected: usize,
    /// Rotated's own rows, while it is the choice.
    pub(crate) rotated: Option<RotatedRows>,
}

/// Rotated's Angle field and Pick edge button, and what the line under them says.
#[derive(Clone)]
pub(crate) struct RotatedRows {
    pub(crate) angle: String,
    /// Set when Pick edge is pressed.
    pub(crate) pick_edge: bool,
    /// The next click takes the way from an edge.
    pub(crate) picking: bool,
    /// What is typed isn't an angle.
    pub(crate) wrong: bool,
}

/// The optional rows follow the geometry of the picks in the current draft.
pub(crate) fn dimension_fields(
    body: &mut DesktopToolBody<'_>,
    (key, hint): (&'static str, &str),
    lock: &mut LockRows,
    hidden: &mut bool,
    overall: Option<&mut bool>,
    slots: Option<&mut bool>,
    round_end: Option<&mut usize>,
) {
    let labels = [
        tr!("ui.drawing_dimension_tool.round_end.centre"),
        tr!("ui.drawing_dimension_tool.round_end.near"),
        tr!("ui.drawing_dimension_tool.round_end.far"),
    ];
    let id = "drawing:dimension:prefer_hidden";
    let way = solidcraft_ui_text::tr_by_id("sketch.dimension_orientation");
    let mut fields = vec![Field::hint(key, hint), Field::choice("drawing:dimension:orientation", way, &mut lock.selected, &lock.options)];
    if let Some(RotatedRows { angle, pick_edge, picking, wrong }) = &mut lock.rotated {
        fields.push(Field::text("drawing:dimension:angle", tr!("ui.drawing_dimension_tool.angle"), angle, "").target("drawing:dimension:angle"));
        fields.push(Field::action("drawing:dimension:pick_edge", tr!("ui.drawing_dimension_tool.pick_edge"), true, pick_edge));
        if *picking {
            fields.push(Field::hint("ui.drawing_dimension_tool.pick_edge_hint", tr!("ui.drawing_dimension_tool.pick_edge_hint")));
        } else if *wrong {
            let id = "ui.drawing_dimension_tool.not_an_angle";
            fields.push(Field::content(id, Content::Error(tr!("ui.drawing_dimension_tool.not_an_angle"))));
        }
    }
    fields.push(Field::toggle(id, tr!("ui.drawing_dimension_tool.prefer_hidden"), hidden).target(id));
    if let Some(value) = overall {
        fields.push(Field::toggle("drawing:dimension:overall", tr!("ui.drawing_dimension_tool.overall"), value));
    }
    if let Some(value) = slots {
        fields.push(Field::toggle("drawing:dimension:slot_centre", tr!("ui.drawing_dimension_tool.slot_centre"), value));
    }
    if let Some(value) = round_end {
        fields.push(Field::choice("drawing:dimension:round-end", tr!("ui.drawing_dimension_tool.round_end"), value, &labels));
    }
    body.fields(fields);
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

/// The image editor uses the same card as Insert Image. Only the two picked points
/// together give the distance field a meaning.
pub(crate) fn calibrate_image(
    app: &mut SolveApp,
    ctx: &egui::Context,
    step: Option<&str>,
    distance: &mut String,
    valid: bool,
) -> Option<ui_kit::Action> {
    let title = tr!("cmd.drawing.image.calibrate");
    let card = Card { key: "drawing:image", command: "drawing.image.calibrate", title, actions: ToolActions::confirm(valid) };
    show(app, ctx, card, |_, body| {
        let key = "drawing:image:distance";
        let field = match step {
            Some(hint) => Field::hint("drawing:image:pick", hint),
            None => Field::text(key, tr!("ui.drawing_image_tool.distance"), distance, "").target(key),
        };
        body.fields(vec![field]);
    })
}

/// Draws `card` this frame, with `body` filling its fields. The answer: the button pressed (OK,
/// Apply or Cancel), or none while the card stays open. A placing card (no OK, D08) answers Ok for
/// its Finish, which keeps the tool's work, and Cancel only for Escape and its close button, which
/// drop what is not made yet. A click on a placing card's own space, not on one of its controls,
/// says on the status line that the card covers the sheet there: the tool never sees it.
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
    // A placing tool's card has Finish in place of OK and Cancel (D08).
    let placing = card.actions.accept.is_none();
    let host = ToolHost::new(panel, header, card.actions, card.key, moved, docked);
    // An Esc the sheet already used this frame (the first Esc, which drops a tool's picks) is not
    // Cancel as well, though the card's buttons read every Esc as Cancel.
    let esc = ctx.input(|input| input.key_pressed(egui::Key::Escape));
    let esc_used = esc && app.esc_handled;
    let mut answer = None;
    let mut finished = false;
    let mut painted = false;
    let response = host.panel.window(ctx).show(ctx, |ui| {
        painted = ui.is_visible() && !ui.is_sizing_pass();
        let (closed, action) = host.show(ui, None, |ui| {
            desktop_fields(ui, |fields| body(app, fields));
            ui_kit::ComputeStatus { text: None, busy: false, applying: false }
        });
        // The footer's cancelling button is a placing card's Finish; the close button is not.
        finished = placing && !closed && action == ui_kit::Action::Cancel;
        answer = if closed { Some(ui_kit::Action::Cancel) } else { Some(action).filter(|action| *action != ui_kit::Action::None) };
    });
    // A click on a placing card that none of its controls took (its own space, its title band, the
    // space round its fields) was meant for the sheet the card covers: say so rather than drop it
    // unseen. Nothing is clicked there, or the card's own space is.
    let on_card = response.as_ref().is_some_and(|shown| {
        let at = ctx.input(|input| input.pointer.interact_pos().filter(|_| input.pointer.primary_clicked()));
        at.is_some_and(|at| shown.response.rect.contains(at))
            && ctx.viewport(|viewport| viewport.interact_widgets.clicked.is_none_or(|id| id == shown.response.id))
    });
    if placing && on_card {
        app.set_status(tr!("ui.drawing_tool_card.covers_sheet").to_owned(), true);
    }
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
        return Some(ui_kit::Action::Cancel);
    }
    // Finish keeps what the tool made, and what its picks make: not a Cancel.
    if finished {
        return Some(ui_kit::Action::Ok);
    }
    answer
}
