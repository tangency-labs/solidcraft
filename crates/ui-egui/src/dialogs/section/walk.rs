//! Step Through in the Section Analysis window (#36650): the cut goes from one distance to another
//! in equal steps, a step at a time or playing. It only writes the window's Distance, as typing or
//! dragging the arrow does, so each position is the window's usual preview: no plane, no feature
//! and no undo step until Save, and Cancel leaves the section that was on show.
use super::{Dialog, Field, Kind, Session, SolveApp, ToolBody, ValueKind, base, render};
use solidcraft_ui_intent::form::{Control, Transport};

/// How long each position is shown while playing: long enough to see what the cut goes through.
const SECONDS: f64 = 0.5;
/// Distances this near are one position (mm).
const SAME: f64 = 1e-6;
/// The least step (mm), well above [`SAME`].
const LEAST: f64 = 1e-4;

/// What is typed in Step Through, and whether it plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Walk {
    start: String,
    end: String,
    step: String,
    /// Playing: when the next position is due, and the Distance it set last. Another one means the
    /// user moved the cut, which stops it.
    playing: Option<(f64, String)>,
}

impl Walk {
    /// As typed, not playing.
    pub(super) fn at_rest(&self) -> Self {
        Self { playing: None, ..self.clone() }
    }

    /// Only the step: the ends belonged to that plane and part.
    pub(super) fn step_only(&self) -> Self {
        Self { step: self.step.clone(), ..Self::default() }
    }

    fn positions(&self, s: &Session) -> Option<Positions> {
        let read = |text: &str| if text.trim().is_empty() { None } else { crate::length_input::eval(&s.doc, text, ValueKind::Length).ok() };
        Positions::new(read(&self.start)?, read(&self.end)?, read(&self.step)?)
    }
}

/// Distances from `start` to `end`, `step` apart. The end is always the last, also when the step
/// doesn't divide the way there: the last step is shorter then.
#[derive(Clone, Copy, Debug)]
struct Positions {
    start: f64,
    end: f64,
    step: f64,
}

impl Positions {
    fn new(start: f64, end: f64, step: f64) -> Option<Self> {
        let step = step.abs();
        ([start, end, step, end - start].into_iter().all(f64::is_finite) && step >= LEAST).then_some(Self { start, end, step })
    }

    /// How far `at` is along the way, less than zero before the start.
    fn along(&self, at: f64) -> f64 {
        if self.end < self.start { self.start - at } else { at - self.start }
    }

    /// The number of steps to `way` along, whole where it is a position but for round-off.
    fn steps(&self, way: f64) -> f64 {
        let (steps, whole) = (way / self.step, (way / self.step).round());
        if (steps - whole).abs() * self.step <= SAME { whole } else { steps }
    }

    /// The number of the last position, counted from 0.
    fn last(&self) -> f64 {
        self.steps(self.along(self.end)).ceil()
    }

    /// Position `k`, held between the first and the last.
    fn at(&self, k: f64) -> f64 {
        let way = self.step * k.max(0.0);
        if k >= self.last() {
            self.end
        } else if self.end < self.start {
            self.start - way
        } else {
            self.start + way
        }
    }

    /// Whether `at` is the end or beyond it.
    fn done(&self, at: f64) -> bool {
        self.along(at) >= self.along(self.end) - SAME
    }

    /// The first position after `at`; none at the end or beyond it.
    fn after(&self, at: f64) -> Option<f64> {
        (!self.done(at)).then(|| self.at(self.steps(self.along(at)).floor() + 1.0))
    }

    /// The last position before `at`; none at the start or before it.
    fn before(&self, at: f64) -> Option<f64> {
        if self.along(at) <= SAME {
            return None;
        }
        // The end can be less than a step after the position before it.
        let last = self.last();
        let k = if self.along(at) > self.along(self.end) + SAME { last } else { self.steps(self.along(at)).ceil() - 1.0 };
        Some(self.at(k.min(last)))
    }

    /// Which position `at` is, counted from 1.
    fn number(&self, at: f64) -> Option<f64> {
        let k = if (at - self.end).abs() <= SAME { self.last() } else { self.steps(self.along(at)) };
        (k >= 0.0 && (self.at(k.round()) - at).abs() <= SAME).then_some(k.round() + 1.0)
    }
}

/// The Step Through rows, and the next position while it plays.
pub(in crate::dialogs) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    let s = &app.session;
    // Without a plane there is nothing to move, and playing would go on unseen.
    let ready = base(s, d, false).is_ok();
    let Kind::Section { offset, placement, .. } = &mut d.kind else { return false };
    let walk = &mut placement.walk;
    let positions = walk.positions(s).filter(|_| ready);
    let now = crate::length_input::eval(&s.doc, offset, ValueKind::Length).ok().filter(|v| v.is_finite());
    let time = host.time_seconds();
    let mut go = None;
    if let Some((due, set)) = walk.playing.clone() {
        match positions.zip(now).filter(|_| set == *offset) {
            Some((p, now)) if time >= due => go = p.after(now),
            Some((p, now)) if !p.done(now) => {}
            _ => walk.playing = None,
        }
        if go.is_none() && time >= due {
            walk.playing = None;
        }
    }
    let status = positions
        .zip(go.or(now))
        .and_then(|(p, at)| Some(tr!("section.walk_at", n = &p.number(at)?.to_string(), count = &(p.last() + 1.0).to_string())));
    let mut action = None;
    let mut fields = vec![
        Field::expr("section_walk_start", "ui.start", &mut walk.start, ""),
        Field::expr("section_walk_end", "ui.end", &mut walk.end, ""),
        Field::expr("section_walk_step", "dialog.step", &mut walk.step, ""),
        Field::control("section_walk_play", Control::Playback { playing: walk.playing.is_some(), action: &mut action }).enabled(positions.is_some()),
    ];
    match &status {
        Some(status) => fields.push(Field::hint("section_walk_at", status)),
        None if positions.is_none() => fields.push(Field::hint("section_walk_needs", tr!("section.walk_needs"))),
        None => {}
    }
    let enter = render(host, [Field::section("section_walk", "section.walk", false, fields)]);
    if let (Some(action), Some(p)) = (action, positions) {
        let at = now.unwrap_or(p.start);
        go = match action {
            Transport::Start => Some(p.start),
            Transport::End => Some(p.end),
            Transport::Back => p.before(at),
            Transport::Forward => p.after(at),
            // From the start again once it is through.
            Transport::Play if p.done(at) || p.along(at) < -SAME => Some(p.start),
            Transport::Play | Transport::Stop => None,
        };
        walk.playing = (action == Transport::Play).then(|| (time + SECONDS, offset.clone()));
    }
    if let Some(at) = go {
        *offset = crate::length_input::precise(&s.doc, at);
        if let Some(playing) = &mut walk.playing {
            *playing = (time + SECONDS, offset.clone());
        }
        // The cut in this frame is the one before.
        host.request_frame_after(std::time::Duration::ZERO);
    } else if let Some((due, _)) = &walk.playing {
        host.request_frame_after(std::time::Duration::from_secs_f64((due - time).clamp(0.0, SECONDS)));
    }
    enter
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forward(p: Positions, from: f64) -> Vec<f64> {
        std::iter::successors(p.after(from), |at| p.after(*at)).take(50).collect()
    }

    fn back(p: Positions, from: f64) -> Vec<f64> {
        std::iter::successors(p.before(from), |at| p.before(*at)).take(50).collect()
    }

    fn near(got: &[f64], want: &[f64]) {
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?}, not {want:?}");
    }

    #[test]
    fn the_end_is_the_last_position_and_the_way_back_is_the_same() {
        let p = Positions::new(20.0, 35.0, 5.0).unwrap();
        near(&forward(p, 20.0), &[25.0, 30.0, 35.0]);
        near(&back(p, 35.0), &[30.0, 25.0, 20.0]);
        // The step doesn't divide the way.
        let p = Positions::new(0.0, 10.0, 4.0).unwrap();
        near(&forward(p, 0.0), &[4.0, 8.0, 10.0]);
        near(&back(p, 10.0), &[8.0, 4.0, 0.0]);
        assert_eq!([0.0, 8.0, 10.0, 9.0].map(|at| p.number(at)), [Some(1.0), Some(3.0), Some(4.0), None]);
        // A tenth is not exact in binary: still ten steps.
        assert_eq!(forward(Positions::new(0.0, 1.0, 0.1).unwrap(), 0.0).len(), 10);
    }

    #[test]
    fn a_way_down_is_walked_down_and_the_sign_of_the_step_does_not_matter() {
        for step in [4.0, -4.0] {
            let p = Positions::new(3.0, -6.0, step).unwrap();
            near(&forward(p, 3.0), &[-1.0, -5.0, -6.0]);
            near(&back(p, -6.0), &[-5.0, -1.0, 3.0]);
        }
    }

    #[test]
    fn a_cut_dragged_off_a_position_goes_to_the_next_one() {
        let p = Positions::new(0.0, 10.0, 4.0).unwrap();
        assert_eq!((p.after(5.0), p.before(5.0)), (Some(8.0), Some(4.0)));
        assert_eq!((p.after(-3.0), p.before(-3.0)), (Some(0.0), None));
        assert_eq!((p.after(12.0), p.before(12.0)), (None, Some(10.0)));
    }

    #[test]
    fn no_way_and_no_step_give_no_endless_walk() {
        for (start, end, step) in [(0.0, 1.0, 0.0), (0.0, f64::NAN, 1.0), (f64::MIN, f64::MAX, 1.0), (0.0, 1.0, f64::INFINITY)] {
            assert!(Positions::new(start, end, step).is_none(), "{start} {end} {step}");
        }
        let p = Positions::new(5.0, 5.0, 1.0).unwrap();
        assert_eq!((p.after(5.0), p.before(5.0), p.number(5.0)), (None, None, Some(1.0)));
        assert_eq!((p.after(2.0), p.before(9.0)), (Some(5.0), Some(5.0)));
    }
}
