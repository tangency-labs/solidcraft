//! The offer to turn Pencil mode on, the first time a pen is used: people with a pen don't know the
//! mode exists. It enables finger navigation and palm rejection; pen selection works either way.
//! It works like the
//! 3D mouse's calibration offer (`space_mouse_offer`): one of the shared toasts, gone after
//! `SHOW_SECONDS` unless pointed at, hidden for the run when a status or computing toast comes up.
//! A pen has no identity to remember, so it is offered once, ever: its close (×) and its button
//! both record that (`pen_offered`).

use crate::SolveApp;
use crate::space_mouse_offer::{AWAY_SECONDS, SHOW_SECONDS, expired, input_blocked, status_up};

/// What the offer keeps for this run.
#[derive(Debug, Default)]
pub struct State {
    /// When it was first shown, or last pointed at.
    since: Option<f64>,
    /// When it was last due, to tell time away from time shown.
    seen: f64,
    /// Gone for this run without an answer (its time ran out, or a status toast took its place).
    hidden: bool,
}

/// What the offer's toast can do when clicked: its button, and `Close`, its close (×).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Turns Pencil mode on.
    TurnOn,
    /// Records that the offer was made.
    Close,
}

impl Action {
    /// The button's text, as a message id.
    pub fn label(self) -> &'static str {
        match self {
            Self::TurnOn => "ui.pen_offer_turn_on",
            Self::Close => "ui.close",
        }
    }
}

/// Whether to offer Pencil mode: a pen has been used, Pencil mode is off, the offer hasn't been
/// answered, and it hasn't gone for this run. No side effects.
pub(crate) fn offerable(app: &SolveApp) -> bool {
    app.pointers.observed_pen_caps().pen && !app.preferences.pencil_mode && !app.preferences.pen_offered && !app.pen_offer.hidden
}

/// Whether the offer is due this frame, for the shared toast (`viewport::transient_messages`) to
/// draw. Reads and writes like `space_mouse_offer::due`; writes only its own `app.pen_offer`.
pub fn due(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    if !offerable(app) || input_blocked(app, ctx) {
        return false;
    }
    if status_up(app) {
        app.pen_offer.hidden = true;
        return false;
    }
    let now = ctx.input(|i| i.time);
    let away = now - app.pen_offer.seen > AWAY_SECONDS;
    app.pen_offer.seen = now;
    let since = app.pen_offer.since.filter(|_| !away).unwrap_or(now);
    app.pen_offer.since = Some(since);
    if expired(since, now) {
        app.pen_offer.hidden = true;
        return false;
    }
    true
}

/// The share of the offer's time left now, 1 to 0, for the countdown ring around its close (×).
pub(crate) fn left(app: &SolveApp, ctx: &egui::Context) -> f32 {
    let now = ctx.input(|i| i.time);
    app.pen_offer.since.map_or(1.0, |since| crate::viewport::countdown_left(since, now, SHOW_SECONDS))
}

/// The toast was drawn at `rect`: a pointer on it keeps it from expiring.
pub fn keep(app: &mut SolveApp, ctx: &egui::Context, rect: egui::Rect) {
    if ctx.input(|i| i.pointer.hover_pos()).is_some_and(|pos| rect.contains(pos)) {
        app.pen_offer.since = Some(ctx.input(|i| i.time));
    }
}

/// The user clicked `action`. Taken only while the offer is still up for them: a click that
/// arrives after something took the input or Pencil mode was turned on elsewhere does nothing.
pub fn act(app: &mut SolveApp, ctx: &egui::Context, action: Action) {
    if !offerable(app) || input_blocked(app, ctx) || status_up(app) {
        return;
    }
    app.preferences.pen_offered = true;
    app.pen_offer.since = None;
    if action == Action::TurnOn {
        app.preferences.pencil_mode = true;
    }
}

#[cfg(test)]
mod tests {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    use crate::scenario::Harness;

    /// A harness whose app has seen a pen touch the view.
    fn with_a_pen() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        let mut frame = PointerFrame::default();
        frame.push(PointerEvent {
            buttons: 1,
            button: Some(0),
            on_canvas: true,
            ..PointerEvent::new(Source::Pen, 1, Phase::Down, egui::pos2(300.0, 300.0), 0.0)
        });
        h.app.pointers.begin_frame(frame, &[]);
        h.frames(3);
        h
    }

    fn click(h: &mut Harness, handle: &str) {
        h.frames(3);
        h.step(&serde_json::json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
        h.frames(2);
    }

    #[test]
    fn no_pen_no_offer() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.frames(3);
        assert!(crate::scenario::rect_of("toast:pen_offer").is_none());
    }

    #[test]
    fn turning_pencil_mode_on_from_the_offer_records_it() {
        let mut h = with_a_pen();
        assert!(crate::scenario::rect_of("toast:pen_offer").is_some(), "the offer is drawn");
        h.frames(3);
        h.step(&serde_json::json!({"widget": "Turn on Pencil mode"})).unwrap();
        h.frames(2);
        assert!(h.app.preferences.pencil_mode);
        assert!(h.app.preferences.pen_offered);
        assert!(crate::scenario::rect_of("toast:pen_offer").is_none());
    }

    #[test]
    fn closing_the_offer_leaves_pencil_mode_off_for_good() {
        let mut h = with_a_pen();
        click(&mut h, "toast:pen_offer:close");
        assert!(!h.app.preferences.pencil_mode);
        assert!(h.app.preferences.pen_offered);
        h.frames(3);
        assert!(crate::scenario::rect_of("toast:pen_offer").is_none(), "gone, and it stays gone");
    }

    #[test]
    fn no_offer_once_pencil_mode_is_on() {
        let mut h = Harness::new();
        h.app.preferences.pencil_mode = true;
        h.app.home.open = false;
        let mut frame = PointerFrame::default();
        frame.push(PointerEvent {
            buttons: 1,
            button: Some(0),
            on_canvas: true,
            ..PointerEvent::new(Source::Pen, 1, Phase::Down, egui::pos2(300.0, 300.0), 0.0)
        });
        h.app.pointers.begin_frame(frame, &[]);
        h.frames(3);
        assert!(crate::scenario::rect_of("toast:pen_offer").is_none());
    }
}
