//! What a pen's buttons do (#24021): a job each, set on Preferences' Pen page the way a 3D
//! mouse's buttons get theirs.
//!
//! A button with no job is left as the platform reports it: a browser makes the barrel a
//! right-click, and the eraser draws like the tip. The one exception is a pen that has shown only
//! one side button: that button's job is Right-click until someone sets another, whichever bit the
//! platform reports it as, so pressing it opens the menu. A button with a job loses the mouse
//! buttons the platform made of it and does the job instead:
//!
//! - Right-click presses the right button where the pen is and lets it go where the pen lets go,
//!   so the context menu, and the tool ring or radial menu where their preferences are on, open
//!   and pick the way they do with a mouse;
//! - Orbit turns the view by the pen's motion while the button is held ([`State::orbit`]);
//! - Nothing does nothing, not even what the platform makes of the button;
//! - any 3D mouse job (a view, a key, a command such as Undo) runs once on the press.
//!
//! The eraser counts as pressed while it touches the surface. A pen with no buttons still has one:
//! the tip held still for Select Other's hold, then moved on ([`PenButton::Hold`]). With no job
//! that draws a selection box, as before; with one, Select Other hands the hold over
//! ([`hold_moved`]) and the job runs from where the tip was held until the tip lifts. Held still
//! and lifted, it still opens Select Other. Buttons are named by what they are on the pen, never
//! by device; the platform's reader decides which bit is which (`docs/input-sources.md`).
//!
//! A hold always ends: when the pen reports its button up, on any pen `pointerup`, cancel or leave,
//! on a mouse's `pointerup` or cancel (a pen some systems report as a mouse), and when the frame
//! is lost (the window lost the focus, the page was hidden). A Right-click hold sends its release
//! then, so the right button egui holds is never left down.

use std::collections::BTreeMap;

use egui::{Event, PointerButton, Pos2, RawInput, Vec2};
use serde::{Deserialize, Serialize};

use crate::SolveApp;
use crate::input_sources::{PenCaps, Phase, PointerEvent, Source};
use crate::space_mouse::ButtonJob;

/// How far the pen moves with an Orbit button held before the view turns, in points: a press
/// that wobbles less is no drag.
const DRAG_SLOP: f32 = 4.0;

/// A pen button a job can be set for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, solidcraft_derive::DeserializePath)]
#[serde(rename_all = "snake_case")]
pub enum PenButton {
    /// The barrel button: the lower one, or the only one (the platform's right button).
    Barrel,
    /// A second barrel button (the platform's middle button).
    Side,
    /// The eraser end, or the button that turns the tip into one, touching the surface.
    Eraser,
    /// The tip held still, then moved on: every pen has it.
    Hold,
}

impl PenButton {
    pub const ALL: [PenButton; 4] = [PenButton::Barrel, PenButton::Side, PenButton::Eraser, PenButton::Hold];

    /// Whether this button is held after `e`.
    fn held(self, e: &PointerEvent) -> bool {
        // A `pointerup` comes only once every button is up, whatever bit it reports.
        if !e.is_pen() || matches!(e.phase, Phase::Up | Phase::Leave | Phase::Cancel) {
            return false;
        }
        match self {
            PenButton::Barrel => e.buttons & 2 != 0,
            PenButton::Side => e.buttons & 4 != 0,
            PenButton::Eraser => e.source == Source::Eraser && e.buttons & (1 | 32) != 0,
            // Only [`hold_moved`] starts it; the tip touching keeps it.
            PenButton::Hold => e.buttons & 1 != 0,
        }
    }

    /// The message id of its name.
    pub fn label(self) -> &'static str {
        match self {
            PenButton::Barrel => "ui.pen_barrel_button",
            PenButton::Side => "ui.pen_side_button",
            PenButton::Eraser => "ui.pen_eraser",
            PenButton::Hold => "ui.pen_hold_move",
        }
    }
}

/// The job `button` has: the one saved for it, or Right-click when it is the only side button the
/// pen has shown.
pub(crate) fn job(app: &SolveApp, button: PenButton) -> Option<PenJob> {
    app.preferences
        .pen_buttons
        .get(&button)
        .cloned()
        .or_else(|| (only_side_button(app.pointers.observed_pen_caps()) == Some(button)).then_some(PenJob::RightClick))
}

/// The pen's side button when it has shown exactly one, under whichever bit the platform uses.
pub(crate) fn only_side_button(caps: PenCaps) -> Option<PenButton> {
    match (caps.barrel, caps.side) {
        (true, false) => Some(PenButton::Barrel),
        (false, true) => Some(PenButton::Side),
        _ => None,
    }
}

/// What a pen button does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, solidcraft_derive::DeserializePath)]
#[serde(rename_all = "snake_case")]
pub enum PenJob {
    /// A right-click where the pen is.
    RightClick,
    /// Turn the view while held.
    Orbit,
    /// Nothing, not even what the platform makes of it.
    Nothing,
    /// A job a 3D mouse button can do, run once on the press.
    Run(ButtonJob),
}

/// A button with a job, held.
#[derive(Clone, Debug)]
struct Held {
    job: PenJob,
    from: Pos2,
    at: Pos2,
    moved: bool,
}

/// What the pen's jobs keep between frames, and what they say about this one.
#[derive(Debug, Default)]
pub struct State {
    held: [Option<Held>; 4],
    /// Where Select Other's hold moved on with a Hold job set: the job starts there next frame.
    hold_at: Option<Pos2>,
    /// The Hold's Right-click was pressed last frame: if no pen wheel took the press, it is let go
    /// at once, so it is a click (the menu, a tool's finish) and not a drag.
    hold_fresh: bool,
    /// How many held buttons press the synthetic right button: it goes down with the first and
    /// up with the last, so two buttons on Right-click make one press.
    right: u8,
    /// The keyboard's modifiers, kept from frame to frame (egui sends them only when they change).
    modifiers: egui::Modifiers,
    /// How far the pen moved with an Orbit button held in this frame: the view turns by it, once.
    pub(crate) orbit: Vec2,
    /// The start point for accumulated motion, kept even when its button was released.
    orbit_origin: Option<Pos2>,
}

impl State {
    /// Where the pending motion or current Orbit hold began: only that view turns.
    pub(crate) fn orbit_from(&self) -> Option<Pos2> {
        self.orbit_origin.or_else(|| self.held.iter().flatten().find(|h| h.job == PenJob::Orbit).map(|h| h.from))
    }

    /// Consume this frame's motion and its start point together.
    pub(crate) fn take_orbit(&mut self) -> Vec2 {
        self.orbit_origin = None;
        std::mem::take(&mut self.orbit)
    }

    /// Press the button in `slot` at `pos`: hold it, and do its job's press.
    fn start(&mut self, slot: usize, job: &PenJob, pos: Pos2, out: &mut Vec<Event>, run: &mut Vec<ButtonJob>) {
        if let Some(entry) = self.held.get_mut(slot) {
            *entry = Some(Held { job: job.clone(), from: pos, at: pos, moved: false });
        }
        match job {
            PenJob::RightClick => {
                self.right = self.right.saturating_add(1);
                if self.right == 1 {
                    out.extend([Event::PointerMoved(pos), secondary(pos, true)]);
                }
            }
            PenJob::Run(job) => run.push(job.clone()),
            PenJob::Orbit | PenJob::Nothing => {}
        }
    }

    /// Let go of the hold in `slot`, releasing its part of the synthetic right button at `at`.
    fn end(&mut self, slot: usize, at: Option<Pos2>, out: &mut Vec<Event>) {
        let Some(h) = self.held.get_mut(slot).and_then(Option::take) else { return };
        if h.job == PenJob::RightClick {
            self.right = self.right.saturating_sub(1);
            if self.right == 0 {
                let at = at.filter(|p| p.is_finite()).unwrap_or(h.at);
                out.extend([Event::PointerMoved(at), secondary(at, false)]);
            }
        }
    }

    /// Let go of every hold, as when the pen's contact is lost or the jobs are cleared.
    fn end_all(&mut self, out: &mut Vec<Event>) {
        for slot in 0..self.held.len() {
            self.end(slot, None, out);
        }
    }
}

/// A pen's tip, held still for Select Other's hold, moved on from `at`. With a Hold job, the job
/// takes the press from the next frame and this returns true (no selection box); without one,
/// false.
pub(crate) fn hold_moved(app: &mut SolveApp, at: Pos2) -> bool {
    let has_job = job(app, PenButton::Hold).is_some();
    if has_job {
        app.pen_buttons.hold_at = Some(at);
    }
    has_job
}

/// Before the frame: do the jobs of this frame's pen buttons, and take out the mouse buttons the
/// platform made of a button with a job. Nothing at all without a job.
pub(crate) fn apply(app: &mut SolveApp, ctx: &egui::Context, raw: &mut RawInput) {
    let jobs: Vec<(usize, PenButton, PenJob)> =
        PenButton::ALL.iter().enumerate().filter_map(|(slot, &button)| Some((slot, button, job(app, button)?))).collect();
    let wheel_open = crate::pen_wheel::is_open(app);
    let state = &mut app.pen_buttons;
    state.take_orbit();
    if let Some(m) = raw.events.iter().rev().find_map(|e| if let Event::ModifiersChanged(m) = e { Some(*m) } else { None }) {
        state.modifiers = m;
    }
    // A hold whose job was removed or changed ends here: its release would never come otherwise.
    // Its release goes before this frame's own events.
    let mut ended = Vec::new();
    for slot in 0..state.held.len() {
        let job = jobs.iter().find(|(s, ..)| *s == slot).map(|(.., job)| job);
        if state.held.get(slot).and_then(Option::as_ref).is_some_and(|h| Some(&h.job) != job) {
            state.end(slot, None, &mut ended);
        }
    }
    if jobs.is_empty() {
        state.hold_at = None;
        ended.append(&mut raw.events);
        raw.events = ended;
        return;
    }
    let mut out = Vec::new();
    let frame = app.pointers.frame();
    let lost = frame.lost;
    let events: Vec<PointerEvent> = frame.events.iter().filter(|e| e.source != Source::Touch).cloned().collect();
    // A button held since an earlier frame is the pen's whatever this frame says.
    let mut heard = state.held.iter().any(Option::is_some);
    let mut eraser = state.held.get(2).is_some_and(Option::is_some);
    let mut run = Vec::new();
    let hold_slot = PenButton::ALL.iter().position(|&b| b == PenButton::Hold).unwrap_or(3);
    // The tip has moved on since the press, so egui would never call its release a click.
    if std::mem::take(&mut state.hold_fresh)
        && !wheel_open
        && let Some(from) = state.held.get(hold_slot).and_then(Option::as_ref).filter(|h| h.job == PenJob::RightClick).map(|h| h.from)
    {
        state.end(hold_slot, Some(from), &mut ended);
    }
    if let Some(at) = state.hold_at.take()
        && let Some((.., job)) = jobs.iter().find(|(slot, ..)| *slot == hold_slot)
        && state.held.get(hold_slot).is_some_and(Option::is_none)
    {
        heard = true;
        state.hold_fresh = true;
        state.start(hold_slot, job, at, &mut out, &mut run);
    }
    for e in &events {
        let pos = e.sample.pos;
        if !e.is_pen() {
            // A mouse's release: a pen some systems report as a mouse lets go of its buttons here.
            if matches!(e.phase, Phase::Up | Phase::Cancel) {
                for slot in 0..state.held.len() {
                    state.end(slot, Some(pos), &mut out);
                }
            }
            continue;
        }
        let mut orbit = None;
        for (slot, button, job) in &jobs {
            let held = state.held.get(*slot).is_some_and(Option::is_some);
            match (held, button.held(e)) {
                (false, true) if *button != PenButton::Hold => {
                    heard = true;
                    eraser |= *button == PenButton::Eraser;
                    state.start(*slot, job, pos, &mut out, &mut run);
                }
                (true, true) => {
                    if let Some(h) = state.held.get_mut(*slot).and_then(Option::as_mut) {
                        h.moved |= beyond_slop(h.from, pos);
                        if h.job == PenJob::Orbit && h.moved {
                            orbit.get_or_insert((h.from, pos - h.at));
                        }
                        h.at = pos;
                    }
                }
                (true, false) => state.end(*slot, Some(pos), &mut out),
                (false, _) => {}
            }
        }
        if let Some((from, delta)) = orbit {
            state.orbit_origin.get_or_insert(from);
            state.orbit += delta;
        }
    }
    // Every contact was lost (the window lost focus, the page was hidden): no release will come.
    if lost {
        state.end_all(&mut out);
    }
    if !state.orbit.is_finite() {
        state.orbit = Vec2::ZERO;
    }
    // shortcut: the platform's right and middle presses can't be told apart by pen button, so
    // while one button with a job is held, the other button's presses are dropped too; tell them
    // apart if anyone binds only one of two buttons and misses the other.
    if heard {
        raw.events.retain(|e| match e {
            Event::PointerButton { button: PointerButton::Secondary | PointerButton::Middle, .. } => false,
            // The eraser's contact, which the platform makes a click.
            Event::PointerButton { button: PointerButton::Primary, .. } => !eraser,
            _ => true,
        });
    }
    // The synthetic events go in after that, so it never takes them out.
    ended.append(&mut raw.events);
    raw.events = ended;
    raw.events.extend(out);
    let modifiers = state.modifiers;
    for job in run {
        if !crate::space_mouse::behind_card(ctx, &job) {
            crate::space_mouse::run_button_job(app, &job, modifiers, raw);
        }
    }
}

/// Whether `to` is farther than [`DRAG_SLOP`] from `from`; the kernel measures it.
fn beyond_slop(from: Pos2, to: Pos2) -> bool {
    let point = |p: Pos2| [f64::from(p.x), f64::from(p.y), 0.0];
    solidcraft_kernel::points::point_distance(point(from), point(to)).map_or(true, |d| d.value > f64::from(DRAG_SLOP))
}

fn secondary(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE }
}

/// Saved jobs, each kept only if this version can read it.
pub(crate) fn jobs_that_read<'de, D: serde::Deserializer<'de>>(saved: D) -> Result<BTreeMap<PenButton, PenJob>, D::Error> {
    let saved = BTreeMap::<String, serde_json::Value>::deserialize(saved)?;
    Ok(saved
        .into_iter()
        .filter_map(|(button, job)| {
            let read = solidcraft_geom::path_de::from_value(serde_json::Value::String(button.clone()))
                .ok()
                .zip(solidcraft_geom::path_de::from_value(job).ok());
            if read.is_none() {
                log::warn!("preferences: the pen's `{button}` job can't be read; leaving it as the system reports it");
            }
            read
        })
        .collect())
}

#[cfg(test)]
#[path = "pen_buttons_tests.rs"]
mod tests;
