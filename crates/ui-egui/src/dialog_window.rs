//! A command dialog in a native window of its own (#12266), so it can sit on another screen while
//! the model takes the whole view. The dialog stays the app's one open dialog (`app.dialog`): only
//! where its card is drawn changes, so picking in the view, its fields, the preview, OK, Apply, Esc
//! and Undo work as they do docked. The window wraps the card, as the docked card's place does;
//! the system's close button docks it back and never cancels the command. Where the window stood
//! is kept for the session, so the next dialog moved out opens there.
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// The native window's viewport.
pub(crate) fn viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("sc_dialog_window")
}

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
    /// When the system was first asked for the window (egui's clock, in seconds): the card stays
    /// docked until the window exists, and goes back with a reason if it never does.
    opening: Option<f64>,
    /// A form field to give the keyboard in the window's next frame: the docked card gives it in
    /// the main window, which does not hold the window's fields.
    focus_next: Option<(egui::Id, usize)>,
}

/// How long the system may take to open the window before the dialog docks back.
const OPEN_SECONDS: f64 = 2.0;

/// What was pressed in the native window this frame. That window has its own keyboard, so the
/// dialog's Enter and Esc handling, which reads the main window's, also takes these.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Keys {
    pub enter: bool,
    /// Shift held on that Enter (#18455: Shift+Enter makes an Extrude a new body).
    pub enter_shift: bool,
    pub escape: bool,
    /// Undo (`true`) or Redo pressed for the dialog's last handle drag or pick.
    pub step: Option<bool>,
    /// The window's field holding the keyboard after the card was drawn.
    pub focused: Option<egui::Id>,
}

/// The keys that step the open dialog back or forward, worked out before the card is drawn (the
/// window reads its own keyboard, without the app): none for a direction with nothing to step.
#[derive(Debug, Default)]
pub(crate) struct Chords {
    pub undo: Vec<String>,
    pub redo: Vec<String>,
    /// The dialog's value field: Undo and Redo also work while it has the keyboard.
    pub value_focus: Option<egui::Id>,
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

/// Whether `d` is drawn in its own window this frame. Until the system has opened the window the
/// card stays docked, as eframe cannot draw into a window it failed to make. A dialog moved out
/// where no native window can open (the web build, or a host that draws every viewport inside the
/// main one), or whose window has not opened in [`OPEN_SECONDS`], docks back, and the status line
/// says why. `size` is the card's last size, for the window's first frame.
pub(crate) fn ready(app: &mut SolveApp, ctx: &egui::Context, d: &Dialog, title: &str, size: Option<egui::Vec2>) -> bool {
    if !shows(&app.dialog_window, d) {
        app.dialog_window.opening = None;
        return false;
    }
    let text = if !available(ctx) {
        crate::tr!(app, "ui.dialog_pop_out_unavailable")
    } else {
        match opens(&mut app.dialog_window, ctx, title, size) {
            Opening::Open => return true,
            Opening::Waiting => return false,
            Opening::Failed => crate::tr!(app, "ui.dialog_pop_out_failed"),
        }
    };
    let text = text.to_owned();
    flip(&mut app.dialog_window, d.opened);
    app.dialog_window.opening = None;
    app.set_status(text, false);
    false
}

/// Where the window's opening stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opening {
    Open,
    Waiting,
    Failed,
}

/// Asks the system for the window, hidden, until it reports one ([`ui_kit::panel_runtime::has_os_window`]),
/// as the panels' windows are opened.
fn opens(window: &mut DialogWindow, ctx: &egui::Context, title: &str, size: Option<egui::Vec2>) -> Opening {
    let id = viewport();
    if crate::ui_kit::panel_runtime::has_os_window(ctx, id) {
        window.opening = None;
        return Opening::Open;
    }
    let now = ctx.input(|i| i.time);
    if now - *window.opening.get_or_insert(now) >= OPEN_SECONDS {
        return Opening::Failed;
    }
    let builder = builder(window, title, size.unwrap_or(FIRST_SIZE), ctx.viewport_id()).with_visible(false);
    ctx.show_viewport_deferred(id, builder, |_, _| {});
    ctx.request_repaint_after(std::time::Duration::from_millis(30));
    Opening::Waiting
}

/// Gives the keyboard to the window's form field `id` in its next frame, `length` characters
/// selected ([`select_field`]), and the window the system's focus so the typing reaches it.
pub(crate) fn focus_field(window: &mut DialogWindow, id: egui::Id, length: usize) {
    window.focus_next = Some((id, length));
}

/// The window's builder: titled after the dialog, owned by the main window, at its last place the
/// first frame it shows.
fn builder(window: &DialogWindow, title: &str, size: egui::Vec2, owner: egui::ViewportId) -> egui::ViewportBuilder {
    let builder =
        crate::window_chrome::popout_viewport(egui::ViewportBuilder::default(), owner).with_title(title).with_resizable(false).with_visible(true);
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
/// Returns what `draw` returned in the window's last pass and the keys pressed in the window.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn show<R: Default>(
    window: &mut DialogWindow,
    blur: &mut crate::blur::State,
    ctx: &egui::Context,
    (title, size): (&str, Option<egui::Vec2>),
    chords: &Chords,
    mut draw: impl FnMut(&egui::Context) -> (R, Option<egui::Rect>),
) -> (R, Keys) {
    let builder = builder(window, title, size.unwrap_or(FIRST_SIZE), ctx.viewport_id());
    window.placed = true;
    let mut keys = Keys::default();
    let mut close = false;
    // egui runs the window's UI once per pass: a pass a layout change discards is followed by
    // another, so the card is drawn in each, and the keys of every pass count (only the first has
    // input).
    let out = ctx.show_viewport_immediate(viewport(), builder, |ui, class| {
        // A window drawn inside the main one shares its frame; a native one begins its own.
        let _blur = (class != egui::ViewportClass::EmbeddedWindow).then(|| blur.begin(ui.ctx()));
        let ctx = ui.ctx().clone();
        if let Some((id, length)) = window.focus_next.take() {
            select_field(&ctx, id, length);
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        // Undo and Redo first, as the main window takes them before its fields (#22838).
        let step = crate::dialog_drag_undo::pressed(&ctx, chords.value_focus, |key| {
            if chords.undo.iter().any(|k| k == key) {
                Some(true)
            } else if chords.redo.iter().any(|k| k == key) {
                Some(false)
            } else {
                None
            }
        });
        let (out, card) = draw(&ctx);
        let focused = ctx.memory(|m| m.focused());
        let (enter, escape, outer, inner, closing) = ctx.input(|i| {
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
        keys.enter |= enter.is_some() && focused.is_none();
        keys.enter_shift |= enter == Some(true);
        keys.escape |= escape;
        keys.step = keys.step.or(step);
        keys.focused = focused;
        close |= closing;
        out
    });
    // The system's close button docks the dialog back; the command goes on.
    if close {
        window.popped = None;
        window.placed = false;
    }
    (out, keys)
}

/// Gives the field `id` of `ctx`'s window the keyboard with its first `length` characters
/// selected, so a value typed after a pick replaces it.
pub(crate) fn select_field(ctx: &egui::Context, id: egui::Id, length: usize) {
    ctx.memory_mut(|memory| memory.request_focus(id));
    if let Some(mut state) = egui::text_edit::TextEditState::load(ctx, id) {
        let all = egui::text_selection::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(length));
        state.cursor.set_char_range(Some(all));
        state.store(ctx, id);
    }
}

/// The web build has no native windows ([`available`] is false there): the card is drawn docked.
#[cfg(target_arch = "wasm32")]
pub(crate) fn show<R>(
    _window: &mut DialogWindow,
    _blur: &mut crate::blur::State,
    ctx: &egui::Context,
    _title: (&str, Option<egui::Vec2>),
    _chords: &Chords,
    mut draw: impl FnMut(&egui::Context) -> (R, Option<egui::Rect>),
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
        h.os_windows.push(viewport());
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

    /// A window the system does not open (#34244 review): until it exists the card stays docked,
    /// never drawn nowhere, and once [`OPEN_SECONDS`] pass without it the dialog docks back with
    /// the reason on the status line. The command goes on all the while.
    #[test]
    fn a_window_the_system_never_opens_leaves_the_card_docked_and_says_so() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.ctx.set_embed_viewports(false);
        h.app.start("solid.box");
        h.frames(2);
        let opened = h.app.dialog.as_ref().map(|d| d.opened);
        h.step(&serde_json::json!({"click": {"handle": "dialog:window"}})).expect("the header offers the button");
        h.frames(2);
        assert_eq!(h.app.dialog_window.popped, opened, "asked to move out");
        assert!(h.app.viewport.dialog_rect.is_some(), "docked while the window opens, not drawn nowhere");
        h.frames((OPEN_SECONDS * 60.0) as usize + 2);
        assert_eq!(h.app.dialog_window.popped, None, "docked back");
        assert_eq!(status(&h), Some(crate::tr!(h.app, "ui.dialog_pop_out_failed")));
        assert_eq!(h.app.dialog.as_ref().map(|d| d.opened), opened, "the command goes on");
        assert!(h.app.viewport.dialog_rect.is_some());
    }

    /// The main window of [`in_window`]'s frames, one per test, kept across them as the app's is.
    fn host() -> egui::Context {
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        ctx
    }

    /// Runs one frame of `show` in `ctx` with a window host that draws the window's UI as eframe
    /// does: in a frame of its own with `events`, and again for each pass a layout change discards.
    fn in_window<R: Default>(
        ctx: &egui::Context,
        events: &[egui::Event],
        chords: &Chords,
        window: &mut DialogWindow,
        draw: impl FnMut(&egui::Context) -> (R, Option<egui::Rect>),
    ) -> (R, Keys) {
        let events = events.to_vec();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let raw = egui::RawInput {
                viewport_id: id,
                viewports: std::iter::once((id, egui::ViewportInfo::default())).collect(),
                events: events.clone(),
                ..Default::default()
            };
            // Nothing is painted: the frame's texture changes are dropped, as the harness drops them.
            ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        });
        let mut blur = crate::blur::State::default();
        let (mut draw, mut out) = (Some(draw), None);
        ctx.run_ui(egui::RawInput::default(), |ui| {
            if let Some(draw) = draw.take() {
                out = Some(show(window, &mut blur, ui.ctx(), ("Box", None), chords, draw));
            }
        })
        .textures_delta
        .clear();
        out.expect("the frame shows the window")
    }

    fn press(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// A pass discarded for a wider label (#34244 review) is followed by another: the card is drawn
    /// in both, the window shows the last one's, and a key of the first pass still counts.
    #[test]
    fn a_discarded_pass_draws_the_card_again_and_keeps_the_first_passs_keys() {
        let mut passes = 0;
        let (shown, keys) =
            in_window(&host(), &[press(egui::Key::Escape, egui::Modifiers::NONE)], &Chords::default(), &mut DialogWindow::default(), |ctx| {
                passes += 1;
                if passes == 1 {
                    ctx.request_discard("a label grew");
                }
                (passes, None)
            });
        assert_eq!(passes, 2, "drawn in each pass");
        assert_eq!(shown, 2, "the last pass is the one shown");
        assert!(keys.escape, "Esc pressed in the first pass is not lost");
    }

    /// Undo pressed in the window (#34244 review) steps the dialog back, as in the main window, and
    /// no field of the card sees it; with nothing to step back, the field gets the key.
    #[test]
    fn undo_in_the_window_steps_the_dialog_before_its_fields_see_it() {
        let ctrl_z = press(egui::Key::Z, egui::Modifiers::COMMAND);
        let undo = crate::keymap::key_name(egui::Key::Z, egui::Modifiers::COMMAND);
        for (chords, stepped) in [(Chords { undo: vec![undo], ..Default::default() }, Some(true)), (Chords::default(), None)] {
            let mut seen = false;
            let (_, keys) = in_window(&host(), std::slice::from_ref(&ctrl_z), &chords, &mut DialogWindow::default(), |ctx| {
                seen |= ctx.input(|i| i.key_pressed(egui::Key::Z));
                ((), None)
            });
            assert_eq!(keys.step, stepped);
            assert_eq!(seen, stepped.is_none(), "the field sees the key only when the dialog does not take it");
        }
    }

    /// A field the main window asks to focus (a value after a pick, #34244 review) takes the
    /// keyboard in the dialog's window, where it is, and the main window learns it holds it.
    #[test]
    fn a_field_asked_to_focus_takes_the_keyboard_in_the_window() {
        let field = egui::Id::unique("dialog value");
        let mut window = DialogWindow::default();
        let mut text = String::from("10mm");
        let mut card = |ctx: &egui::Context| {
            egui::Area::new(egui::Id::unique("card")).show(ctx, |ui| ui.add(egui::TextEdit::singleline(&mut text).id(field)));
            ((), None)
        };
        let ctx = host();
        // The card is on screen before the pick, as the dialog's is.
        let (_, keys) = in_window(&ctx, &[], &Chords::default(), &mut window, &mut card);
        assert_eq!(keys.focused, None);
        focus_field(&mut window, field, 4);
        let (_, keys) = in_window(&ctx, &[], &Chords::default(), &mut window, &mut card);
        assert_eq!(keys.focused, Some(field));
        assert_eq!(window.focus_next, None, "asked once");
    }
}
