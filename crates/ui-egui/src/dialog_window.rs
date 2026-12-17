//! A command dialog in a native window of its own (#12266), so it can sit on another screen while
//! the model takes the whole view. The dialog stays the app's one open dialog (`app.dialog`): only
//! where its card is drawn changes, so picking in the view, its fields, the preview, OK, Apply, Esc
//! and Undo work as they do docked. The window wraps the card, as the docked card's place does;
//! the system's close button docks it back and never cancels the command. Where the window stood
//! is kept for the session, so the next dialog moved out opens there.
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// The native window's viewport.
const VIEWPORT: &str = "sc_dialog_window";

/// The card's size the window opens at when none was measured yet.
const FIRST_SIZE: egui::Vec2 = egui::vec2(360.0, 480.0);

/// The pop-out state, kept for the session only.
#[derive(Debug, Default)]
pub(crate) struct DialogWindow {
    /// The dialog drawn in its own window, by its `opened` stamp: a dialog opened after it, or the
    /// same command opened again, starts docked.
    popped: Option<u64>,
    /// Where the window last stood (outer top-left, in logical points).
    place: Option<egui::Pos2>,
    /// The window exists for this showing: its place is given only when it opens, as the
    /// Assistant's is (giving it every frame made the system chase its own rounding).
    placed: bool,
}

/// What was pressed in the native window this frame. That window has its own keyboard, so the
/// dialog's Enter and Esc handling, which reads the main window's, also takes these.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Keys {
    pub enter: bool,
    /// Shift held on that Enter (#18455: Shift+Enter makes an Extrude a new body).
    pub enter_shift: bool,
    pub escape: bool,
}

/// Whether this build can open native windows: the web build, and a host that draws every
/// viewport inside the main one, cannot (there the docked card is already a floating window).
pub(crate) fn available(ctx: &egui::Context) -> bool {
    cfg!(not(target_arch = "wasm32")) && !ctx.embed_viewports()
}

/// Dialogs that can move out: a delete confirmation stays over the window it asks about.
pub(crate) fn movable(kind: &Kind) -> bool {
    !matches!(kind, Kind::ConfirmDelete { .. })
}

/// Whether `d` is drawn in its own window.
pub(crate) fn shows(window: &DialogWindow, d: &Dialog) -> bool {
    window.popped == Some(d.opened)
}

/// Moves the dialog opened as `opened` into its own window, or docks it back.
pub(crate) fn flip(window: &mut DialogWindow, opened: u64) {
    window.popped = if window.popped == Some(opened) { None } else { Some(opened) };
    window.placed = false;
}

/// `ui.dialog_pop_out`: moves the open dialog into its own window, or docks it back. Refused, with
/// the reason on the status line, when no dialog that can move is open; a host without native
/// windows is found where the dialog is drawn ([`keep_docked`]).
pub(crate) fn toggle(app: &mut SolveApp) {
    let refused = match app.dialog.as_ref() {
        None => Some(crate::tr!(app, "ui.dialog_pop_out_none")),
        Some(d) if !movable(&d.kind) => Some(crate::tr!(app, "ui.dialog_pop_out_stays")),
        Some(d) => {
            flip(&mut app.dialog_window, d.opened);
            None
        }
    };
    if let Some(text) = refused.map(str::to_owned) {
        app.set_status(text, false);
    }
}

/// A dialog moved out where no native window can open (the web build, or a host that draws every
/// viewport inside the main one) stays docked, and the status line says why. Returns whether it
/// was moved back.
pub(crate) fn keep_docked(app: &mut SolveApp, ctx: &egui::Context, d: &Dialog) -> bool {
    if available(ctx) || !shows(&app.dialog_window, d) {
        return false;
    }
    flip(&mut app.dialog_window, d.opened);
    let text = crate::tr!(app, "ui.dialog_pop_out_unavailable").to_owned();
    app.set_status(text, false);
    true
}

/// The window's builder: titled after the dialog, owned by the main window, at its last place the
/// first frame it shows.
fn builder(window: &DialogWindow, title: &str, size: egui::Vec2, owner: egui::ViewportId) -> egui::ViewportBuilder {
    let builder = crate::window_chrome::popout_viewport(egui::ViewportBuilder::default(), owner).with_title(title).with_resizable(false);
    if window.placed {
        return builder;
    }
    let builder = builder.with_inner_size(size);
    match window.place.filter(|p| usable_place(*p)) {
        Some(place) => builder.with_position(place),
        None => builder,
    }
}

/// A remembered place that still makes sense: finite, and not far off any screen a system reports.
fn usable_place(p: egui::Pos2) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 100_000.0 && p.y.abs() <= 100_000.0
}

/// The size the window is asked to take, when the card's differs from the window's by more than
/// a point: none while they agree, so the system's rounding of a fractional size does not make
/// the window chase it frame after frame.
fn resize_to(card: egui::Vec2, inner: Option<egui::Vec2>) -> Option<egui::Vec2> {
    let card = card.round();
    let differs = inner.is_none_or(|inner| (inner - card).abs().max_elem() > 1.0);
    (differs && card.x >= 1.0 && card.y >= 1.0).then_some(card)
}

/// Draws the dialog's card in its own window: `draw` shows the card in the context it is given
/// (the window's) and returns its rect there. `size` is the card's last size, for the first frame.
/// Returns what `draw` returned and the keys pressed in the window.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn show<R: Default>(
    window: &mut DialogWindow,
    blur: &mut crate::blur::State,
    ctx: &egui::Context,
    title: &str,
    size: Option<egui::Vec2>,
    draw: impl FnOnce(&egui::Context) -> (R, Option<egui::Rect>),
) -> (R, Keys) {
    let builder = builder(window, title, size.unwrap_or(FIRST_SIZE), ctx.viewport_id());
    window.placed = true;
    // egui runs the window's UI once per frame, through an `FnMut`: the card is drawn by the first
    // call, and a second, which egui never makes, would draw nothing.
    let mut draw = Some(draw);
    let (out, keys, close) = ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(VIEWPORT), builder, |ui, class| {
        let Some(draw) = draw.take() else {
            return (R::default(), Keys::default(), false);
        };
        // A window drawn inside the main one shares its frame; a native one begins its own.
        let _blur = (class != egui::ViewportClass::EmbeddedWindow).then(|| blur.begin(ui.ctx()));
        let ctx = ui.ctx().clone();
        let (out, card) = draw(&ctx);
        let nothing_focused = ctx.memory(|m| m.focused().is_none());
        let (enter, escape, outer, inner, close) = ctx.input(|i| {
            let enter = i.events.iter().find_map(|e| match e {
                egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } => Some(modifiers.shift),
                _ => None,
            });
            let viewport = i.viewport();
            (enter, i.key_pressed(egui::Key::Escape), viewport.outer_rect, viewport.inner_rect, viewport.close_requested())
        });
        if let Some(size) = card.and_then(|card| resize_to(card.size(), inner.map(|r| r.size()))) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        }
        if let Some(outer) = outer {
            window.place = Some(outer.min);
        }
        // A bare Enter applies, as in the docked card; one typed into a field is the field's.
        let keys = Keys { enter: enter.is_some() && nothing_focused, enter_shift: enter == Some(true), escape };
        (out, keys, close)
    });
    // The system's close button docks the dialog back; the command goes on.
    if close {
        window.popped = None;
        window.placed = false;
    }
    (out, keys)
}

/// The web build has no native windows ([`available`] is false there): the card is drawn docked.
#[cfg(target_arch = "wasm32")]
pub(crate) fn show<R>(
    _window: &mut DialogWindow,
    _blur: &mut crate::blur::State,
    ctx: &egui::Context,
    _title: &str,
    _size: Option<egui::Vec2>,
    draw: impl FnOnce(&egui::Context) -> (R, Option<egui::Rect>),
) -> (R, Keys) {
    (draw(ctx).0, Keys::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window follows the card's size only when they differ by more than a point: the
    /// system's rounding of a fractional size must not make it resize on every frame.
    #[test]
    fn the_window_follows_the_card_but_not_the_systems_rounding() {
        let card = egui::vec2(360.4, 480.6);
        assert_eq!(resize_to(card, None), Some(egui::vec2(360.0, 481.0)), "a new window takes the card's size");
        assert_eq!(resize_to(card, Some(egui::vec2(361.0, 480.0))), None, "within a point: left as it is");
        assert_eq!(resize_to(card, Some(egui::vec2(360.0, 420.0))), Some(egui::vec2(360.0, 481.0)), "a grown card grows the window");
        assert_eq!(resize_to(egui::vec2(0.0, 480.0), None), None, "no card measured yet");
    }

    /// A place a window had on a screen that is gone, or a broken one, is not reused.
    #[test]
    fn only_a_sensible_remembered_place_is_reused() {
        assert!(usable_place(egui::pos2(-1920.0, 40.0)), "a screen left of the main one");
        assert!(!usable_place(egui::pos2(f32::NAN, 40.0)));
        assert!(!usable_place(egui::pos2(1.0e6, 40.0)));
    }

    /// Pressing the button again docks the same dialog back; a new opening starts docked.
    #[test]
    fn the_button_moves_one_opening_out_and_back() {
        let mut window = DialogWindow::default();
        flip(&mut window, 7);
        assert_eq!(window.popped, Some(7));
        flip(&mut window, 7);
        assert_eq!(window.popped, None);
        flip(&mut window, 7);
        flip(&mut window, 8);
        assert_eq!(window.popped, Some(8), "the dialog open now moves out, not the one before");
    }

    fn status(h: &crate::scenario::Harness) -> Option<&str> {
        h.app.status.as_ref().map(|(text, _, _)| text.as_str())
    }

    /// With no dialog open, Pop Out Dialog says so on the status line and changes nothing.
    #[test]
    fn pop_out_without_a_dialog_says_so() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.start("ui.dialog_pop_out");
        h.frames(1);
        assert_eq!(status(&h), Some(crate::tr!(h.app, "ui.dialog_pop_out_none")));
        assert_eq!(h.app.dialog_window.popped, None);
    }

    /// Where every window is drawn inside the main one (the web build, an embedded host), the
    /// header offers no button, and the command leaves the dialog docked with the reason shown.
    #[test]
    fn a_dialog_stays_docked_where_no_native_window_can_open() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(true);
        h.app.start("solid.box");
        h.frames(2);
        assert!(solidcraft_ui_registry::handle_at("dialog:window").is_none(), "no button where it cannot work");
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        assert_eq!(status(&h), Some(crate::tr!(h.app, "ui.dialog_pop_out_unavailable")));
        assert_eq!(h.app.dialog_window.popped, None);
        assert!(h.app.dialog.is_some() && h.app.viewport.dialog_rect.is_some(), "still open, docked in the view");
    }

    /// The header's button moves the open dialog into its own window: the command goes on, and the
    /// view no longer keeps clear of a card that is not there. The command docks it back.
    #[test]
    fn the_header_button_moves_the_dialog_out_and_the_command_docks_it_back() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.app.start("solid.box");
        h.frames(2);
        let opened = h.app.dialog.as_ref().map(|d| d.opened);
        assert!(h.app.viewport.dialog_rect.is_some());
        h.step(&serde_json::json!({"click": {"handle": "dialog:window"}})).expect("the header offers the button");
        h.frames(2);
        assert_eq!(h.app.dialog_window.popped, opened, "moved out");
        assert_eq!(h.app.dialog.as_ref().map(|d| d.opened), opened, "the same dialog goes on");
        assert_eq!(h.app.viewport.dialog_rect, None, "the view has no card to keep clear of");
        h.app.start("ui.dialog_pop_out");
        h.frames(2);
        assert_eq!(h.app.dialog_window.popped, None, "docked back");
        assert_eq!(h.app.dialog.as_ref().map(|d| d.opened), opened);
        assert!(h.app.viewport.dialog_rect.is_some());
    }
}
