//! One pen model for every platform (#24289).
//!
//! A pen never travels through egui's events: egui has pointer buttons and touches, and no idea
//! what a pen is. Each platform's backend (in the app crates, like the 3D mouse's) maps what its
//! pen reports into a [`PenFrame`] and hands it over once a frame through
//! [`crate::SolveApp::raw_input_hook_with_pen`]. Tools, gestures and Pencil mode read the frame,
//! never a browser's or an operating system's events, and nothing here names a platform type.
//!
//! A pen's life, as its samples tell it: [`PenPhase::Enter`] when it comes in range, then any
//! number of hovers ([`PenPhase::Hover`]) and contacts ([`PenPhase::Down`], [`PenPhase::Move`]
//! ..., [`PenPhase::Up`]), then [`PenPhase::Leave`]. [`PenPhase::Cancel`] ends whatever the pen
//! was doing without it counting. A pen that can't hover goes from `Enter` straight to `Down`.
//!
//! What a pen can't report is `None`, and [`PenCaps`] says what this pen has, so a tool does
//! without instead of guessing.
//!
//! The frame also says which of egui's own events are the pen's ([`PenFrame::pen_touches`],
//! [`PenFrame::pen_release`]), because the platform's pointer still reaches egui as a mouse or a
//! touch, and where a finger went down ([`PenFrame::finger_down`]).

use egui::{Event, PointerButton, Pos2, Vec2};

/// The most samples a frame carries. A pen reports a few hundred times a second, so this is
/// about a second of them.
pub const MAX_SAMPLES: usize = 256;
/// The most actions a frame carries.
pub const MAX_ACTIONS: usize = 16;
/// The most touches a frame names as a pen's.
pub const MAX_PEN_TOUCHES: usize = 32;
/// How far a pen tip may move between press and lift and still click, in points. A tip slides a
/// little on glass as it lands: on the HP Envy x360's pen in Chrome, 22 of 29 quick taps moved
/// more than egui's 6-point mouse click distance (`chrome155-linux-elan2513-taps.jsonl`), so a
/// button tap did nothing and a tap in the view became a box select. 12 is what Chromium's gesture
/// detector allows a stylus, and Pencil mode's finger tap (`pencil.rs`) allows the same.
pub const PEN_CLICK_DIST: f32 = 12.0;

/// One pen, from when it comes in range until it leaves. The backend numbers them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PenId(pub u32);

/// What a sample says happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PenPhase {
    /// The pen came in range.
    Enter,
    /// It moved, or a button changed, above the surface.
    Hover,
    /// It touched the surface.
    Down,
    /// It moved, or a button changed, on the surface.
    Move,
    /// It lifted off the surface.
    Up,
    /// It went out of range.
    Leave,
    /// The platform took the pen away (a cancelled pointer, the window losing the focus):
    /// a press or a lift before this in the frame does not count.
    Cancel,
}

/// Which end of the pen is used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PenTool {
    #[default]
    Tip,
    /// The eraser end, or a button that turns the tip into an eraser.
    Eraser,
}

/// The buttons held on the pen. A pen's physical button has the same name on every backend:
///
/// | | `barrel` | `side` | [`PenTool::Eraser`] |
/// |---|---|---|---|
/// | Linux, Wayland tablet protocol | `BTN_STYLUS` | `BTN_STYLUS2` | the eraser tool |
/// | Browser on Linux | `buttons` 4 | `buttons` 2 | `buttons` 32 |
/// | Browser elsewhere | `buttons` 2 | `buttons` 4 | `buttons` 32 |
///
/// The HP Envy x360's pen (ELAN2513) shows it: its plain button is `BTN_STYLUS` on Wayland and
/// `buttons` 4 in Chrome and Firefox on Linux, and its other button flips the tip to the eraser
/// on both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PenButtons {
    /// The barrel button: the lower one, or the only one.
    pub barrel: bool,
    /// A second button on the barrel.
    pub side: bool,
}

/// Something the pen did that has no position: a squeeze, a double-tap on the barrel. Each
/// platform maps what it has onto these, and tools see only the job bound to one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PenAction {
    Aux1,
    Aux2,
}

/// What this pen can report. A backend that learns it as the pen is used (a browser doesn't say
/// up front) turns each on when the pen first shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PenCaps {
    pub hover: bool,
    pub pressure: bool,
    pub tilt: bool,
    pub twist: bool,
    pub eraser: bool,
    pub barrel: bool,
    pub side: bool,
}

/// One report from a pen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PenSample {
    pub pen: PenId,
    pub phase: PenPhase,
    /// In egui points.
    pub pos: Pos2,
    /// In seconds, on egui's clock (`RawInput::time`).
    pub time: f64,
    /// The pen is on the surface after this sample.
    pub contact: bool,
    /// 0 to 1, in contact.
    pub pressure: Option<f32>,
    /// Radians from upright, towards +x and +y.
    pub tilt: Option<Vec2>,
    /// Radians about the barrel, 0 to 2π.
    pub twist: Option<f32>,
    pub tool: PenTool,
    pub buttons: PenButtons,
}

impl PenSample {
    /// A sample of a tip with nothing held and nothing more reported.
    pub fn new(pen: PenId, phase: PenPhase, pos: Pos2, time: f64) -> Self {
        let contact = matches!(phase, PenPhase::Down | PenPhase::Move);
        Self { pen, phase, pos, time, contact, pressure: None, tilt: None, twist: None, tool: PenTool::Tip, buttons: PenButtons::default() }
    }

    /// The bare tip: not the eraser, and no button held, which makes a contact another click.
    fn plain_tip(&self) -> bool {
        self.tool == PenTool::Tip && self.buttons == PenButtons::default()
    }
}

/// What the app was last used with. A mouse press is a mouse's when neither the pen nor a finger
/// made it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputKind {
    #[default]
    Mouse,
    Pen,
    Finger,
}

/// What this frame says the app is used with, if anything: a pen in range or in contact, a
/// finger down, or a press that is neither's.
pub fn input_kind(pen: &PenFrame, events: &[Event]) -> Option<InputKind> {
    if pen.samples.iter().any(|s| !matches!(s.phase, PenPhase::Leave | PenPhase::Cancel)) {
        return Some(InputKind::Pen);
    }
    let finger = |e: &Event| matches!(e, Event::Touch { id, phase: egui::TouchPhase::Start, .. } if !pen.pen_touches.contains(id));
    if pen.finger_down.is_some() || events.iter().any(finger) {
        return Some(InputKind::Finger);
    }
    events.iter().any(|e| matches!(e, Event::PointerButton { pressed: true, .. })).then_some(InputKind::Mouse)
}

/// What the platform knows about this frame's pen and contacts and egui doesn't.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PenFrame {
    /// The pen's reports since the last frame, oldest first.
    pub samples: Vec<PenSample>,
    pub actions: Vec<PenAction>,
    /// What the pen of `samples` can report.
    pub caps: PenCaps,
    /// egui touches that are a pen's, not a finger's, named when they start. Safari sends touch
    /// events for an Apple Pencil as well as pen pointer events, and eframe hands them on.
    pub pen_touches: Vec<egui::TouchId>,
    /// The primary release among this frame's egui events that is the pen tip's lift, where egui
    /// saw it ([`PenFrame::claim_release`]). A click that ends there is a pen tap.
    pub pen_release: Option<Pos2>,
    /// Where a finger went down on the app since the last frame. A backend whose platform runs a
    /// frame for the press before the touch events arrive (eframe on the web) reports it here.
    pub finger_down: Option<Pos2>,
}

impl PenFrame {
    /// Add a sample. A full frame keeps its newest: the sample takes the last one's place.
    pub fn push(&mut self, sample: PenSample) {
        if self.samples.len() >= MAX_SAMPLES {
            self.samples.pop();
        }
        self.samples.push(sample);
    }

    /// Name an egui touch a pen's.
    pub fn mark_touch(&mut self, id: egui::TouchId) {
        if self.pen_touches.len() < MAX_PEN_TOUCHES && !self.pen_touches.contains(&id) {
            self.pen_touches.push(id);
        }
    }

    /// Where the bare tip was pressed in this frame.
    pub fn tip_press(&self) -> Option<Pos2> {
        self.tip(PenPhase::Down)
    }

    /// Where the bare tip was lifted in this frame.
    pub fn tip_lift(&self) -> Option<Pos2> {
        self.tip(PenPhase::Up)
    }

    fn tip(&self, phase: PenPhase) -> Option<Pos2> {
        let mut at = None;
        for s in &self.samples {
            if s.phase == PenPhase::Cancel {
                at = None;
            } else if s.phase == phase && s.plain_tip() {
                at = Some(s.pos);
            }
        }
        at
    }

    /// Find the tip's lift among `events`, the frame's egui events as the platform made them:
    /// the last primary release is the pen's when it is near the lift. A backend calls this
    /// before it or anything else adds events of its own. Safari reports an Apple Pencil's lift
    /// twice (`pointerup` and `touchend`), a few points apart, and eframe makes a release of each.
    pub fn claim_release(&mut self, events: &[Event]) {
        let lift = self.tip_lift();
        self.pen_release = events
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } => Some(*pos),
                _ => None,
            })
            .filter(|pos| crate::pencil::is_pen_release(lift, *pos));
    }

    /// A backend's numbers are a device's: keep what is finite and in range, within the caps.
    pub(crate) fn sanitize(&mut self) {
        self.samples.retain(|s| s.pos.is_finite() && s.time.is_finite());
        self.samples.truncate(MAX_SAMPLES);
        for s in &mut self.samples {
            s.pressure = s.pressure.filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 1.0));
            s.tilt = s.tilt.filter(|t| t.is_finite());
            s.twist = s.twist.filter(|t| t.is_finite());
        }
        self.actions.truncate(MAX_ACTIONS);
        self.pen_touches.truncate(MAX_PEN_TOUCHES);
        self.pen_release = self.pen_release.filter(|p| p.is_finite());
        self.finger_down = self.finger_down.filter(|p| p.is_finite());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: Pos2 = Pos2::new(10.0, 20.0);

    fn sample(phase: PenPhase, pos: Pos2) -> PenSample {
        PenSample::new(PenId(1), phase, pos, 1.0)
    }

    fn frame(samples: Vec<PenSample>) -> PenFrame {
        PenFrame { samples, ..Default::default() }
    }

    fn release(pos: Pos2) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }
    }

    /// Only the bare tip presses and lifts: the eraser end and a contact with a button held do not.
    #[test]
    fn only_the_bare_tip_presses_and_lifts() {
        assert_eq!(frame(vec![sample(PenPhase::Down, P)]).tip_press(), Some(P));
        assert_eq!(frame(vec![sample(PenPhase::Up, P)]).tip_lift(), Some(P));
        assert_eq!(frame(vec![sample(PenPhase::Hover, P), sample(PenPhase::Move, P)]).tip_press(), None);
        let eraser = PenSample { tool: PenTool::Eraser, ..sample(PenPhase::Down, P) };
        let barrel = PenSample { buttons: PenButtons { barrel: true, side: false }, ..sample(PenPhase::Up, P) };
        assert_eq!(frame(vec![eraser]).tip_press(), None);
        let side = PenSample { buttons: PenButtons { barrel: false, side: true }, ..sample(PenPhase::Down, P) };
        assert_eq!(frame(vec![barrel]).tip_lift(), None);
        assert_eq!(frame(vec![side]).tip_press(), None);
    }

    /// A cancelled pen can't mark a later click as a pen tap; a press after the cancel counts.
    #[test]
    fn a_cancel_discards_the_press_and_the_lift_before_it() {
        let q = P + egui::vec2(5.0, 0.0);
        let f = frame(vec![sample(PenPhase::Down, P), sample(PenPhase::Up, P), sample(PenPhase::Cancel, P), sample(PenPhase::Down, q)]);
        assert_eq!(f.tip_lift(), None);
        assert_eq!(f.tip_press(), Some(q));
    }

    /// An Apple Pencil tap on an iPad, as Safari reported it: `pointerup` at (197, 272) and
    /// `touchend` at (199.5, 274), and eframe's two releases in one frame. It is a pen tap.
    #[test]
    fn safari_reports_a_pencil_lift_twice_a_few_points_apart() {
        let (up, end) = (egui::pos2(197.0, 272.0), egui::pos2(199.5, 274.0));
        let mut f = frame(vec![sample(PenPhase::Up, up)]);
        f.claim_release(&[release(up), Event::PointerGone, release(end)]);
        assert_eq!(f.pen_release, Some(end));
    }

    /// The lift is matched to the frame's last primary release, and only near it.
    #[test]
    fn a_release_far_from_the_lift_or_without_one_is_not_the_pens() {
        let far = P + egui::vec2(40.0, 0.0);
        let mut f = frame(vec![sample(PenPhase::Up, far)]);
        f.claim_release(&[release(P)]);
        assert_eq!(f.pen_release, None, "the lift was elsewhere");
        let mut f = frame(vec![sample(PenPhase::Up, P)]);
        f.claim_release(&[release(P), release(far)]);
        assert_eq!(f.pen_release, None, "a later release elsewhere is the frame's last");
        let mut f = frame(vec![sample(PenPhase::Down, P)]);
        f.claim_release(&[release(P)]);
        assert_eq!(f.pen_release, None, "no lift");
        let mut f = frame(vec![sample(PenPhase::Up, P)]);
        f.claim_release(&[]);
        assert_eq!(f.pen_release, None, "no release");
    }

    /// A frame holds at most `MAX_SAMPLES`, and its last sample is the newest.
    #[test]
    fn a_full_frame_keeps_its_newest_sample() {
        let mut f = PenFrame::default();
        for _ in 0..MAX_SAMPLES * 2 {
            f.push(sample(PenPhase::Move, P));
        }
        f.push(sample(PenPhase::Up, P));
        assert_eq!(f.samples.len(), MAX_SAMPLES);
        assert_eq!(f.tip_lift(), Some(P));
        for i in 0..100 {
            f.mark_touch(egui::TouchId(i));
            f.mark_touch(egui::TouchId(i));
        }
        assert_eq!(f.pen_touches.len(), MAX_PEN_TOUCHES);
    }

    /// The pen in range, a finger down and a press of neither each say what the app is used with;
    /// a frame of none of them says nothing, and a pen's own touch is not a finger.
    #[test]
    fn a_frame_says_what_the_app_is_used_with() {
        let press = Event::PointerButton { pos: P, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
        let touch = |id| Event::Touch { device_id: egui::TouchDeviceId(0), id, phase: egui::TouchPhase::Start, pos: P, force: None };
        assert_eq!(input_kind(&frame(vec![sample(PenPhase::Hover, P)]), std::slice::from_ref(&press)), Some(InputKind::Pen));
        assert_eq!(input_kind(&frame(vec![sample(PenPhase::Leave, P)]), &[]), None);
        let finger = PenFrame { finger_down: Some(P), ..Default::default() };
        assert_eq!(input_kind(&finger, std::slice::from_ref(&press)), Some(InputKind::Finger));
        assert_eq!(input_kind(&PenFrame::default(), &[touch(egui::TouchId(1))]), Some(InputKind::Finger));
        let mut stylus = PenFrame::default();
        stylus.mark_touch(egui::TouchId(1));
        assert_eq!(input_kind(&stylus, &[touch(egui::TouchId(1))]), None);
        assert_eq!(input_kind(&PenFrame::default(), &[press, release(P)]), Some(InputKind::Mouse));
        assert_eq!(input_kind(&PenFrame::default(), &[release(P), Event::PointerMoved(P)]), None);
    }

    /// Taps of the HP Envy x360's pen in Chrome, recorded on a beta: each tap's moves and lift
    /// relative to its press, in points and milliseconds. The tip slid 1 to 19 points as it
    /// landed. Through the app's hook and egui's own click rule, a pen tap clicks when it moved no
    /// more than `PEN_CLICK_DIST`; the same moves from a mouse click only within egui's 6 points.
    #[test]
    fn a_pen_tap_that_wobbles_still_clicks() {
        let taps: Vec<serde_json::Value> =
            include_str!("test_data/pen/chrome155-linux-elan2513-taps.jsonl").lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(taps.len(), 29);
        let at =
            |v: &serde_json::Value| (P + egui::vec2(v[0].as_f64().unwrap() as f32, v[1].as_f64().unwrap() as f32), v[2].as_f64().unwrap() / 1000.0);
        let mut h = crate::scenario::Harness::new();
        let ctx = h.ctx.clone();
        let mut time = 100.0;
        let frame = |h: &mut crate::scenario::Harness, event: Event, sample: Option<PenSample>, t: f64| {
            let mut raw = egui::RawInput { time: Some(t), events: vec![event], ..Default::default() };
            h.app.raw_input_hook_with_pen(&ctx, &mut raw, PenFrame { samples: sample.into_iter().collect(), ..Default::default() });
            let mut clicked = false;
            let _ = ctx.run_ui(raw, |ui| clicked = ui.add_sized(ui.available_size(), egui::Button::new("tap")).clicked());
            clicked
        };
        let mut clicks = |h: &mut crate::scenario::Harness, pen: bool| {
            let mut n = 0;
            for tap in &taps {
                time += 2.0;
                let sample = |phase, pos, t| pen.then(|| PenSample::new(PenId(1), phase, pos, t));
                frame(h, Event::PointerMoved(P), sample(PenPhase::Hover, P, time), time);
                frame(
                    h,
                    Event::PointerButton { pos: P, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                    sample(PenPhase::Down, P, time),
                    time,
                );
                for m in tap["moves"].as_array().unwrap() {
                    let (pos, t) = at(m);
                    frame(h, Event::PointerMoved(pos), sample(PenPhase::Move, pos, time + t), time + t);
                }
                let (pos, t) = at(&tap["up"]);
                n += usize::from(frame(h, release(pos), sample(PenPhase::Up, pos, time + t), time + t));
            }
            n
        };
        let within = |dist: f32| taps.iter().filter(|tap| tap["moves"].as_array().unwrap().iter().all(|m| at(m).0.distance(P) <= dist)).count();
        assert_eq!(within(PEN_CLICK_DIST), 23);
        assert_eq!(clicks(&mut h, true), within(PEN_CLICK_DIST), "a pen tap");
        assert_eq!(clicks(&mut h, false), 7, "a mouse that moves as much");
        assert_eq!(within(egui::InputOptions::default().max_click_dist), 7);
    }

    /// Whatever a backend hands over, the app reads finite numbers within the caps.
    #[test]
    fn hostile_frames_are_made_safe() {
        let bad = Pos2::new(f32::NAN, 1.0);
        let wild = PenSample {
            pressure: Some(f32::INFINITY),
            tilt: Some(Vec2::new(f32::NAN, 0.0)),
            twist: Some(f32::NEG_INFINITY),
            ..sample(PenPhase::Move, P)
        };
        let heavy = PenSample { pressure: Some(7.0), ..sample(PenPhase::Move, P) };
        let mut f = PenFrame {
            samples: vec![sample(PenPhase::Down, bad), PenSample { time: f64::NAN, ..sample(PenPhase::Down, P) }, wild, heavy],
            actions: vec![PenAction::Aux1; MAX_ACTIONS * 4],
            pen_touches: (0..1000).map(egui::TouchId).collect(),
            pen_release: Some(bad),
            finger_down: Some(bad),
            ..Default::default()
        };
        f.samples.extend(std::iter::repeat_n(sample(PenPhase::Move, P), MAX_SAMPLES * 4));
        f.sanitize();
        assert_eq!(f.samples.len(), MAX_SAMPLES);
        assert_eq!((f.samples[0].pressure, f.samples[0].tilt, f.samples[0].twist), (None, None, None));
        assert_eq!(f.samples[1].pressure, Some(1.0));
        assert_eq!(f.tip_press(), None, "the presses at no place and at no time are gone");
        assert_eq!((f.actions.len(), f.pen_touches.len()), (MAX_ACTIONS, MAX_PEN_TOUCHES));
        assert_eq!((f.pen_release, f.finger_down), (None, None));
    }
}
