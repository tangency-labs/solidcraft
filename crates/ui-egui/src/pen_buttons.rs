//! What a pen's buttons do (#24021): a job each, set on Preferences' Pen page the way a 3D
//! mouse's buttons get theirs.
//!
//! A button with no job is left as the platform reports it, so nothing changes until someone sets
//! one: a browser makes the barrel a right-click, and the eraser draws like the tip. A button
//! with a job loses the mouse buttons the platform made of it and does the job instead:
//!
//! - Right-click presses the right button where the pen is and lets it go where the pen lets go,
//!   so the context menu, and the tool ring or radial menu where their preferences are on, open
//!   and pick the way they do with a mouse;
//! - Orbit turns the view by the pen's motion while the button is held ([`State::orbit`]);
//! - Nothing does nothing, not even what the platform makes of the button;
//! - any 3D mouse job (a view, a key, a command such as Undo) runs once on the press.
//!
//! The eraser counts as pressed while it touches the surface. Buttons are named by what they are
//! on the pen, never by device; the platform's reader decides which bit is which
//! (`docs/input-sources.md`).

use std::collections::BTreeMap;

use egui::{Event, PointerButton, Pos2, RawInput, Vec2};
use serde::{Deserialize, Serialize};

use crate::SolveApp;
use crate::input_sources::{Phase, PointerEvent, Source};
use crate::space_mouse::ButtonJob;

/// How far the pen moves with an Orbit button held before the view turns, in points: a press
/// that wobbles less is no drag.
const DRAG_SLOP: f32 = 4.0;

/// A pen button a job can be set for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PenButton {
    /// The barrel button: the lower one, or the only one (the platform's right button).
    Barrel,
    /// A second barrel button (the platform's middle button).
    Side,
    /// The eraser end, or the button that turns the tip into one, touching the surface.
    Eraser,
}

impl PenButton {
    pub const ALL: [PenButton; 3] = [PenButton::Barrel, PenButton::Side, PenButton::Eraser];

    /// Whether this button is held after `e`.
    fn held(self, e: &PointerEvent) -> bool {
        if !e.is_pen() || matches!(e.phase, Phase::Leave | Phase::Cancel) {
            return false;
        }
        match self {
            PenButton::Barrel => e.buttons & 2 != 0,
            PenButton::Side => e.buttons & 4 != 0,
            PenButton::Eraser => e.source == Source::Eraser && e.buttons & (1 | 32) != 0,
        }
    }

    /// The message id of its name.
    pub fn label(self) -> &'static str {
        match self {
            PenButton::Barrel => "ui.pen_barrel_button",
            PenButton::Side => "ui.pen_side_button",
            PenButton::Eraser => "ui.pen_eraser",
        }
    }
}

/// What a pen button does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    held: [Option<Held>; 3],
    /// How far the pen moved with an Orbit button held in this frame: the view turns by it.
    pub(crate) orbit: Vec2,
}

/// Before the frame: do the jobs of this frame's pen buttons, and take out the mouse buttons the
/// platform made of a button with a job. Nothing at all without a job.
pub(crate) fn apply(app: &mut SolveApp, raw: &mut RawInput) {
    app.pen_buttons.orbit = Vec2::ZERO;
    if app.preferences.pen_buttons.is_empty() {
        app.pen_buttons = State::default();
        return;
    }
    let jobs: Vec<(usize, PenButton, PenJob)> = PenButton::ALL
        .iter()
        .enumerate()
        .filter_map(|(slot, &button)| Some((slot, button, app.preferences.pen_buttons.get(&button)?.clone())))
        .collect();
    let events: Vec<PointerEvent> = app.pointers.frame().events.iter().filter(|e| e.is_pen()).cloned().collect();
    // A button held since an earlier frame is the pen's whatever this frame says.
    let mut heard = app.pen_buttons.held.iter().any(Option::is_some);
    let mut eraser = app.pen_buttons.held.get(2).is_some_and(Option::is_some);
    let (mut out, mut run) = (Vec::new(), Vec::new());
    for e in &events {
        let pos = e.sample.pos;
        for (slot, button, job) in &jobs {
            let state = &mut app.pen_buttons;
            let Some(entry) = state.held.get_mut(*slot) else { continue };
            match (entry.as_mut(), button.held(e)) {
                (None, true) => {
                    *entry = Some(Held { job: job.clone(), from: pos, at: pos, moved: false });
                    heard = true;
                    eraser |= *button == PenButton::Eraser;
                    match job {
                        PenJob::RightClick => out.extend([Event::PointerMoved(pos), secondary(pos, true)]),
                        PenJob::Run(job) => run.push(job.clone()),
                        PenJob::Orbit | PenJob::Nothing => {}
                    }
                }
                (Some(h), true) => {
                    h.moved |= beyond_slop(h.from, pos);
                    if h.job == PenJob::Orbit && h.moved {
                        state.orbit += pos - h.at;
                    }
                    h.at = pos;
                }
                (Some(h), false) => {
                    if h.job == PenJob::RightClick {
                        let at = if pos.is_finite() { pos } else { h.at };
                        out.extend([Event::PointerMoved(at), secondary(at, false)]);
                    }
                    *entry = None;
                }
                (None, false) => {}
            }
        }
    }
    if !app.pen_buttons.orbit.is_finite() {
        app.pen_buttons.orbit = Vec2::ZERO;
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
    raw.events.extend(out);
    // The keyboard's modifiers as egui last heard them this frame, for a key job's events.
    let modifiers = raw.events.iter().rev().find_map(|e| if let Event::ModifiersChanged(m) = e { Some(*m) } else { None }).unwrap_or_default();
    for job in run {
        crate::space_mouse::run_button_job(app, &job, modifiers, raw);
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
            let read = serde_json::from_value(serde_json::Value::String(button.clone())).ok().zip(serde_json::from_value(job).ok());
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
