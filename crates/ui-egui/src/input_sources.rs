//! Raw pointer input with its source kept: mouse, pen, eraser or touch, with everything the
//! platform says about each contact (pressure, tilt, twist, contact size, coalesced and
//! predicted samples).
//!
//! The rule (docs/input-sources.md): never normalize the source away. egui gets its usual events
//! for widgets; beside them each platform fills a [`PointerFrame`] from its own events (the web
//! app from the canvas's PointerEvents, the desktop app from winit) and hands it to the app before
//! each frame (`SolveApp::raw_input_hook_with_input`). Tools and navigation read the source from
//! here instead of guessing it from egui's merged pointer.
//!
//! Everything here comes from the platform and is treated as hostile: positions that are not
//! finite drop the event, numbers are clamped to their documented ranges, and the frame keeps at
//! most [`MAX_EVENTS`] events with at most [`MAX_SAMPLES`] coalesced and [`MAX_PREDICTED`]
//! predicted samples each.

use egui::{Event, PointerButton, Pos2, Vec2};

use crate::pencil::PlatformTaps;

/// The most events one frame keeps. Moves past it are dropped (and counted); downs, ups and
/// cancels have [`MAX_STATE_EVENTS`] more room, so a contact's start and end survive a flood.
pub const MAX_EVENTS: usize = 1024;
/// Extra room for state changes (down, up, cancel, enter, leave) once [`MAX_EVENTS`] is reached.
pub const MAX_STATE_EVENTS: usize = 256;
/// The most coalesced samples kept with one event.
pub const MAX_SAMPLES: usize = 64;
/// The most predicted samples kept with one event.
pub const MAX_PREDICTED: usize = 16;
/// The most contacts followed at once.
pub const MAX_CONTACTS: usize = 32;
/// The most touches the platform names with a source in one frame.
pub const MAX_TOUCH_SOURCES: usize = 32;
/// Bound the discrete barrel actions retained between frames, independently of hover moves.
pub const MAX_PEN_ACTIONS: usize = 16;
/// How far a bare pen tip may slide between press and lift and still click, in points: what
/// Chromium's gesture detector allows a stylus. A tip slides a little as it lands on glass, often
/// more than egui's 6-point mouse click distance.
pub const PEN_CLICK_DIST: f32 = 12.0;
/// The largest coordinate, in points, a position may have.
const MAX_COORD: f32 = 1.0e6;
/// The largest contact width or height, in points.
const MAX_CONTACT: f32 = 1.0e4;

/// What made the input. Kept as the platform said: a pen is never turned into a mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Mouse,
    /// A pen's tip (or its barrel buttons).
    Pen,
    /// A pen's eraser end, or its eraser button held.
    Eraser,
    Touch,
    /// The platform did not say.
    Unknown,
}

/// What happened to the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// A button went down or a contact touched.
    Down,
    /// It moved, held or hovering.
    Move,
    /// A button was let go or a contact lifted.
    Up,
    /// The platform took the contact back (a system gesture, a lost capture): no `Up` follows.
    Cancel,
    /// A hovering pointer came over the canvas.
    Enter,
    /// It left the canvas.
    Leave,
}

/// A pen's angle, both ways the platforms report it. Each part is `None` when the platform
/// didn't say.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tilt {
    /// Degrees from the screen's normal toward +x, -90..=90.
    pub x: Option<f32>,
    /// Degrees from the screen's normal toward +y (down the screen), -90..=90.
    pub y: Option<f32>,
    /// Radians between the pen and the screen, 0 (flat) ..= pi/2 (upright).
    pub altitude: Option<f32>,
    /// Radians around the screen's normal from +x, 0..2 pi.
    pub azimuth: Option<f32>,
}

/// Where the pointer was and how it touched, at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    /// In canvas points (egui's coordinates).
    pub pos: Pos2,
    /// Seconds on the platform's own monotonic clock.
    pub time: f64,
    /// 0..=1; `None` when the device has no pressure (a mouse, most touchscreens).
    pub pressure: Option<f32>,
    /// A pen barrel's wheel or finger pressure, -1..=1.
    pub tangential_pressure: Option<f32>,
    pub tilt: Tilt,
    /// Degrees of rotation about the pen's own axis, 0..360.
    pub twist: Option<f32>,
    /// The contact's width and height in points.
    pub contact: Option<Vec2>,
}

/// One pointer event from the platform.
#[derive(Clone, Debug, PartialEq)]
pub struct PointerEvent {
    pub source: Source,
    /// The platform's id for this pointer, stable from its `Down` to its `Up`.
    pub id: i64,
    /// The platform's primary pointer of its kind (the first finger, the mouse).
    pub is_primary: bool,
    pub phase: Phase,
    /// The buttons held now, as a bitmask: 1 primary (or the pen's tip), 2 secondary, 4 middle,
    /// 8 back, 16 forward, 32 the pen's eraser.
    pub buttons: u16,
    /// The button that changed for `Down` and `Up` (0 primary, 1 middle, 2 secondary, 3 back,
    /// 4 forward, 5 eraser), as the web numbers them.
    pub button: Option<u8>,
    /// The event happened on the app's canvas (not on other page content or outside the window).
    pub on_canvas: bool,
    /// The event's own sample.
    pub sample: Sample,
    /// Samples the platform joined into this event since the last one, oldest first.
    pub coalesced: Vec<Sample>,
    /// Where the platform expects the pointer next, soonest first.
    pub predicted: Vec<Sample>,
}

impl PointerEvent {
    /// A plain event with no detail beyond position and time, for platforms and tests that have
    /// nothing more.
    pub fn new(source: Source, id: i64, phase: Phase, pos: Pos2, time: f64) -> Self {
        Self {
            source,
            id,
            is_primary: true,
            phase,
            buttons: 0,
            button: None,
            on_canvas: true,
            sample: Sample { pos, time, ..Default::default() },
            coalesced: Vec::new(),
            predicted: Vec::new(),
        }
    }

    /// The pen's tip or its eraser.
    pub fn is_pen(&self) -> bool {
        matches!(self.source, Source::Pen | Source::Eraser)
    }
}

fn clamp_opt(v: Option<f32>, lo: f32, hi: f32) -> Option<f32> {
    v.filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi))
}

impl Sample {
    /// The sample with hostile values made safe; `None` when its position is not usable.
    pub fn sanitized(self) -> Option<Self> {
        let finite = self.pos.is_finite() && self.pos.x.abs() <= MAX_COORD && self.pos.y.abs() <= MAX_COORD;
        if !finite {
            return None;
        }
        let tau = std::f32::consts::TAU;
        Some(Self {
            pos: self.pos,
            time: if self.time.is_finite() { self.time } else { 0.0 },
            pressure: clamp_opt(self.pressure, 0.0, 1.0),
            tangential_pressure: clamp_opt(self.tangential_pressure, -1.0, 1.0),
            tilt: Tilt {
                x: clamp_opt(self.tilt.x, -90.0, 90.0),
                y: clamp_opt(self.tilt.y, -90.0, 90.0),
                altitude: clamp_opt(self.tilt.altitude, 0.0, std::f32::consts::FRAC_PI_2),
                azimuth: self.tilt.azimuth.filter(|a| a.is_finite()).map(|a| a.rem_euclid(tau)),
            },
            twist: self.twist.filter(|t| t.is_finite()).map(|t| t.rem_euclid(360.0)),
            contact: self.contact.filter(|c| c.is_finite()).map(|c| Vec2::new(c.x.clamp(0.0, MAX_CONTACT), c.y.clamp(0.0, MAX_CONTACT))),
        })
    }
}

impl PointerEvent {
    /// The event with hostile values made safe and its samples capped; `None` when its own
    /// position is not usable. Unusable coalesced or predicted samples are left out.
    pub fn sanitized(mut self) -> Option<Self> {
        self.sample = self.sample.sanitized()?;
        self.button = self.button.filter(|b| *b <= 31);
        self.coalesced = self.coalesced.into_iter().filter_map(Sample::sanitized).take(MAX_SAMPLES).collect();
        self.predicted = self.predicted.into_iter().filter_map(Sample::sanitized).take(MAX_PREDICTED).collect();
        Some(self)
    }
}

/// A completed barrel interaction, after respecting the platform's preferred action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PenAction {
    ToggleEraser,
    PreviousTool,
    ToolPalette,
}

/// What the platform said about the pointers since the last frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointerFrame {
    pub events: Vec<PointerEvent>,
    pub pen_actions: Vec<PenAction>,
    /// egui-winit emits a single mouse pointer for its first native touch. On iPad the typed
    /// Pencil stream must own that pointer even when a finger touched first.
    pub native_touch_pointer: bool,
    /// egui touches (by the id eframe gave them) whose source the platform named. Safari sends
    /// touch events for an Apple Pencil (`touchType: "stylus"`) as well as its pen pointer events,
    /// and eframe hands those on as egui touches.
    pub touch_sources: Vec<(egui::TouchId, Source)>,
    /// Every contact was lost (the window lost the focus, the page was hidden): none of them will
    /// be heard lifted.
    pub lost: bool,
    /// Events left out because the frame was full.
    pub dropped: u32,
}

impl PointerFrame {
    /// Keep a completed Pencil barrel action without inventing a tip press.
    pub fn push_pen_action(&mut self, action: PenAction) {
        if self.pen_actions.len() < MAX_PEN_ACTIONS {
            self.pen_actions.push(action);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// Add an event, sanitized; returns whether it was kept.
    pub fn push(&mut self, event: PointerEvent) -> bool {
        let terminal = matches!(event.phase, Phase::Up | Phase::Cancel);
        let Some(event) = event.sanitized() else {
            self.dropped = self.dropped.saturating_add(1);
            self.lost |= terminal;
            return false;
        };
        let room = if event.phase == Phase::Move { MAX_EVENTS } else { MAX_EVENTS + MAX_STATE_EVENTS };
        if self.events.len() >= room {
            self.dropped = self.dropped.saturating_add(1);
            // A contact's end that doesn't fit must not leave the contact reported down: every
            // contact is let go instead, as when the window loses the focus.
            if matches!(event.phase, Phase::Up | Phase::Cancel) {
                self.lost = true;
            }
            return false;
        }
        self.events.push(event);
        true
    }

    /// Name the source of an egui touch.
    pub fn note_touch_source(&mut self, id: egui::TouchId, source: Source) {
        if self.touch_sources.len() < MAX_TOUCH_SOURCES && !self.touch_sources.iter().any(|(t, _)| *t == id) {
            self.touch_sources.push((id, source));
        }
    }

    /// Nothing happened.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.pen_actions.is_empty() && self.touch_sources.is_empty() && !self.lost
    }
}

/// A contact that is down now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub source: Source,
    pub id: i64,
    /// Where it went down.
    pub start: Pos2,
    /// Its latest sample.
    pub last: Sample,
    /// It went down on the canvas.
    pub on_canvas: bool,
}

/// The pointers as the platform reports them, followed from frame to frame.
#[derive(Clone, Debug, Default)]
pub struct Pointers {
    contacts: Vec<Contact>,
    /// A single unchorded contact that can still become a short, still tap.
    tool_tap: Option<PointerEvent>,
    tool_tap_release: Option<(Pos2, Pos2)>,
    held_tool_tap_release: Option<(Pos2, Pos2)>,
    /// The pen tip that pressed on the canvas, with every button held before its lift.
    pen_contact: Option<(i64, u16)>,
    /// An eraser press, independent of the contact retained while a barrel button is held.
    eraser_contact: Option<i64>,
    /// The latest hovering or held pointer's source, for tools that change with it.
    latest: Option<(Source, Pos2)>,
    /// This frame's events, kept for tools to read.
    frame: PointerFrame,
    /// A pen hold opened a row's menu: the tip's lift is dropped (`pencil::pen_hold_menu`).
    pub(crate) hold_menu: bool,
    /// Features reported by pens or their selected digitizer since the app started.
    pen_caps: PenCaps,
    /// Capabilities confirmed by pointer input, kept separate from a shared digitizer descriptor.
    observed_pen_caps: PenCaps,
    /// The latest pen or eraser event, as the platform reported it, for Preferences' readout.
    pen_reading: Option<PenReading>,
}

/// One pen event as the platform reported it: its source, its raw button bits and its sample.
/// Preferences shows it as it is, so a tester can see what the hardware sends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PenReading {
    pub source: Source,
    pub phase: Phase,
    /// The platform's button bits (1 tip, 2 barrel, 4 middle, 32 eraser, as the web numbers them).
    pub buttons: u16,
    pub sample: Sample,
}

impl PenReading {
    /// A tip bit is contact; barrel and eraser bits alone also occur while hovering.
    /// Positive pressure covers platforms that omit the tip bit during an eraser press.
    pub fn touching(&self) -> bool {
        self.buttons & 1 != 0 || (self.buttons != 0 && self.sample.pressure.is_some_and(|p| p > 0.0))
    }
}

/// Features reported by pen input or an explicitly selected digitizer descriptor, named by
/// feature rather than device. A descriptor can cover several compatible pens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PenCaps {
    /// A pen reported input or its digitizer was explicitly detected.
    pub pen: bool,
    /// The eraser end, or the button that turns the tip into one.
    pub eraser: bool,
    /// The barrel button (the browser's right button).
    pub barrel: bool,
    /// A second barrel button (the browser's middle button).
    pub side: bool,
    /// The pen moved above the screen without touching it.
    pub hover: bool,
}

impl PenCaps {
    /// Take in what one event says about its pen.
    fn note(&mut self, e: &PointerEvent) {
        if !e.is_pen() {
            return;
        }
        self.pen = true;
        self.eraser |= e.source == Source::Eraser || e.buttons & 32 != 0;
        self.barrel |= e.buttons & 2 != 0;
        self.side |= e.buttons & 4 != 0;
        // A barrel press can be a Down or Move with zero pressure, without tip contact.
        // Pressure can be absent, so retain button-free moves as evidence of hover too.
        self.hover |= matches!(e.phase, Phase::Down | Phase::Move)
            && e.buttons & 1 == 0
            && (e.sample.pressure == Some(0.0) || (e.phase == Phase::Move && e.buttons == 0));
    }
}

/// Cancel the pointer's current gesture using stock egui APIs without producing a click or
/// drag release, retaining keyboard focus so a fresh press in the same frame can capture a new
/// widget cleanly.
fn cancel_pointer_interaction(ctx: &egui::Context, raw: &mut egui::RawInput, next_pos: Option<Pos2>) {
    ctx.stop_dragging();
    egui::DragAndDrop::clear_payload(ctx);
    ctx.input_mut(|input| input.pointer = egui::PointerState::default());
    if let Some(pos) = next_pos {
        // With `pointer` reset above, `could_any_button_be_click()` is false, so this release
        // clears egui's `potential_click_id` without clicking the old widget or raising a
        // primary release before the fresh press in `raw.events` runs.
        raw.events.push(Event::PointerButton { pos, button: PointerButton::Extra2, pressed: false, modifiers: egui::Modifiers::NONE });
    }
}

impl Pointers {
    /// Give an explicitly identified native Pencil the widget pointer. Keep all touch events
    /// for the shared navigation/palm filter; only replace egui-winit's first-touch mouse mirror.
    /// Returns whether cancellation or a source change discarded the previous widget press.
    pub(crate) fn native_pen_pointer(&self, ctx: &egui::Context, raw: &mut egui::RawInput, frame: &PointerFrame) -> bool {
        let mut active_pen = self
            .pen_contact
            .map(|(id, _)| id)
            .or_else(|| self.contacts.iter().find(|c| matches!(c.source, Source::Pen | Source::Eraser)).map(|c| c.id));
        // A hovering pen never takes a held pointer. Only an existing contact or a new
        // contact press may replace the native finger/mouse mirror.
        let pen = active_pen.is_some() || frame.events.iter().any(|e| e.is_pen() && e.phase == Phase::Down);
        // egui-winit emits PointerGone, but no release, when its primary finger is cancelled.
        // A secondary finger/palm cancellation must not discard a Pencil's held widget press.
        let finger_cancel = !pen
            && frame.events.iter().any(|e| e.source == Source::Touch && e.is_primary && e.phase == Phase::Cancel)
            && raw.events.iter().any(|e| matches!(e, Event::PointerGone));
        if !frame.native_touch_pointer {
            return false;
        }
        if !(frame.lost || pen || finger_cancel) {
            // Hover shares egui's usual preselection/widget path, but never takes a held
            // finger, mouse or tip's pointer and never manufactures a click.
            if self.contacts.is_empty()
                && !ctx.input(|input| input.pointer.any_down())
                && !frame.events.iter().any(|event| event.phase == Phase::Down)
                && !frame.events.iter().any(|event| event.source == Source::Mouse)
                && !raw.events.iter().any(|event| matches!(event, Event::PointerButton { pressed: true, .. }))
            {
                for event in frame.events.iter().filter(|event| event.is_pen() && event.buttons == 0) {
                    match event.phase {
                        Phase::Enter | Phase::Move => raw.events.push(Event::PointerMoved(event.sample.pos)),
                        Phase::Leave => raw.events.push(Event::PointerGone),
                        _ => {}
                    }
                }
            }
            // egui-winit releases at its last cursor move, not the touch's final position.
            // Match only its Touch End -> Primary Up -> PointerGone mirror. Consume every
            // typed lift in order, including secondary fingers, since an id can be reused.
            let mut lifts = std::collections::HashMap::<i64, std::collections::VecDeque<bool>>::new();
            for event in frame.events.iter().filter(|e| e.source == Source::Touch && e.phase == Phase::Up) {
                lifts.entry(event.id).or_default().push_back(event.is_primary);
            }
            for index in 0..raw.events.len() {
                let Some(Event::Touch { id, phase: egui::TouchPhase::End, pos, .. }) = raw.events.get(index) else { continue };
                let id = i64::from_ne_bytes(id.0.to_ne_bytes());
                let primary = lifts.get_mut(&id).and_then(std::collections::VecDeque::pop_front);
                let Some(sample) = (Sample { pos: *pos, ..Default::default() }).sanitized() else { continue };
                if primary == Some(true)
                    && matches!(raw.events.get(index + 2), Some(Event::PointerGone))
                    && let Some(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. }) = raw.events.get_mut(index + 1)
                {
                    *pos = sample.pos;
                }
            }
            return false;
        }
        // egui 0.37 carries modifier changes as events. Preserve the state at each native
        // touch, including a modifier released later in the same frame as the Pencil press.
        let mut modifiers = ctx.input(|input| input.modifiers);
        let mut touch_modifiers = std::collections::HashMap::<(i64, bool), std::collections::VecDeque<egui::Modifiers>>::new();
        for event in &raw.events {
            match event {
                Event::ModifiersChanged(state) => modifiers = *state,
                Event::WindowFocused(false) => modifiers = egui::Modifiers::NONE,
                Event::Touch { id, phase: phase @ (egui::TouchPhase::Start | egui::TouchPhase::End), .. } => {
                    let id = i64::from_ne_bytes(id.0.to_ne_bytes());
                    touch_modifiers.entry((id, *phase == egui::TouchPhase::Start)).or_default().push_back(modifiers);
                }
                _ => {}
            }
        }
        raw.events.retain(|event| !matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone));
        if frame.lost {
            cancel_pointer_interaction(ctx, raw, None);
            return true;
        }

        let mut pointer_down = ctx.input(|input| input.pointer.primary_down());
        let mut active_finger = active_pen.is_none().then(|| self.contacts.iter().find(|c| c.source == Source::Touch).map(|c| c.id)).flatten();
        let mut cancelled = false;
        let mut routed = Vec::new();
        for (index, event) in frame.events.iter().enumerate() {
            if event.is_pen() {
                match event.phase {
                    Phase::Down if active_pen.is_none_or(|id| id == event.id) => {
                        if active_pen.is_none() && pointer_down {
                            // A Pencil taking over a finger's widget must discard its click
                            // capture too, not just reset the pointer's press position.
                            cancelled = true;
                            routed.clear();
                        }
                        active_pen = Some(event.id);
                        active_finger = None;
                        pointer_down = true;
                        routed.push(index);
                    }
                    Phase::Move if active_pen == Some(event.id) => routed.push(index),
                    Phase::Up if active_pen == Some(event.id) => {
                        active_pen = None;
                        pointer_down = false;
                        routed.push(index);
                    }
                    Phase::Cancel if active_pen == Some(event.id) => {
                        active_pen = None;
                        pointer_down = false;
                        cancelled = true;
                        routed.clear();
                    }
                    _ => {}
                }
            } else if event.source == Source::Touch && event.is_primary && active_pen.is_none() {
                match event.phase {
                    // A finger that landed before the Pencil lifted is still a palm. Only
                    // a fresh press after the lift can take the pointer in this frame.
                    Phase::Down => {
                        active_finger = Some(event.id);
                        pointer_down = true;
                        routed.push(index);
                    }
                    Phase::Move if active_finger == Some(event.id) => routed.push(index),
                    Phase::Up if active_finger == Some(event.id) => {
                        active_finger = None;
                        pointer_down = false;
                        routed.push(index);
                    }
                    Phase::Cancel if active_finger == Some(event.id) => {
                        active_finger = None;
                        pointer_down = false;
                        cancelled = true;
                        routed.clear();
                    }
                    _ => {}
                }
            }
        }
        if cancelled {
            // Cancel before processing a fresh press. stop_dragging alone leaves the old
            // widget's potential click alive when both events reach the same frame.
            let next_pos = routed.first().map(|&index| frame.events[index].sample.pos);
            cancel_pointer_interaction(ctx, raw, next_pos);
        }
        let mut routed = routed.into_iter().peekable();
        for (index, event) in frame.events.iter().enumerate() {
            let pos = event.sample.pos;
            // Consume modifiers even for the discarded prefix: a new contact may reuse its id.
            let event_modifiers = matches!(event.phase, Phase::Down | Phase::Up).then(|| {
                touch_modifiers.get_mut(&(event.id, event.phase == Phase::Down)).and_then(std::collections::VecDeque::pop_front).unwrap_or(modifiers)
            });
            if routed.next_if_eq(&index).is_none() {
                continue;
            }
            match event.phase {
                Phase::Down | Phase::Move => raw.events.push(Event::PointerMoved(pos)),
                _ => {}
            }
            if matches!(event.phase, Phase::Down | Phase::Up) {
                let pressed = event.phase == Phase::Down;
                let modifiers = event_modifiers.unwrap_or(modifiers);
                raw.events.push(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
                if event.phase == Phase::Up {
                    raw.events.push(Event::PointerGone);
                }
            }
        }
        cancelled
    }

    /// The contacts down now.
    pub fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    /// A pen tip is on the screen now.
    pub fn pen_down(&self) -> bool {
        self.pen_contact.is_some() || self.contacts.iter().any(|c| c.source == Source::Pen)
    }

    /// The source and position of the latest pointer event, hovering or held.
    pub fn latest(&self) -> Option<(Source, Pos2)> {
        self.latest
    }

    /// This frame's events.
    pub fn frame(&self) -> &PointerFrame {
        &self.frame
    }

    /// Whether this frame is part of a bare tip's press (the tip alone on the canvas: no barrel
    /// button, not the eraser), given the contact whose bare press went on from the last frame,
    /// and that contact if its press goes on after this frame. A press runs from the frame the tip
    /// lands in to the frame that contact lifts or is cancelled in; a press after it in the same
    /// frame counts only if it is bare itself. Read after [`Self::begin_frame`].
    pub fn bare_tip_press(&self, was: Option<i64>) -> (bool, Option<i64>) {
        let (mut now, mut tip) = (was.is_some(), was);
        for e in self.frame.events.iter().filter(|e| e.is_pen()) {
            let mine = tip == Some(e.id);
            match e.phase {
                Phase::Down if e.source == Source::Pen && e.button == Some(0) && e.buttons == 1 && e.on_canvas => {
                    (now, tip) = (true, Some(e.id));
                }
                // The tip's own lift, as begin_frame ends the pen's contact: a barrel button let go
                // while the tip stays down doesn't end it.
                Phase::Cancel if mine => tip = None,
                Phase::Up if mine && e.button == Some(0) => tip = None,
                Phase::Down | Phase::Up | Phase::Move if mine && e.buttons & 1 == 0 => tip = None,
                _ => {}
            }
        }
        (now, tip.filter(|id| self.pen_contact.is_some_and(|(c, _)| c == *id)))
    }

    /// Features reported by pens or their selected digitizer since the app started.
    pub fn pen_caps(&self) -> PenCaps {
        self.pen_caps
    }

    /// Capabilities confirmed by pointer input, for automatic input jobs.
    pub fn observed_pen_caps(&self) -> PenCaps {
        self.observed_pen_caps
    }

    /// Add descriptor capabilities without inventing a pointer event or a hover reading.
    pub fn note_pen_descriptor(&mut self, caps: crate::pen_detection::Capabilities) {
        self.pen_caps.pen = true;
        self.pen_caps.barrel |= caps.barrel;
        self.pen_caps.side |= caps.secondary_barrel;
        self.pen_caps.eraser |= caps.eraser || caps.invert;
    }

    /// The latest pen or eraser event, as the platform reported it.
    pub fn pen_reading(&self) -> Option<PenReading> {
        self.pen_reading
    }

    /// How many fingers are on the screen now.
    pub fn fingers_down(&self) -> usize {
        self.contacts.iter().filter(|c| c.source == Source::Touch).count()
    }

    /// This frame's short, still pen or finger tap, matched to the viewport click separately.
    pub(crate) fn tool_tap(&self, could_click: bool) -> Option<(Pos2, Pos2)> {
        self.tool_tap_release.filter(|_| could_click)
    }

    /// Keep a tool's tap with a click held after typing, including a filtered finger click.
    pub(crate) fn hold_tool_tap(&mut self, held: bool) {
        if held {
            self.held_tool_tap_release = self.tool_tap_release.take().or(self.held_tool_tap_release);
        } else {
            self.tool_tap_release = self.tool_tap_release.or(self.held_tool_tap_release.take());
        }
    }

    pub(crate) fn has_held_tool_tap(&self) -> bool {
        self.held_tool_tap_release.is_some()
    }

    /// Identify mirrored pen touches before window recovery reads their duplicate presses.
    /// Use the same contact matching as source filtering, without advancing the frame.
    pub fn pen_touch_ids(&self, frame: &PointerFrame, events: &[Event]) -> Vec<egui::TouchId> {
        let mut eraser_contact = self.eraser_contact;
        stylus_touches(&self.contacts, self.pen_contact.map(|(id, _)| id), &mut eraser_contact, frame, events)
    }

    /// Take in a frame's pointer events and work out what Pencil mode and the click logic need
    /// to know about this frame's taps. `events` is egui's input for the frame so far: a pen's
    /// lift is matched to the primary release eframe made for it.
    pub fn begin_frame(&mut self, frame: PointerFrame, events: &[Event]) -> PlatformTaps {
        self.tool_tap_release = None;
        let mut active: Vec<_> = self.contacts.iter().map(|c| (c.source, c.id)).collect();
        for event in &frame.events {
            if matches!(event.phase, Phase::Down | Phase::Cancel) {
                self.tool_tap_release = None;
                self.held_tool_tap_release = None;
            }
            if event.phase == Phase::Down {
                self.tool_tap = (active.is_empty()
                    && self.tool_tap.is_none()
                    && matches!(event.source, Source::Pen | Source::Touch)
                    && event.on_canvas
                    && event.is_primary
                    && (event.source == Source::Touch || (event.button == Some(0) && event.buttons == 1)))
                    .then(|| event.clone());
                active.push((event.source, event.id));
            } else if let Some(start) = &self.tool_tap
                && start.id == event.id
                && (start.source == event.source || (start.source == Source::Pen && event.source == Source::Eraser))
            {
                let elapsed = event.sample.time - start.sample.time;
                if event.phase == Phase::Up
                    && event.source != Source::Eraser
                    && event.on_canvas
                    && (0.0..=0.4).contains(&elapsed)
                    && event.buttons == 0
                {
                    self.tool_tap_release = Some((start.sample.pos, event.sample.pos));
                }
                if !event.on_canvas
                    || event.source == Source::Eraser
                    || elapsed > 0.4
                    || event.buttons & !1 != 0
                    || matches!(event.phase, Phase::Up | Phase::Cancel | Phase::Leave)
                {
                    self.tool_tap = None;
                }
            }
            if event.phase == Phase::Cancel || (event.phase == Phase::Up && (event.buttons == 0 || event.source == Source::Touch)) {
                active.retain(|key| *key != (event.source, event.id));
            }
        }
        if frame.lost || frame.dropped != 0 {
            self.tool_tap = None;
            self.tool_tap_release = None;
            self.held_tool_tap_release = None;
        }
        let mut taps = PlatformTaps {
            stylus: stylus_touches(&self.contacts, self.pen_contact.map(|(id, _)| id), &mut self.eraser_contact, &frame, events),
            ..Default::default()
        };
        let mut pen_lift = None;
        let mut pen_seen = false;
        for e in &frame.events {
            self.pen_caps.note(e);
            self.observed_pen_caps.note(e);
            if e.is_pen() {
                self.pen_reading = Some(PenReading { source: e.source, phase: e.phase, buttons: e.buttons, sample: e.sample });
            }
            let pos = e.sample.pos;
            if e.phase != Phase::Leave {
                self.latest = Some((e.source, pos));
            }
            if let Some((id, held)) = &mut self.pen_contact
                && e.is_pen()
                && *id == e.id
            {
                *held |= e.buttons;
            }
            pen_seen |= e.source == Source::Pen && e.phase == Phase::Down && e.button == Some(0) && e.on_canvas;
            match e.phase {
                Phase::Down => {
                    if e.source == Source::Touch && e.on_canvas {
                        taps.finger_down = Some(pos);
                    }
                    if e.source == Source::Pen && e.button == Some(0) && e.on_canvas && self.pen_contact.is_none() {
                        self.pen_contact = Some((e.id, e.buttons));
                        taps.pen_press = Some(pos);
                    }
                    let first_press = !self.contacts.iter().any(|c| same(c, e));
                    if first_press && self.contacts.len() < MAX_CONTACTS {
                        self.contacts.push(Contact { source: e.source, id: e.id, start: pos, last: e.sample, on_canvas: e.on_canvas });
                    }
                }
                Phase::Move => {
                    if let Some(c) = self.contacts.iter_mut().find(|c| same(c, e)) {
                        c.last = e.sample;
                    }
                    // The tip lifted while a barrel button stays held: browsers report a change
                    // within a chord as a move.
                    if e.is_pen() && self.pen_contact.is_some_and(|(id, _)| id == e.id) && e.buttons & 1 == 0 {
                        let bare_tip = self.pen_contact.is_some_and(|(_, held)| held == 1);
                        self.pen_contact = None;
                        pen_lift = bare_tip.then_some(pos);
                    }
                }
                Phase::Up => {
                    if e.is_pen() && self.pen_contact.is_some_and(|(id, _)| id == e.id) && (e.button == Some(0) || e.buttons & 1 == 0) {
                        let bare_tip = self.pen_contact.is_some_and(|(_, held)| held == 1);
                        self.pen_contact = None;
                        pen_lift = bare_tip.then_some(pos);
                    }
                    // A mouse or pen lets go of one button of several: the contact stays while any is held.
                    if e.buttons == 0 || e.source == Source::Touch {
                        self.contacts.retain(|c| !same(c, e));
                    }
                }
                Phase::Cancel => {
                    if e.is_pen() && self.pen_contact.is_some_and(|(id, _)| id == e.id) {
                        self.pen_contact = None;
                        pen_lift = None;
                    }
                    self.contacts.retain(|c| !same(c, e));
                }
                Phase::Enter | Phase::Leave => {}
            }
        }
        // After the events, so a press heard before the loss can't bring its contact back.
        if frame.lost {
            self.contacts.clear();
            self.pen_contact = None;
            pen_lift = None;
            pen_seen = false;
            taps.pen_press = None;
            taps.lost = true;
        }
        taps.pen_release = pen_lift.and_then(|at| matched_release(at, events));
        taps.pen_down = self.pen_contact.is_some() || pen_seen;
        self.frame = frame;
        taps
    }
}

/// Keep a pen's mirrored touches with their contact even when the platform leaves the
/// touch source unnamed. A touch starts at the contact's position; an explicitly named
/// finger stays a finger. Include this frame's contact samples before its lift is applied,
/// since a quick contact's touchstart and pen lift can arrive in one frame.
fn stylus_touches(
    contacts: &[Contact],
    tip_contact: Option<i64>,
    eraser_contact: &mut Option<i64>,
    frame: &PointerFrame,
    events: &[Event],
) -> Vec<egui::TouchId> {
    let mut stylus: Vec<_> =
        frame.touch_sources.iter().filter(|(_, s)| matches!(s, Source::Pen | Source::Eraser)).take(MAX_TOUCH_SOURCES).map(|(id, _)| *id).collect();
    if frame.lost {
        *eraser_contact = None;
        return stylus;
    }
    for e in frame.events.iter().filter(|e| e.is_pen()) {
        if e.on_canvas && matches!(e.phase, Phase::Down | Phase::Move) && e.buttons & 32 != 0 {
            *eraser_contact = Some(e.id);
        } else if *eraser_contact == Some(e.id) && (e.buttons & 32 == 0 || e.phase == Phase::Cancel) {
            *eraser_contact = None;
        }
    }
    for (id, pos) in events
        .iter()
        .filter_map(|e| match e {
            Event::Touch { id, phase: egui::TouchPhase::Start, pos, .. } => Some((*id, *pos)),
            _ => None,
        })
        .take(MAX_TOUCH_SOURCES)
    {
        if stylus.len() >= MAX_TOUCH_SOURCES {
            break;
        }
        if stylus.contains(&id) || frame.touch_sources.iter().any(|(t, source)| *t == id && *source != Source::Unknown) {
            continue;
        }
        // Touch client coordinates are integers; pointer coordinates keep their fractions.
        // Allow that conversion on each axis, without using the pen click's wider drift.
        let at = |pen: Pos2| pen.is_finite() && pos.is_finite() && (pen.x - pos.x).abs() < 1.0 && (pen.y - pos.y).abs() < 1.0;
        let held = contacts.iter().any(|c| {
            matches!(c.source, Source::Pen | Source::Eraser)
                && (tip_contact == Some(c.id) || *eraser_contact == Some(c.id))
                && c.on_canvas
                && at(c.start)
        });
        let pressed =
            frame.events.iter().any(|e| e.is_pen() && e.on_canvas && e.phase == Phase::Down && e.buttons & (1 | 32) != 0 && at(e.sample.pos));
        if held || pressed {
            stylus.push(id);
        }
    }
    stylus
}

/// Whether a contact and an event are the same pointer: the same id from the same kind of device
/// (a pen's tip and its eraser button are one pen).
fn same(c: &Contact, e: &PointerEvent) -> bool {
    let kind = |s: Source| if matches!(s, Source::Eraser) { Source::Pen } else { s };
    c.id == e.id && kind(c.source) == kind(e.source)
}

/// The frame's last primary release near the pen's lift at `at`: that release is the pen's.
/// Safari reports an Apple Pencil's lift twice (`pointerup` and `touchend`), a few points
/// apart, and eframe makes a release of each.
fn matched_release(at: Pos2, events: &[Event]) -> Option<Pos2> {
    events.iter().rev().find_map(|event| match event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. } if crate::pencil::is_pen_release(Some(at), *pos) => {
            Some(*pos)
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Modifiers, pos2, vec2};

    const P: Pos2 = Pos2::new(10.0, 20.0);

    fn release(pos: Pos2) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }
    }

    fn pen(id: i64, phase: Phase, pos: Pos2, buttons: u16, on_canvas: bool) -> PointerEvent {
        let button = matches!(phase, Phase::Down | Phase::Up).then_some(0);
        PointerEvent { buttons, button, on_canvas, ..PointerEvent::new(Source::Pen, id, phase, pos, 0.0) }
    }

    fn frame(events: Vec<PointerEvent>) -> PointerFrame {
        let mut f = PointerFrame::default();
        for e in events {
            f.push(e);
        }
        f
    }

    #[test]
    fn tool_taps_require_one_short_still_pen_or_finger_contact() {
        for source in [Source::Pen, Source::Touch, Source::Mouse, Source::Eraser, Source::Unknown] {
            for (duration, could_click, second, lost) in
                [(0.1, true, false, false), (0.6, true, false, false), (0.1, false, false, false), (0.1, true, true, false), (0.1, true, false, true)]
            {
                let mut pointers = Pointers::default();
                let at = egui::pos2(100.0, 100.0);
                let event = |id, phase, pos, time| {
                    let mut e = PointerEvent::new(source, id, phase, pos, time);
                    e.button = Some(0);
                    e.buttons = if phase == Phase::Up { 0 } else { 1 };
                    e
                };
                let mut start = PointerFrame::default();
                start.push(event(1, Phase::Down, at, 1.0));
                if second {
                    start.push(event(2, Phase::Down, at, 1.0));
                }
                pointers.begin_frame(start, &[]);
                let mut movement = PointerFrame::default();
                movement.push(event(1, Phase::Move, at, 1.01));
                pointers.begin_frame(movement, &[]);
                let mut end = PointerFrame { lost, ..Default::default() };
                end.push(event(1, Phase::Up, at, 1.0 + duration));
                pointers.begin_frame(end, &[]);
                assert_eq!(
                    pointers.tool_tap(could_click).is_some_and(|(_, pos)| pos == at),
                    matches!(source, Source::Pen | Source::Touch) && duration < 0.4 && could_click && !second && !lost
                );
                pointers.begin_frame(PointerFrame::default(), &[]);
                assert!(pointers.tool_tap(true).is_none(), "a release lasts one frame");
            }
        }
    }

    #[test]
    fn a_new_contact_discards_a_held_tool_tap() {
        for source in [None, Some(Source::Pen), Some(Source::Touch), Some(Source::Mouse)] {
            let mut pointers = Pointers::default();
            pointers.begin_frame(frame(vec![pen(1, Phase::Down, P, 1, true), pen(1, Phase::Up, P, 0, true)]), &[]);
            pointers.hold_tool_tap(true);
            assert!(pointers.has_held_tool_tap());
            let next = source.map(|source| PointerEvent { source, ..pen(2, Phase::Down, P, 1, true) });
            pointers.begin_frame(frame(next.into_iter().collect()), &[]);
            pointers.hold_tool_tap(false);
            assert_eq!(pointers.tool_tap(true).is_some(), source.is_none(), "a new contact discards a held tool tap");
        }
    }

    #[test]
    fn eraser_events_cancel_a_pen_tool_tap() {
        for (phase, buttons) in [(Phase::Move, 1), (Phase::Move, 32), (Phase::Up, 0)] {
            let mut pointers = Pointers::default();
            pointers.begin_frame(frame(vec![pen(1, Phase::Down, P, 1, true)]), &[]);
            let eraser = PointerEvent { source: Source::Eraser, button: Some(5), ..pen(1, phase, P, buttons, true) };
            pointers.begin_frame(frame(vec![eraser]), &[]);
            assert!(pointers.tool_tap(true).is_none(), "an eraser contact cancels a pen tool tap");
            pointers.begin_frame(frame(vec![pen(1, Phase::Up, P, 0, true)]), &[]);
            assert!(pointers.tool_tap(true).is_none(), "an eraser contact cancels a pen tool tap");
        }
    }

    #[test]
    fn another_button_keeps_a_contact_active_during_a_pen_tap() {
        for (phase, remaining, allowed) in [(Phase::Up, 2, false), (Phase::Up, 0, true), (Phase::Cancel, 2, true)] {
            let mut pointers = Pointers::default();
            pointers.begin_frame(frame(vec![PointerEvent { source: Source::Mouse, ..pen(9, Phase::Down, P, 3, true) }]), &[]);
            let mouse = PointerEvent { source: Source::Mouse, ..pen(9, phase, P, remaining, true) };
            pointers.begin_frame(frame(vec![mouse, pen(1, Phase::Down, P, 1, true), pen(1, Phase::Up, P, 0, true)]), &[]);
            assert_eq!(pointers.tool_tap(true).is_some(), allowed, "a held mouse button prevents a pen tool tap");
        }
    }

    #[test]
    fn tool_taps_ignore_another_pointers_hover() {
        for source in [Source::Pen, Source::Touch] {
            for hover in [Source::Mouse, Source::Pen, Source::Touch] {
                let mut pointers = Pointers::default();
                let mut down = pen(1, Phase::Down, P, 1, true);
                down.source = source;
                pointers.begin_frame(frame(vec![down]), &[]);
                pointers.begin_frame(frame(vec![PointerEvent::new(hover, 2, Phase::Move, P, 0.0)]), &[]);
                let mut up = pen(1, Phase::Up, P, 0, true);
                up.source = source;
                pointers.begin_frame(frame(vec![up]), &[]);
                assert_eq!(pointers.tool_tap(true), Some((P, P)), "{source:?} with {hover:?} hovering");
            }
        }
    }

    #[test]
    fn tool_taps_reject_cancels_chords_failed_clicks_and_dropped_events() {
        for cause in 0..6 {
            let mut pointers = Pointers::default();
            pointers.begin_frame(frame(vec![pen(1, Phase::Down, P, 1, true)]), &[]);
            let mut event = pen(1, Phase::Move, P, 1, true);
            match cause {
                0 => event.phase = Phase::Cancel,
                1 => event.buttons = 3,
                3 => event.on_canvas = false,
                _ => {}
            }
            let mut movement = frame(vec![event]);
            movement.dropped = u32::from(cause == 4);
            pointers.begin_frame(movement, &[]);
            let mut lift = frame(vec![pen(1, Phase::Up, P, 0, true)]);
            lift.dropped = u32::from(cause == 5);
            pointers.begin_frame(lift, &[]);
            assert!(pointers.tool_tap(cause != 2).is_none(), "cause {cause}");
        }
    }

    #[test]
    fn eraser_barrel_hover_does_not_claim_a_finger_touch() {
        for barrel in [2, 4] {
            let mut pointers = Pointers::default();
            let touch =
                |id| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase: egui::TouchPhase::Start, pos: P, force: None };
            let eraser = |phase, buttons| PointerEvent {
                button: (phase == Phase::Down).then_some(5),
                buttons,
                ..PointerEvent::new(Source::Eraser, 1, phase, P, 0.0)
            };
            let down = pointers.begin_frame(frame(vec![eraser(Phase::Down, 32)]), &[touch(7)]);
            assert!(down.stylus.contains(&egui::TouchId(7)), "an eraser in contact owns its touch");
            let held = pointers.begin_frame(PointerFrame::default(), &[touch(8)]);
            assert!(held.stylus.contains(&egui::TouchId(8)), "contact can precede its touch's frame");
            let lifted = pointers.begin_frame(frame(vec![eraser(Phase::Move, barrel)]), &[touch(9)]);
            assert!(lifted.stylus.is_empty(), "a finger can start in the same frame as the eraser lifts");
            assert_eq!(pointers.contacts().len(), 1, "the barrel retains the contact");
            assert_eq!(pointers.contacts()[0].source, Source::Eraser);
            let hover = pointers.begin_frame(PointerFrame::default(), &[touch(10)]);
            assert!(hover.stylus.is_empty(), "a lifted eraser with barrel {barrel} held does not own a finger's touch");
            pointers.begin_frame(frame(vec![pen(1, Phase::Down, P, 1, true)]), &[]);
            let tip = pointers.begin_frame(PointerFrame::default(), &[touch(11)]);
            assert!(tip.stylus.contains(&egui::TouchId(11)), "the tip can press while the contact still retains its eraser source");
        }
    }

    fn touch_start(id: u64, pos: Pos2) -> Event {
        Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase: egui::TouchPhase::Start, pos, force: None }
    }

    #[test]
    fn stylus_touch_matches_the_landing_point_after_the_pen_moves() {
        for together in [false, true] {
            let mut pointers = Pointers::default();
            pointers.begin_frame(frame(vec![pen(1, Phase::Down, P, 1, true)]), &[]);
            let start = touch_start(7, P + vec2(0.25, 0.0));
            let touches = if together { vec![start.clone()] } else { Vec::new() };
            let moved = pointers.begin_frame(frame(vec![pen(1, Phase::Move, P + vec2(40.0, 0.0), 1, true)]), &touches);
            let taps = if together { moved } else { pointers.begin_frame(PointerFrame::default(), &[start]) };
            assert!(taps.stylus.contains(&egui::TouchId(7)), "same frame {together}: a mirror starts where the pen landed");
        }
    }

    #[test]
    fn unnamed_pen_mirrors_match_before_recovery_with_integer_touch_coordinates() {
        for held in [false, true] {
            for offset in [vec2(0.0, 0.0), vec2(0.9, 0.8), vec2(-0.9, -0.8)] {
                let mut pointers = Pointers::default();
                let down = frame(vec![pen(1, Phase::Down, P + offset, 1, true)]);
                let input = if held {
                    pointers.begin_frame(down, &[]);
                    PointerFrame::default()
                } else {
                    down
                };
                let events = vec![touch_start(7, P)];
                let before = pointers.pen_touch_ids(&input, &events);
                assert_eq!(before, vec![egui::TouchId(7)], "held {held}, offset {offset:?}");
                assert_eq!(pointers.pen_touch_ids(&input, &events), before, "inspection does not consume the contact");
                let ctx = egui::Context::default();
                let press = Event::PointerButton { pos: P, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
                ctx.begin_pass(egui::RawInput { events: vec![press.clone()], ..Default::default() });
                ctx.end_pass().textures_delta.clear();
                let mirrored = vec![press, events[0].clone()];
                let mut raw = egui::RawInput { events: mirrored.clone(), ..Default::default() };
                crate::window_chrome::release_stale_input_with_tracked_buttons_and_pen_touches(&ctx, &mut raw, &before);
                assert_eq!(raw.events, mirrored, "a pen mirror must not insert an offscreen release");
                assert_eq!(pointers.begin_frame(input, &events).stylus, before, "recovery and source filtering agree");
            }
        }
        let mut named_finger = frame(vec![pen(1, Phase::Down, P, 1, true)]);
        named_finger.note_touch_source(egui::TouchId(7), Source::Touch);
        assert!(Pointers::default().pen_touch_ids(&named_finger, &[touch_start(7, P)]).is_empty());
    }

    #[test]
    fn stylus_touch_does_not_claim_a_finger_at_the_moving_tip() {
        for together in [false, true] {
            let mut pointers = Pointers::default();
            pointers.begin_frame(frame(vec![pen(1, Phase::Down, P, 1, true)]), &[]);
            let at = P + vec2(40.0, 0.0);
            let start = touch_start(7, at);
            let touches = if together { vec![start.clone()] } else { Vec::new() };
            let moved = pointers.begin_frame(frame(vec![pen(1, Phase::Move, at, 1, true)]), &touches);
            let taps = if together { moved } else { pointers.begin_frame(PointerFrame::default(), &[start]) };
            assert!(taps.stylus.is_empty(), "same frame {together}: the moving tip is not the touch's landing point");
        }
    }

    #[test]
    fn stylus_touch_keeps_a_named_finger_at_the_pen_position() {
        let mut input = frame(vec![pen(1, Phase::Down, P, 1, true)]);
        input.note_touch_source(egui::TouchId(7), Source::Touch);
        let taps = Pointers::default().begin_frame(input, &[touch_start(7, P)]);
        assert!(taps.stylus.is_empty(), "an explicit finger source wins over matching positions");
    }

    #[test]
    fn stylus_touch_keeps_a_finger_near_the_landing_point() {
        for held in [false, true] {
            let mut pointers = Pointers::default();
            let down = frame(vec![pen(1, Phase::Down, P, 1, true)]);
            let input = if held {
                pointers.begin_frame(down, &[]);
                PointerFrame::default()
            } else {
                down
            };
            let taps = pointers.begin_frame(input, &[touch_start(7, P + vec2(2.0, 0.0))]);
            assert!(taps.stylus.is_empty(), "held {held}: a nearby finger is not the pen's mirror");
        }
    }

    /// Positions that are not numbers drop the event; every other number is clamped to its range
    /// and coalesced and predicted samples are capped.
    #[test]
    fn hostile_values_are_dropped_or_clamped() {
        let mut f = PointerFrame::default();
        assert!(!f.push(PointerEvent::new(Source::Pen, 1, Phase::Move, pos2(f32::NAN, 0.0), 0.0)));
        assert!(!f.push(PointerEvent::new(Source::Pen, 1, Phase::Move, pos2(1.0e9, 0.0), 0.0)));
        let wild = Sample {
            pos: P,
            time: f64::NAN,
            pressure: Some(7.0),
            tangential_pressure: Some(f32::NEG_INFINITY),
            tilt: Tilt { x: Some(400.0), y: Some(-400.0), altitude: Some(-1.0), azimuth: Some(-1.0) },
            twist: Some(725.0),
            contact: Some(vec2(-3.0, 1.0e9)),
        };
        let mut e = PointerEvent::new(Source::Pen, 1, Phase::Move, P, 0.0);
        e.sample = wild;
        e.button = Some(200);
        e.coalesced = vec![wild; 500];
        e.coalesced.push(Sample { pos: pos2(f32::INFINITY, 0.0), ..wild });
        e.predicted = vec![wild; 500];
        assert!(f.push(e));
        let kept = &f.events[0];
        let s = kept.sample;
        assert_eq!(s.time, 0.0);
        assert_eq!(s.pressure, Some(1.0));
        assert_eq!(s.tangential_pressure, None);
        assert_eq!((s.tilt.x, s.tilt.y, s.tilt.altitude), (Some(90.0), Some(-90.0), Some(0.0)));
        assert!(s.tilt.azimuth.is_some_and(|a| (0.0..std::f32::consts::TAU).contains(&a)));
        assert_eq!(s.twist, Some(5.0));
        assert_eq!(s.contact, Some(vec2(0.0, MAX_CONTACT)));
        assert_eq!(kept.button, None);
        assert_eq!(kept.coalesced.len(), MAX_SAMPLES);
        assert_eq!(kept.predicted.len(), MAX_PREDICTED);
        assert_eq!(f.dropped, 2);
        assert!(!f.push(PointerEvent::new(Source::Pen, 1, Phase::Up, pos2(1.0e9, 0.0), 0.0)));
        assert!(f.lost, "a sanitized-away lift must not leave the contact down");
    }

    #[test]
    fn native_pencil_replaces_the_first_fingers_mouse_mirror_and_cancels_without_clicking() {
        let ctx = egui::Context::default();
        let mut pointers = Pointers::default();
        pointers.begin_frame(frame(vec![PointerEvent::new(Source::Touch, 1, Phase::Down, P, 0.0)]), &[]);
        let pen_at = P + vec2(80.0, 0.0);
        let mut down = frame(vec![pen(2, Phase::Down, pen_at, 1, true)]);
        down.native_touch_pointer = true;
        let touch =
            Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(2), phase: egui::TouchPhase::Start, pos: pen_at, force: Some(0.5) };
        // The finger was first, so egui-winit supplied no mouse press for this Pencil at all.
        let mut raw = egui::RawInput {
            events: vec![Event::ModifiersChanged(egui::Modifiers::SHIFT), touch.clone(), Event::ModifiersChanged(egui::Modifiers::NONE)],
            ..Default::default()
        };
        pointers.native_pen_pointer(&ctx, &mut raw, &down);
        assert!(
            raw.events.iter().any(|e| matches!(e, Event::PointerButton { pos, pressed: true, modifiers, .. } if *pos == pen_at && modifiers.shift))
        );
        assert!(raw.events.contains(&touch), "the shared filter still receives the typed touch");
        pointers.begin_frame(down, &raw.events);
        ctx.run_ui(raw, |_| {}).drop_without_applying_deltas();
        assert!(ctx.input(|input| input.pointer.primary_down()));

        let mut finger = frame(vec![PointerEvent::new(Source::Touch, 1, Phase::Move, P + vec2(20.0, 0.0), 0.1)]);
        finger.native_touch_pointer = true;
        let mut raw = egui::RawInput { events: vec![Event::PointerMoved(P + vec2(20.0, 0.0))], ..Default::default() };
        pointers.native_pen_pointer(&ctx, &mut raw, &finger);
        assert!(raw.events.is_empty(), "the first finger cannot move the held Pencil's widget pointer");
        pointers.begin_frame(finger, &[]);

        let mut cancel = frame(vec![pen(2, Phase::Cancel, pen_at, 0, true)]);
        cancel.native_touch_pointer = true;
        let mut raw = egui::RawInput { events: vec![Event::PointerGone], ..Default::default() };
        pointers.native_pen_pointer(&ctx, &mut raw, &cancel);
        pointers.begin_frame(cancel, &raw.events);
        ctx.run_ui(raw, |_| {}).drop_without_applying_deltas();
        assert!(!pointers.pen_down());
        assert!(!ctx.input(|input| input.pointer.primary_down() || input.pointer.any_click()));
    }

    #[test]
    fn native_finger_lifts_correct_only_their_own_pointer_release() {
        let ctx = egui::Context::default();
        let pointers = Pointers::default();
        for native in [false, true] {
            let mut input = PointerFrame { native_touch_pointer: native, ..Default::default() };
            let mut raw = egui::RawInput::default();
            let release = Event::PointerButton { pos: P, button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::SHIFT };
            // A secondary finger lifts before the id is reused by a primary finger. The last
            // pair is a real mouse release following a touch, with no native PointerGone.
            for (primary, at, gone) in [
                (false, P + vec2(10.0, 0.0), true),
                (true, P + vec2(20.0, 0.0), true),
                (true, pos2(f32::NAN, 0.0), true),
                (true, P + vec2(30.0, 0.0), false),
            ] {
                let mut lift = PointerEvent::new(Source::Touch, 7, Phase::Up, P, 0.0);
                lift.is_primary = primary;
                input.push(lift);
                raw.events.push(Event::Touch {
                    device_id: egui::TouchDeviceId(1),
                    id: egui::TouchId(7),
                    phase: egui::TouchPhase::End,
                    pos: at,
                    force: None,
                });
                raw.events.push(release.clone());
                if gone {
                    raw.events.push(Event::PointerGone);
                }
            }
            assert!(!pointers.native_pen_pointer(&ctx, &mut raw, &input));
            let releases: Vec<_> = raw.events.iter().filter(|event| matches!(event, Event::PointerButton { .. })).cloned().collect();
            let corrected =
                Event::PointerButton { pos: P + vec2(20.0, 0.0), button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::SHIFT };
            assert_eq!(releases, vec![release.clone(), if native { corrected } else { release.clone() }, release.clone(), release]);
        }
    }

    /// Two real buttons behind the native adapter. The mirror retains its own cursor and
    /// first contact, as egui-winit does, independently of the app's filtered pointer.
    #[derive(Default)]
    struct NativeWidgetInput {
        ctx: egui::Context,
        pointers: Pointers,
        mirror_contact: Option<i64>,
        cursor: Option<Pos2>,
        time: f64,
        clicks: [usize; 2],
    }

    impl NativeWidgetInput {
        fn new() -> Self {
            let mut input = Self::default();
            input.frame(Vec::new());
            input.frame(Vec::new());
            input
        }

        fn button(index: usize) -> egui::Rect {
            egui::Rect::from_min_size(pos2(10.0 + index as f32 * 120.0, 10.0), vec2(100.0, 60.0))
        }

        fn frame(&mut self, events: Vec<PointerEvent>) {
            self.time += 0.02;
            let mut input = PointerFrame { native_touch_pointer: true, ..Default::default() };
            let mut raw = egui::RawInput { time: Some(self.time), ..Default::default() };
            for event in events {
                let phase = match event.phase {
                    Phase::Down => egui::TouchPhase::Start,
                    Phase::Move => egui::TouchPhase::Move,
                    Phase::Up => egui::TouchPhase::End,
                    Phase::Cancel => egui::TouchPhase::Cancel,
                    _ => panic!("the native widget fixture takes contact events"),
                };
                let id = egui::TouchId(u64::from_ne_bytes(event.id.to_ne_bytes()));
                let pos = event.sample.pos;
                input.note_touch_source(id, event.source);
                raw.events.push(Event::Touch { device_id: egui::TouchDeviceId(1), id, phase, pos, force: None });
                if self.mirror_contact.is_none_or(|contact| contact == event.id) {
                    match event.phase {
                        Phase::Down | Phase::Move => {
                            self.cursor = Some(pos);
                            raw.events.push(Event::PointerMoved(pos));
                            if event.phase == Phase::Down {
                                self.mirror_contact = Some(event.id);
                                raw.events.push(Event::PointerButton {
                                    pos,
                                    button: PointerButton::Primary,
                                    pressed: true,
                                    modifiers: Modifiers::NONE,
                                });
                            }
                        }
                        Phase::Up | Phase::Cancel => {
                            self.mirror_contact = None;
                            if event.phase == Phase::Up
                                && let Some(at) = self.cursor
                            {
                                raw.events.push(release(at));
                            }
                            self.cursor = None;
                            raw.events.push(Event::PointerGone);
                        }
                        _ => {}
                    }
                }
                input.push(event);
            }
            self.pointers.native_pen_pointer(&self.ctx, &mut raw, &input);
            self.pointers.begin_frame(input, &raw.events);
            let mut out = self.ctx.run_ui(raw, |ui| {
                for (index, label) in ["A", "B"].into_iter().enumerate() {
                    if ui.put(Self::button(index), egui::Button::new(label)).clicked() {
                        self.clicks[index] += 1;
                    }
                }
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn native_pencil_takes_widget_capture_from_a_held_finger() {
        let mut input = NativeWidgetInput::new();
        let a = NativeWidgetInput::button(0).center();
        let b = NativeWidgetInput::button(1).center();
        input.frame(vec![PointerEvent::new(Source::Touch, 1, Phase::Down, a, 0.0)]);
        input.frame(vec![pen(2, Phase::Down, b, 1, true)]);
        input.frame(vec![pen(2, Phase::Up, b, 0, true)]);
        input.frame(vec![PointerEvent::new(Source::Touch, 1, Phase::Up, a, 0.0)]);
        assert_eq!(input.clicks, [0, 1], "the Pencil clicks B, without releasing the finger's old button A");
    }

    #[test]
    fn native_pencil_cancel_then_press_in_one_frame_changes_widget_capture() {
        let mut input = NativeWidgetInput::new();
        let a = NativeWidgetInput::button(0).center();
        let b = NativeWidgetInput::button(1).center();
        input.frame(vec![pen(1, Phase::Down, a, 1, true)]);
        input.frame(vec![pen(1, Phase::Cancel, a, 0, true), pen(2, Phase::Down, b, 1, true)]);
        input.frame(vec![pen(2, Phase::Up, b, 0, true)]);
        assert_eq!(input.clicks, [0, 1], "cancellation cannot transfer A's click capture to the new Pencil contact");
    }

    #[test]
    fn native_pencil_lift_then_finger_press_in_one_frame_keeps_both_widget_clicks() {
        let mut input = NativeWidgetInput::new();
        let a = NativeWidgetInput::button(0).center();
        let b = NativeWidgetInput::button(1).center();
        input.frame(vec![pen(1, Phase::Down, a, 1, true)]);
        input.frame(vec![pen(1, Phase::Up, a, 0, true), PointerEvent::new(Source::Touch, 2, Phase::Down, b, 0.0)]);
        input.frame(vec![PointerEvent::new(Source::Touch, 2, Phase::Up, b, 0.0)]);
        assert_eq!(input.clicks, [1, 1], "a finger landing after the Pencil lifts starts its own widget click");
    }

    #[test]
    fn native_finger_landing_before_pencil_lift_does_not_click_a_widget() {
        let mut input = NativeWidgetInput::new();
        let a = NativeWidgetInput::button(0).center();
        let b = NativeWidgetInput::button(1).center();
        input.frame(vec![pen(1, Phase::Down, a, 1, true)]);
        input.frame(vec![PointerEvent::new(Source::Touch, 2, Phase::Down, b, 0.0), pen(1, Phase::Up, a, 0, true)]);
        input.frame(vec![PointerEvent::new(Source::Touch, 2, Phase::Up, b, 0.0)]);
        assert_eq!(input.clicks, [1, 0], "a finger landing during the Pencil contact is a palm, not the next widget press");
    }

    #[test]
    fn native_pencil_hover_does_not_take_a_fingers_widget_capture() {
        let mut input = NativeWidgetInput::new();
        let a = NativeWidgetInput::button(0).center();
        let b = NativeWidgetInput::button(1).center();
        input.frame(vec![PointerEvent::new(Source::Touch, 1, Phase::Down, a, 0.0)]);
        input.frame(vec![pen(2, Phase::Move, b, 0, true), PointerEvent::new(Source::Touch, 1, Phase::Up, a, 0.0)]);
        assert_eq!(input.clicks, [1, 0], "only a Pencil contact can replace the finger's widget pointer");
    }

    #[test]
    fn native_other_contact_cancellation_does_not_abort_a_pencil_widget_press() {
        for source in [Source::Touch, Source::Pen] {
            let mut input = NativeWidgetInput::new();
            let a = NativeWidgetInput::button(0).center();
            let b = NativeWidgetInput::button(1).center();
            input.frame(vec![pen(1, Phase::Down, a, 1, true)]);
            input.frame(vec![PointerEvent::new(source, 2, Phase::Cancel, b, 0.0)]);
            assert!(input.ctx.input(|input| input.pointer.primary_down()), "the {source:?} cancellation did not own the Pencil press");
            input.frame(vec![pen(1, Phase::Up, a, 0, true)]);
            assert_eq!(input.clicks, [1, 0]);
        }
    }

    #[test]
    fn native_widget_taps_can_start_and_end_in_one_frame_without_hover() {
        for source in [Source::Touch, Source::Pen] {
            let mut input = NativeWidgetInput::new();
            let b = NativeWidgetInput::button(1).center();
            let contact = |phase, buttons| PointerEvent { source, ..pen(1, phase, b, buttons, true) };
            input.frame(vec![contact(Phase::Down, 1), contact(Phase::Up, 0)]);
            assert_eq!(input.clicks, [0, 1], "a fast {source:?} tap does not need a preceding hover frame");
            assert!(!input.ctx.input(|input| input.pointer.primary_down()));
        }
    }

    #[test]
    fn native_finger_cancel_is_reported_even_before_egui_receives_its_deferred_press() {
        let ctx = egui::Context::default();
        let mut pointers = Pointers::default();
        let contact = |phase| PointerEvent::new(Source::Touch, 1, phase, P, 0.0);
        pointers.begin_frame(frame(vec![contact(Phase::Down)]), &[]);
        let mut cancelled = frame(vec![contact(Phase::Cancel)]);
        cancelled.native_touch_pointer = true;
        let mut raw = egui::RawInput { events: vec![Event::PointerGone], ..Default::default() };
        assert!(pointers.native_pen_pointer(&ctx, &mut raw, &cancelled), "the app must discard a queued press after native cancellation");
        assert!(raw.events.is_empty());
    }

    /// A flood of moves fills the frame; a contact's start and end still get in, and the frame
    /// never grows past its caps.
    #[test]
    fn a_flood_keeps_state_changes_within_the_caps() {
        let mut f = PointerFrame::default();
        for _ in 0..(MAX_EVENTS * 3) {
            f.push(PointerEvent::new(Source::Touch, 1, Phase::Move, P, 0.0));
        }
        assert_eq!(f.events.len(), MAX_EVENTS);
        assert!(f.push(PointerEvent::new(Source::Touch, 2, Phase::Down, P, 0.0)));
        assert!(f.push(PointerEvent::new(Source::Touch, 2, Phase::Up, P, 0.0)));
        for _ in 0..(MAX_STATE_EVENTS * 3) {
            f.push(PointerEvent::new(Source::Touch, 3, Phase::Down, P, 0.0));
        }
        assert_eq!(f.events.len(), MAX_EVENTS + MAX_STATE_EVENTS);
        assert!(!f.lost);
        f.push(PointerEvent::new(Source::Touch, 3, Phase::Up, P, 0.0));
        assert!(f.lost, "an end that doesn't fit lets every contact go, so none stays down");
        for i in 0..100 {
            f.note_touch_source(egui::TouchId(i), Source::Pen);
        }
        assert_eq!(f.touch_sources.len(), MAX_TOUCH_SOURCES);
        let mut pointers = Pointers::default();
        for i in 0..(MAX_CONTACTS as i64 * 4) {
            let mut many = PointerFrame::default();
            many.push(PointerEvent::new(Source::Touch, i, Phase::Down, P, 0.0));
            pointers.begin_frame(many, &[]);
        }
        assert_eq!(pointers.contacts().len(), MAX_CONTACTS);
    }

    /// The pen's press and lift on the canvas become Pencil mode's taps; its lift is matched to
    /// eframe's release, the last one when Safari reports two a few points apart.
    #[test]
    fn a_pen_tap_is_reported_from_the_stream() {
        let mut p = Pointers::default();
        let taps = p.begin_frame(frame(vec![pen(7, Phase::Down, P, 1, true)]), &[]);
        assert_eq!(taps.pen_press, Some(P));
        assert!(taps.pen_down && p.pen_down());
        let taps = p.begin_frame(frame(vec![pen(7, Phase::Move, P + vec2(1.0, 0.0), 1, true)]), &[]);
        assert!(taps.pen_down && taps.pen_press.is_none());
        let (up, end) = (pos2(197.0, 272.0), pos2(199.5, 274.0));
        let taps = p.begin_frame(frame(vec![pen(7, Phase::Up, up, 0, true)]), &[release(up + vec2(40.0, 0.0))]);
        assert_eq!(taps.pen_release, None, "a release far from the lift is not the pen's");
        p.begin_frame(frame(vec![pen(8, Phase::Down, up, 1, true)]), &[]);
        let taps = p.begin_frame(frame(vec![pen(8, Phase::Up, up, 0, true)]), &[release(up), Event::PointerGone, release(end)]);
        assert_eq!(taps.pen_release, Some(end));
        assert!(!taps.pen_down && !p.pen_down());
    }

    /// A pen press off the canvas, a cancelled contact, a lost window and another pen's lift are
    /// never a pen tap.
    #[test]
    fn cancelled_or_foreign_pen_lifts_are_not_taps() {
        let mut p = Pointers::default();
        let taps = p.begin_frame(frame(vec![pen(7, Phase::Down, P, 1, false), pen(7, Phase::Up, P, 0, false)]), &[release(P)]);
        assert_eq!((taps.pen_press, taps.pen_release), (None, None));
        p.begin_frame(frame(vec![pen(7, Phase::Down, P, 1, true)]), &[]);
        let taps = p.begin_frame(frame(vec![pen(8, Phase::Up, P, 0, true)]), &[release(P)]);
        assert_eq!(taps.pen_release, None);
        let taps = p.begin_frame(frame(vec![PointerEvent::new(Source::Touch, 7, Phase::Cancel, P, 0.0)]), &[]);
        assert!(taps.pen_down, "a touch id belongs to a different source");
        let taps = p.begin_frame(frame(vec![pen(7, Phase::Cancel, P, 0, true)]), &[release(P)]);
        assert_eq!(taps.pen_release, None);
        assert!(!p.pen_down());
        p.begin_frame(frame(vec![pen(7, Phase::Down, P, 1, true)]), &[]);
        let taps = p.begin_frame(PointerFrame { lost: true, ..Default::default() }, &[release(P)]);
        assert!(!taps.pen_down && taps.pen_release.is_none() && taps.lost);
        // A press heard just before the window lost the focus, in the same frame, is lost too.
        let mut f = frame(vec![pen(7, Phase::Down, P, 1, true)]);
        f.lost = true;
        let taps = p.begin_frame(f, &[]);
        assert!(!taps.pen_down && !p.pen_down() && p.contacts().is_empty());
    }

    /// Tip down, barrel button pressed, tip lifted, barrel let go: the browser reports the two
    /// changes in the chord as moves. The tip's lift still ends the pen's contact.
    #[test]
    fn a_tip_lifted_within_a_chord_ends_the_contact() {
        let mut p = Pointers::default();
        p.begin_frame(frame(vec![pen(7, Phase::Down, P, 1, true)]), &[]);
        let chord = PointerEvent { buttons: 3, ..PointerEvent::new(Source::Pen, 7, Phase::Move, P, 0.0) };
        p.begin_frame(frame(vec![chord]), &[]);
        assert!(p.pen_down());
        let lifted = PointerEvent { buttons: 2, ..PointerEvent::new(Source::Pen, 7, Phase::Move, P, 0.0) };
        let taps = p.begin_frame(frame(vec![lifted]), &[release(P)]);
        assert!(!taps.pen_down && taps.pen_release.is_none());
        let up = PointerEvent { buttons: 0, button: Some(2), ..PointerEvent::new(Source::Pen, 7, Phase::Up, P, 0.0) };
        p.begin_frame(frame(vec![up]), &[]);
        assert!(!p.pen_down() && p.contacts().is_empty());
    }

    #[test]
    fn a_chord_released_together_is_not_a_tip_tap() {
        for (held, release_barrel_first) in [(3, false), (5, false), (33, false), (3, true)] {
            let mut p = Pointers::default();
            p.begin_frame(frame(vec![pen(7, Phase::Down, P, 1, true)]), &[]);
            p.begin_frame(frame(vec![pen(7, Phase::Move, P, held, true)]), &[]);
            if release_barrel_first {
                p.begin_frame(frame(vec![pen(7, Phase::Move, P, 1, true)]), &[]);
            }
            let taps = p.begin_frame(frame(vec![pen(7, Phase::Up, P, 0, true)]), &[release(P)]);
            assert_eq!(taps.pen_release, None);
            assert!(!p.pen_down());
        }
    }

    #[test]
    fn a_second_pen_does_not_replace_the_first_contact() {
        for same_frame in [false, true] {
            for first_lifts_first in [false, true] {
                let mut p = Pointers::default();
                let at = |id| if id == 7 { P } else { P + vec2(50.0, 0.0) };
                p.begin_frame(frame(vec![pen(7, Phase::Down, P, 1, true)]), &[]);
                let taps = p.begin_frame(frame(vec![pen(8, Phase::Down, at(8), 1, true)]), &[]);
                assert_eq!(taps.pen_press, None);
                let ids = if first_lifts_first { [7, 8] } else { [8, 7] };
                if same_frame {
                    let lifts = ids.iter().map(|&id| pen(id, Phase::Up, at(id), 0, true)).collect();
                    let releases: Vec<_> = ids.iter().map(|&id| release(at(id))).collect();
                    let taps = p.begin_frame(frame(lifts), &releases);
                    assert_eq!(taps.pen_release, Some(P));
                } else {
                    for id in ids {
                        let taps = p.begin_frame(frame(vec![pen(id, Phase::Up, at(id), 0, true)]), &[release(at(id))]);
                        assert_eq!(taps.pen_release, (id == 7).then_some(P));
                    }
                }
                assert!(!p.pen_down());
            }
        }
    }

    #[test]
    fn an_ignored_pen_needs_a_fresh_press_after_cancellation_or_loss() {
        for lost in [false, true] {
            let mut p = Pointers::default();
            p.begin_frame(frame(vec![pen(7, Phase::Down, P, 1, true), pen(8, Phase::Down, P, 1, true)]), &[]);
            let end = if lost { PointerFrame { lost: true, ..Default::default() } } else { frame(vec![pen(7, Phase::Cancel, P, 0, true)]) };
            let taps = p.begin_frame(end, &[release(P)]);
            assert_eq!(taps.pen_release, None);
            assert!(!taps.pen_down);
            let taps = p.begin_frame(frame(vec![pen(8, Phase::Move, P, 1, true)]), &[]);
            assert_eq!((taps.pen_press, taps.pen_release), (None, None));
            assert!(!taps.pen_down);
            let taps = p.begin_frame(frame(vec![pen(8, Phase::Up, P, 0, true)]), &[release(P)]);
            assert_eq!((taps.pen_press, taps.pen_release), (None, None));
            let taps = p.begin_frame(frame(vec![pen(8, Phase::Down, P, 1, true)]), &[]);
            assert_eq!(taps.pen_press, Some(P));
            assert!(taps.pen_down);
            let taps = p.begin_frame(frame(vec![pen(8, Phase::Up, P, 0, true)]), &[release(P)]);
            assert_eq!(taps.pen_release, Some(P));
        }
    }

    /// A finger down on the canvas is reported once; stylus touches the platform named come
    /// through as such.
    #[test]
    fn fingers_and_stylus_touches_are_reported() {
        let mut p = Pointers::default();
        let finger = PointerEvent::new(Source::Touch, 3, Phase::Down, P, 0.0);
        let mut f = frame(vec![finger.clone()]);
        f.note_touch_source(egui::TouchId(9), Source::Pen);
        f.note_touch_source(egui::TouchId(10), Source::Touch);
        let taps = p.begin_frame(f, &[]);
        assert_eq!(taps.finger_down, Some(P));
        assert_eq!(taps.stylus, vec![egui::TouchId(9)]);
        assert_eq!(p.begin_frame(PointerFrame::default(), &[]).finger_down, None);
        let off = PointerEvent { on_canvas: false, ..finger };
        assert_eq!(p.begin_frame(frame(vec![off]), &[]).finger_down, None);
    }

    /// The source is kept as the platform said: a mouse stays a mouse, a pen a pen, an eraser an
    /// eraser, and the latest one is known for tools.
    #[test]
    fn the_source_is_never_normalized() {
        let mut p = Pointers::default();
        for source in [Source::Mouse, Source::Pen, Source::Eraser, Source::Touch, Source::Unknown] {
            let taps = p.begin_frame(frame(vec![PointerEvent::new(source, 1, Phase::Move, P, 0.0)]), &[]);
            assert_eq!(p.latest(), Some((source, P)));
            assert_eq!(p.frame().events[0].source, source);
            assert_eq!(taps, PlatformTaps::default(), "hovering taps nothing");
        }
        let mut eraser = pen(4, Phase::Down, P, 32, true);
        eraser.source = Source::Eraser;
        eraser.button = Some(5);
        let taps = p.begin_frame(frame(vec![eraser]), &[]);
        assert!(taps.pen_press.is_none(), "the eraser is not the pen's tip");
    }

    /// Only the tip alone, landed on the canvas, starts a bare tip's press; it lasts until the
    /// frame the tip lifts or is cancelled in.
    #[test]
    fn a_bare_tip_press_runs_from_landing_to_lift() {
        let mut p = Pointers::default();
        let mut step = |events: Vec<PointerEvent>, was: bool| {
            p.begin_frame(frame(events), &[]);
            let (now, after) = p.bare_tip_press(was.then_some(7));
            (now, after.is_some())
        };
        assert_eq!(step(vec![pen(7, Phase::Down, P, 1, true)], false), (true, true), "the tip lands");
        assert_eq!(step(vec![pen(7, Phase::Move, P, 1, true)], true), (true, true));
        assert_eq!(step(vec![], true), (true, true), "still in contact");
        assert_eq!(step(vec![pen(7, Phase::Up, P, 0, true)], true), (true, false), "the lift");
        assert_eq!(step(vec![pen(7, Phase::Down, P, 1, true), pen(7, Phase::Up, P, 0, true)], false), (true, false), "a tap in one frame");
        assert_eq!(step(vec![pen(7, Phase::Down, P, 1, true), pen(7, Phase::Cancel, P, 0, true)], false), (true, false), "a cancel");
        assert_eq!(step(vec![pen(7, Phase::Down, P, 3, true)], false), (false, false), "with the barrel button held");
        step(vec![pen(7, Phase::Up, P, 0, true)], false);
        assert_eq!(step(vec![pen(7, Phase::Down, P, 1, false)], false), (false, false), "off the canvas");
        step(vec![pen(7, Phase::Up, P, 0, false)], false);
        let mut eraser = pen(4, Phase::Down, P, 1, true);
        eraser.source = Source::Eraser;
        assert_eq!(step(vec![eraser], false), (false, false), "the eraser");
        let mouse = PointerEvent { buttons: 1, button: Some(0), ..PointerEvent::new(Source::Mouse, 1, Phase::Down, P, 0.0) };
        assert_eq!(step(vec![mouse], false), (false, false), "a mouse");
        // The tip lifts and lands again with the barrel button held, in one frame: the lift is
        // the bare press's, the barrel press after it isn't.
        step(vec![pen(7, Phase::Down, P, 1, true)], false);
        assert_eq!(step(vec![pen(7, Phase::Up, P, 0, true), pen(7, Phase::Down, P, 3, true)], true), (true, false), "a barrel press after the lift");
        step(vec![pen(7, Phase::Up, P, 0, true)], false);
        step(vec![pen(7, Phase::Down, P, 1, true)], false);
        assert_eq!(step(vec![pen(7, Phase::Up, P, 0, true), pen(7, Phase::Down, P, 1, true)], true), (true, true), "a bare press after the lift");
        // A barrel button let go while the tip stays down: the bare press goes on.
        let barrel_up = PointerEvent { buttons: 1, button: Some(2), ..PointerEvent::new(Source::Pen, 7, Phase::Up, P, 0.0) };
        assert_eq!(step(vec![barrel_up], true), (true, true), "a barrel release with the tip down");
        // egui has one pointer and one click distance: a mouse or finger pressed while the pen is
        // down gets the pen's room too.
        let mouse = PointerEvent { buttons: 1, button: Some(0), ..PointerEvent::new(Source::Mouse, 1, Phase::Down, P, 0.0) };
        assert_eq!(step(vec![mouse], true), (true, true), "a mouse press while the pen is down");
    }

    /// Through the app's hook and egui's own click rule: a bare pen tip that slides 10 points
    /// between press and lift still clicks, a mouse that slides as far doesn't, even with a pen
    /// hovering beside it, and the click distance comes back after the pen's press.
    #[test]
    fn a_pen_tap_may_slide_further_than_a_mouse_click() {
        let mut h = crate::scenario::Harness::new();
        let ctx = h.ctx.clone();
        let default = ctx.options(|o| o.input_options.max_click_dist);
        let mut time = 10.0;
        let mut tap = |h: &mut crate::scenario::Harness, by_pen: bool| {
            let moved = P + vec2(10.0, 0.0);
            let pen_at = |pos: Pos2| if by_pen { pos } else { pos + vec2(40.0, 0.0) };
            let steps = [
                (Event::PointerMoved(P), Phase::Move, 0, P),
                (Event::PointerButton { pos: P, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }, Phase::Down, 1, P),
                (Event::PointerMoved(moved), Phase::Move, 1, moved),
                (release(moved), Phase::Up, 0, moved),
            ];
            let mut clicked = false;
            for (event, phase, buttons, at) in steps {
                time += 0.02;
                let sample = if by_pen { pen(7, phase, pen_at(at), buttons, true) } else { pen(7, Phase::Move, pen_at(at), 0, true) };
                let mut raw = egui::RawInput { time: Some(time), events: vec![event], ..Default::default() };
                h.app.raw_input_hook_with_input(&ctx, &mut raw, frame(vec![sample]));
                let mut out = ctx.run_ui(raw, |ui| clicked = ui.add_sized(ui.available_size(), egui::Button::new("tap")).clicked());
                out.textures_delta.clear();
            }
            time += 1.0;
            clicked
        };
        assert!(tap(&mut h, true), "a pen tap");
        assert_eq!(ctx.options(|o| o.input_options.max_click_dist), PEN_CLICK_DIST, "kept through the lift's frame");
        h.app.raw_input_hook_with_input(&ctx, &mut egui::RawInput::default(), PointerFrame::default());
        assert_eq!(ctx.options(|o| o.input_options.max_click_dist), default, "and back the frame after");
        assert!(!tap(&mut h, false), "a mouse click by a hovering pen");
        assert_eq!(default, egui::InputOptions::default().max_click_dist);
        assert!(tap(&mut h, true), "the next pen tap");

        // A key typed before a whole tap in one frame holds the tap back a frame
        // (`hold_click_after_typing`); it still gets the pen's room when it replays.
        let frame_at = |h: &mut crate::scenario::Harness, events: Vec<Event>, pens: Vec<PointerEvent>, t: f64| {
            let mut raw = egui::RawInput { time: Some(t), events, ..Default::default() };
            h.app.raw_input_hook_with_input(&ctx, &mut raw, frame(pens));
            let mut clicked = false;
            let mut out = ctx.run_ui(raw, |ui| clicked = ui.add_sized(ui.available_size(), egui::Button::new("tap")).clicked());
            out.textures_delta.clear();
            clicked
        };
        let moved = P + vec2(10.0, 0.0);
        let key = Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let press = Event::PointerButton { pos: P, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE };
        let typed_then_tapped = vec![key, Event::PointerMoved(P), press, Event::PointerMoved(moved), release(moved)];
        let pens = vec![pen(7, Phase::Down, P, 1, true), pen(7, Phase::Move, moved, 1, true), pen(7, Phase::Up, moved, 0, true)];
        assert!(!frame_at(&mut h, typed_then_tapped, pens, 100.0), "the tap waits for the next frame");
        assert!(frame_at(&mut h, vec![], vec![], 100.02), "a held pen tap");
        frame_at(&mut h, vec![], vec![], 100.04);
        assert_eq!(ctx.options(|o| o.input_options.max_click_dist), default, "back after the held tap");
    }

    /// A pen's features are known once it reports them, and a mouse or a finger adds none: a
    /// mouse's right button is not a barrel button.
    #[test]
    fn pen_caps_follow_what_the_pen_reports() {
        let mut p = Pointers::default();
        let mut mouse = PointerEvent { buttons: 2 | 4, ..PointerEvent::new(Source::Mouse, 1, Phase::Down, P, 0.0) };
        mouse.button = Some(2);
        let finger = PointerEvent::new(Source::Touch, 2, Phase::Move, P, 0.0);
        p.begin_frame(frame(vec![mouse, finger]), &[]);
        assert_eq!(p.pen_caps(), PenCaps::default());
        p.begin_frame(frame(vec![pen(3, Phase::Down, P, 1, true)]), &[]);
        assert_eq!(p.pen_caps(), PenCaps { pen: true, ..PenCaps::default() }, "a touching tip is no hover");
        p.begin_frame(frame(vec![pen(3, Phase::Move, P, 1 | 2, true), pen(3, Phase::Move, P, 0, true)]), &[]);
        assert_eq!(p.pen_caps(), PenCaps { pen: true, barrel: true, hover: true, ..PenCaps::default() });
        let mut eraser = pen(3, Phase::Down, P, 32, true);
        eraser.source = Source::Eraser;
        p.begin_frame(frame(vec![eraser, pen(3, Phase::Move, P, 4, true)]), &[]);
        assert_eq!(p.pen_caps(), PenCaps { pen: true, eraser: true, barrel: true, side: true, hover: true });
    }

    #[test]
    fn hovering_buttons_register_before_any_tip_contact() {
        // Pointer-over is also sent before contact on pens without hover support.
        let mut entered = pen(3, Phase::Enter, P, 0, true);
        entered.sample.pressure = Some(0.0);
        let mut p = Pointers::default();
        p.begin_frame(frame(vec![entered]), &[]);
        assert!(!p.pen_caps().hover, "entry alone is not evidence of hover");
        for phase in [Phase::Down, Phase::Move] {
            for (source, buttons) in [(Source::Pen, 2), (Source::Pen, 4), (Source::Eraser, 32)] {
                let mut p = Pointers::default();
                let mut e = pen(3, phase, P, buttons, true);
                e.source = source;
                e.button = (phase == Phase::Down).then_some(if buttons == 2 { 2 } else { 1 });
                e.sample.pressure = Some(0.0);
                p.begin_frame(frame(vec![e]), &[]);
                let caps = p.pen_caps();
                assert!(caps.pen && caps.hover);
                assert_eq!((caps.barrel, caps.side, caps.eraser), (buttons == 2, buttons == 4, buttons == 32));
                let reading = p.pen_reading().unwrap();
                assert_eq!((reading.phase, reading.buttons, reading.sample.pressure), (phase, buttons, Some(0.0)));
                assert!(!reading.touching());
                p.begin_frame(frame(vec![pen(3, Phase::Up, P, 0, true)]), &[]);
                assert_eq!(p.pen_caps(), caps, "release keeps the discovered buttons");
            }
        }
    }

    #[test]
    fn button_pressure_distinguishes_hover_from_contact() {
        for buttons in [2, 4, 32] {
            let mut reading = PenReading { source: Source::Pen, phase: Phase::Move, buttons, sample: Sample { pos: P, ..Default::default() } };
            reading.sample.pressure = Some(0.0);
            assert!(!reading.touching());
            reading.sample.pressure = Some(0.7);
            assert!(reading.touching());
            reading.sample.pressure = None;
            assert!(!reading.touching());
        }
    }

    /// The readout keeps the latest pen event as reported, and counts the fingers down.
    #[test]
    fn pen_reading_keeps_the_latest_pen_event_and_fingers_are_counted() {
        let mut p = Pointers::default();
        assert_eq!(p.pen_reading(), None);
        let mut barrel = pen(3, Phase::Move, P, 4, true);
        barrel.sample.pressure = Some(0.5);
        let finger = PointerEvent::new(Source::Touch, 9, Phase::Down, P, 0.0);
        p.begin_frame(frame(vec![barrel, finger]), &[]);
        let r = p.pen_reading().unwrap();
        assert_eq!((r.source, r.phase, r.buttons, r.sample.pressure), (Source::Pen, Phase::Move, 4, Some(0.5)));
        assert_eq!(p.fingers_down(), 1);
        let mouse = PointerEvent { buttons: 1, button: Some(0), ..PointerEvent::new(Source::Mouse, 1, Phase::Down, P, 0.0) };
        p.begin_frame(frame(vec![mouse, PointerEvent::new(Source::Touch, 9, Phase::Up, P, 0.0)]), &[]);
        assert_eq!(p.pen_reading().unwrap().buttons, 4, "a mouse is not the pen");
        assert_eq!(p.fingers_down(), 0);
    }
}
