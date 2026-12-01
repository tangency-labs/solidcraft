//! The browser's pen, mapped into SolidCraft's pen model (`solidcraft_ui_egui::pen`, #24289).
//!
//! One backend for every browser: an Apple Pencil in Safari, a stylus in Chrome on Android, a
//! laptop or tablet pen on Windows and Linux all arrive as pointer events with
//! `pointerType: "pen"`. It is two parts. The listeners ([`install`]) copy each event into a
//! plain [`RawPointerEvent`]; [`Mapper::map`] turns a stream of those into the model's samples
//! and touches nothing of the browser, so it is tested from recorded events
//! (`crates/ui-egui/src/test_data/pen`). Opening the app with `?pen-record` writes each raw
//! event to the browser's console as one line of JSON, which is how a recording is made.
//!
//! eframe's own listeners still make egui's pointer and touch events from the same pen; the
//! frame handed to the app says which of those are the pen's.

use egui::{Pos2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_ui_egui::pen::{PenButtons, PenCaps, PenFrame, PenId, PenPhase, PenSample, PenTool};

/// The `buttons` bit of a pen's tip in contact.
const TIP: u16 = 1;
/// The `buttons` bits of a pen's two buttons: the mouse's secondary and middle buttons. The
/// Pointer Events specification gives the barrel button the secondary bit. Browsers on Linux
/// hand on the system's numbering instead, where the barrel button (`BTN_STYLUS`) is the middle
/// one: the one plain button of the pen in `chrome155-linux-elan2513.jsonl` and
/// `firefox158-linux-elan2513.jsonl` is that pen's `BTN_STYLUS` under Wayland. [`Mapper::linux`]
/// swaps them, so a button has the same name in the browser as in the desktop app.
const BARREL: u16 = 2;
const SIDE: u16 = 4;
/// The `buttons` bit of the eraser in contact.
const ERASER: u16 = 32;
/// The pressure a browser reports for a contact whose hardware has none.
const NO_PRESSURE: f32 = 0.5;

/// Which pointer event it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RawKind {
    #[serde(rename = "pointerdown")]
    Down,
    #[serde(rename = "pointermove")]
    Move,
    #[serde(rename = "pointerup")]
    Up,
    /// `pointercancel` or `lostpointercapture`.
    #[serde(rename = "pointercancel")]
    Cancel,
    #[serde(rename = "pointerleave")]
    Leave,
    /// The window lost the focus or the page was hidden: no pen will be heard lifted.
    #[serde(rename = "lost")]
    Lost,
}

/// A pen's pointer event as the browser reported it, and one line of a recording.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RawPointerEvent {
    pub kind: RawKind,
    /// `pointerId`.
    pub id: i32,
    /// On the canvas, in egui points.
    pub x: f32,
    pub y: f32,
    /// `timeStamp`, in milliseconds.
    pub time: f64,
    pub buttons: u16,
    pub pressure: f32,
    /// `tiltX` and `tiltY`, in degrees.
    pub tilt_x: f32,
    pub tilt_y: f32,
    /// `twist`, in degrees.
    pub twist: f32,
    /// The event was aimed at the app's canvas.
    pub on_canvas: bool,
}

/// The pen in range.
#[derive(Clone, Copy, Debug)]
struct Active {
    pointer: i32,
    pen: PenId,
    contact: bool,
    at: Pos2,
    /// When it was last heard of, in seconds.
    time: f64,
    tool: PenTool,
    /// The buttons held at any point of the contact: the lift is that contact's, whatever the lift
    /// itself reports (a tip and a barrel button let go together report none).
    held: PenButtons,
}

/// Turns a browser's pen events into the model's samples.
#[derive(Debug, Default)]
pub struct Mapper {
    /// The browser runs on Linux (not Android), which numbers a pen's buttons the other way round.
    pub linux: bool,
    active: Option<Active>,
    pens: u32,
    /// What the pen has shown it can do. It outlives a pointer id: Safari gives each contact of
    /// an Apple Pencil a new one.
    caps: PenCaps,
}

impl Mapper {
    /// Add what `e` means to `out`.
    pub fn map(&mut self, e: &RawPointerEvent, out: &mut PenFrame) {
        out.caps = self.caps;
        let here = Some(egui::pos2(e.x, e.y)).filter(|p| p.is_finite());
        let active = self.active.filter(|a| a.pointer == e.id);
        // A pen that ends is told so even when the event's time is no number.
        let ended = |a: Active| Some(e.time / 1000.0).filter(|t| t.is_finite()).unwrap_or(a.time);
        match e.kind {
            RawKind::Lost => {
                if let Some(a) = self.active {
                    out.push(PenSample::new(a.pen, PenPhase::Cancel, a.at, ended(a)));
                    self.leave(a, ended(a), out);
                }
                return;
            }
            RawKind::Cancel => {
                if let Some(a) = active.filter(|a| a.contact) {
                    self.active = Some(Active { contact: false, ..a });
                    out.push(PenSample::new(a.pen, PenPhase::Cancel, here.unwrap_or(a.at), ended(a)));
                }
                return;
            }
            // The canvas holds a pen in contact (pointer capture), so only a hovering pen leaves.
            RawKind::Leave => {
                if let Some(a) = active.filter(|a| !a.contact) {
                    self.leave(a, ended(a), out);
                }
                return;
            }
            RawKind::Down | RawKind::Move | RawKind::Up => {}
        }
        let time = e.time / 1000.0;
        let Some(pos) = here.filter(|_| time.is_finite()) else {
            // A lift at no place or time still ends the contact, without counting as one.
            if let Some(a) = active.filter(|a| a.contact && e.kind == RawKind::Up) {
                self.active = Some(Active { contact: false, held: PenButtons::default(), ..a });
                out.push(PenSample::new(a.pen, PenPhase::Cancel, a.at, ended(a)));
            }
            return;
        };
        let pressure = Some(e.pressure).filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 1.0));
        // shortcut: a pen's buttons and its eraser set `buttons` the same hovering as in contact
        // (the tip's bit may be missing), and only the pressure tells the two apart. Hardware
        // without pressure reports 0.5 for both, so its hovering button press reads as a contact;
        // upgrade when a backend can tell.
        let contact = e.buttons & TIP != 0 || (e.buttons != 0 && pressure.is_some_and(|p| p > 0.0));
        let was_contact = active.is_some_and(|a| a.contact);
        if !was_contact {
            if !e.on_canvas {
                // Over another element of the page: the pen is not the app's.
                if let Some(a) = active {
                    self.leave(a, time, out);
                }
                return;
            }
            // Pressed elsewhere on the page and dragged over the canvas: not a press in the app.
            if contact && active.is_none() && e.kind != RawKind::Down {
                return;
            }
        }
        if let Some(other) = self.active.filter(|a| a.pointer != e.id) {
            // A second pen while one is in contact is heard only when it presses the canvas.
            if other.contact && !(contact && e.kind == RawKind::Down) {
                return;
            }
            if other.contact {
                out.push(PenSample::new(other.pen, PenPhase::Cancel, other.at, time));
            }
            self.leave(other, time, out);
        }
        let pen = match active {
            Some(a) => a.pen,
            None => {
                self.pens = self.pens.wrapping_add(1);
                let pen = PenId(self.pens);
                out.push(PenSample::new(pen, PenPhase::Enter, pos, time));
                pen
            }
        };
        let phase = match (was_contact, contact) {
            (false, true) => PenPhase::Down,
            (true, true) => PenPhase::Move,
            (true, false) => PenPhase::Up,
            (false, false) => PenPhase::Hover,
        };
        // A lift reports no buttons: it is the lift of the end that was down.
        let tool = match (phase, active) {
            (PenPhase::Up, Some(a)) => a.tool,
            _ if e.buttons & ERASER != 0 => PenTool::Eraser,
            _ => PenTool::Tip,
        };
        let degrees = |d: f32| Some(d).filter(|d| d.is_finite());
        let tilt =
            degrees(e.tilt_x).zip(degrees(e.tilt_y)).map(|(x, y)| Vec2::new(x.clamp(-90.0, 90.0).to_radians(), y.clamp(-90.0, 90.0).to_radians()));
        let twist = degrees(e.twist).map(|d| d.rem_euclid(360.0).to_radians());
        // A browser doesn't say what a pen has: it sends 0.5 for pressure and 0 for tilt and twist
        // when the hardware has none. So each is the pen's from the first other value it reports.
        self.caps.hover |= phase == PenPhase::Hover && e.kind == RawKind::Move;
        self.caps.pressure |= contact && pressure.is_some_and(|p| p > 0.0 && p != NO_PRESSURE);
        self.caps.tilt |= tilt.is_some_and(|t| t != Vec2::ZERO);
        self.caps.twist |= twist.is_some_and(|t| t != 0.0);
        self.caps.eraser |= tool == PenTool::Eraser;
        let (barrel, side) = if self.linux { (SIDE, BARREL) } else { (BARREL, SIDE) };
        let pressed = PenButtons { barrel: e.buttons & barrel != 0, side: e.buttons & side != 0 };
        self.caps.barrel |= pressed.barrel;
        self.caps.side |= pressed.side;
        // A contact's samples carry every button held since it began, its lift too.
        let held = match (was_contact, active) {
            (true, Some(a)) => PenButtons { barrel: a.held.barrel || pressed.barrel, side: a.held.side || pressed.side },
            _ => pressed,
        };
        let buttons = if was_contact || contact { held } else { pressed };
        out.push(PenSample {
            pen,
            phase,
            pos,
            time,
            contact,
            pressure: pressure.filter(|_| contact && self.caps.pressure),
            tilt: tilt.filter(|_| self.caps.tilt),
            twist: twist.filter(|_| self.caps.twist),
            tool,
            buttons,
        });
        out.caps = self.caps;
        self.active = Some(Active { pointer: e.id, pen, contact, at: pos, time, tool, held: if contact { held } else { PenButtons::default() } });
    }

    /// Where the pen is in contact, if it is.
    fn contact_at(&self) -> Option<Pos2> {
        self.active.filter(|a| a.contact).map(|a| a.at)
    }

    fn leave(&mut self, a: Active, time: f64, out: &mut PenFrame) {
        out.push(PenSample::new(a.pen, PenPhase::Leave, a.at, time));
        self.active = None;
    }
}

/// The listeners' state: what the pen and the fingers did, waiting for the next frame.
#[derive(Debug, Default)]
pub struct Backend {
    mapper: Mapper,
    frame: PenFrame,
    /// `?pen-record`: write each raw event to the console.
    #[cfg(target_arch = "wasm32")]
    record: bool,
}

impl Backend {
    /// A pen's pointer event.
    pub fn note(&mut self, e: &RawPointerEvent) {
        #[cfg(target_arch = "wasm32")]
        if self.record
            && let Ok(line) = serde_json::to_string(e)
        {
            web_sys::console::log_1(&line.into());
        }
        self.mapper.map(e, &mut self.frame);
    }

    /// A finger went down. eframe runs a frame on `pointerdown` before the touch events arrive,
    /// so the app learns of a finger on the canvas from here.
    pub fn note_finger(&mut self, on_canvas: bool, pos: Pos2) {
        if on_canvas {
            self.frame.finger_down = Some(pos);
        }
    }

    /// A touch began at `pos`, noted from `touchstart` before eframe turns it into egui's. It is
    /// the pen's when the browser names it a stylus's (`touchType: "stylus"`, an Apple Pencil in
    /// Safari) or it starts where the pen is in contact: a browser that sends touch events for a
    /// pen sends its `pointerdown` first.
    pub fn note_touch(&mut self, id: egui::TouchId, pos: Pos2, stylus: bool) {
        let at_pen = self.mapper.contact_at().is_some_and(|pen| pen.distance(pos) <= solidcraft_ui_egui::pencil::PEN_RELEASE_SLOP);
        if stylus || at_pen {
            self.frame.mark_touch(id);
        }
    }

    /// What happened since the last frame, once. `events` are the frame's egui events as eframe
    /// made them, before anything is added to them: the pen's release is found among those.
    pub fn take(&mut self, events: &[egui::Event]) -> PenFrame {
        let mut frame = std::mem::take(&mut self.frame);
        frame.claim_release(events);
        frame
    }
}

#[cfg(target_arch = "wasm32")]
/// `?touch-log` is on (`solidcraft_ui_egui::pen::TOUCH_LOG`).
pub fn touch_log() -> bool {
    solidcraft_ui_egui::pen::TOUCH_LOG.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(any(target_arch = "wasm32", test))]
/// For `?touch-log`: a frame's touches, presses and releases, in order, if it has any but moves
/// (a frame of moves alone says nothing new), or `finger_down` says a finger went down.
pub fn touch_frame_summary(events: &[egui::Event], finger_down: bool) -> Option<String> {
    let parts: Vec<String> = events
        .iter()
        .filter_map(|e| match e {
            egui::Event::Touch { id, phase, pos, .. } => Some(format!("touch {} {phase:?} at {pos:?}", id.0)),
            egui::Event::PointerButton { button, pressed, pos, .. } => {
                Some(format!("{button:?} {} at {pos:?}", if *pressed { "press" } else { "release" }))
            }
            egui::Event::PointerGone => Some("pointer gone".to_owned()),
            _ => None,
        })
        .collect();
    let telling = events.iter().any(|e| match e {
        egui::Event::Touch { phase, .. } => *phase != egui::TouchPhase::Move,
        egui::Event::PointerButton { .. } => true,
        _ => false,
    });
    (finger_down || telling).then(|| if parts.is_empty() { "nothing".to_owned() } else { parts.join(", ") })
}

#[cfg(target_arch = "wasm32")]
/// What an event was aimed at, for `?touch-log`: the canvas, or an element's tag and id.
fn target_name(e: &web_sys::Event) -> String {
    use wasm_bindgen::JsCast;
    match e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
        Some(el) if el.tag_name().eq_ignore_ascii_case("canvas") => format!("the canvas #{}", el.id()),
        Some(el) => format!("{} #{}", el.tag_name().to_lowercase(), el.id()),
        None => "no element".to_owned(),
    }
}

#[cfg(target_arch = "wasm32")]
/// Listen on the window in the capture phase, so each event is noted before eframe's own
/// listeners (on the canvas and the document) run a frame from it. `record` is `?pen-record`.
pub fn install(
    window: &web_sys::Window,
    canvas: &web_sys::HtmlCanvasElement,
    ctx: &egui::Context,
    record: bool,
) -> std::rc::Rc<std::cell::RefCell<Backend>> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    // Android's user agent names Linux too, and numbers a pen's buttons as the specification does.
    let agent = window.navigator().user_agent().unwrap_or_default();
    let linux = agent.contains("Linux") && !agent.contains("Android");
    let backend = std::rc::Rc::new(std::cell::RefCell::new(Backend { record, mapper: Mapper { linux, ..Default::default() }, ..Default::default() }));
    // The canvas fills the page without padding: a client position in eframe's points at the
    // current UI zoom.
    let to_points = {
        let (canvas, ctx) = (canvas.clone(), ctx.clone());
        move |x: i32, y: i32| {
            let rect = canvas.get_bounding_client_rect();
            let zoom = ctx.zoom_factor();
            egui::pos2((x as f32 - rect.left() as f32) / zoom, (y as f32 - rect.top() as f32) / zoom)
        }
    };
    let listen = |name: &str, on: Box<dyn FnMut(web_sys::Event)>| {
        let on = Closure::<dyn FnMut(web_sys::Event)>::new(on);
        let _ = window.add_event_listener_with_callback_and_bool(name, on.as_ref().unchecked_ref(), true);
        // The listeners live as long as the page.
        on.forget();
    };
    for (name, kind) in [
        ("pointerdown", RawKind::Down),
        ("pointermove", RawKind::Move),
        ("pointerup", RawKind::Up),
        ("pointercancel", RawKind::Cancel),
        ("lostpointercapture", RawKind::Cancel),
        ("pointerleave", RawKind::Leave),
    ] {
        let (backend, canvas, to_points) = (backend.clone(), canvas.clone(), to_points.clone());
        listen(
            name,
            Box::new(move |e: web_sys::Event| {
                let Some(e) = e.dyn_ref::<web_sys::PointerEvent>() else { return };
                let source = e.pointer_type();
                if source != "pen" && !(source == "touch" && kind == RawKind::Down) {
                    return;
                }
                let Pos2 { x, y } = to_points(e.client_x(), e.client_y());
                let on_canvas = e.target().is_some_and(|t| canvas.is_same_node(t.dyn_ref::<web_sys::Node>()));
                let mut backend = backend.borrow_mut();
                if source == "touch" {
                    if touch_log() {
                        log::warn!(
                            "touch-log: pointerdown of finger {} on {} at {:?}, cancelable {}, prevented {}",
                            e.pointer_id(),
                            target_name(e),
                            egui::pos2(x, y),
                            e.cancelable(),
                            e.default_prevented()
                        );
                    }
                    backend.note_finger(on_canvas, egui::pos2(x, y));
                    return;
                }
                // A browser too old for a property (`twist` before Chrome 59) gives 0 or no number
                // for it, which the mapper reads as the pen not having it.
                backend.note(&RawPointerEvent {
                    kind,
                    id: e.pointer_id(),
                    x,
                    y,
                    time: e.time_stamp(),
                    buttons: e.buttons(),
                    pressure: e.pressure(),
                    tilt_x: e.tilt_x() as f32,
                    tilt_y: e.tilt_y() as f32,
                    twist: e.twist() as f32,
                    on_canvas,
                });
            }),
        );
    }
    // Some browsers (Safari for an Apple Pencil) also send touch events for a pen, and eframe
    // hands them on as egui touches: name the pen's, so they are not taken for fingers.
    {
        let backend = backend.clone();
        listen(
            "touchstart",
            Box::new(move |e: web_sys::Event| {
                let Some(list) = e.dyn_ref::<web_sys::TouchEvent>().map(web_sys::TouchEvent::changed_touches) else { return };
                for i in 0..list.length() {
                    let Some(touch) = list.get(i) else { continue };
                    let kind = js_sys::Reflect::get(&touch, &"touchType".into()).ok().and_then(|v| v.as_string());
                    let pos = to_points(touch.client_x(), touch.client_y());
                    if touch_log() {
                        log::warn!(
                            "touch-log: touchstart of touch {} ({}) on {} at {pos:?}, cancelable {}, prevented {}",
                            touch.identifier(),
                            kind.as_deref().unwrap_or("no touchType"),
                            target_name(&e),
                            e.cancelable(),
                            e.default_prevented()
                        );
                    }
                    backend.borrow_mut().note_touch(egui::TouchId::from(touch.identifier()), pos, kind.as_deref() == Some("stylus"));
                }
            }),
        );
    }
    // A pen tip held while the window loses the focus or the page is hidden is never heard lifted.
    let lost = {
        let backend = backend.clone();
        move |time: f64| {
            let e = RawPointerEvent {
                kind: RawKind::Lost,
                id: 0,
                x: 0.0,
                y: 0.0,
                time,
                buttons: 0,
                pressure: 0.0,
                tilt_x: 0.0,
                tilt_y: 0.0,
                twist: 0.0,
                on_canvas: false,
            };
            backend.borrow_mut().note(&e);
        }
    };
    {
        let lost = lost.clone();
        listen(
            "blur",
            Box::new(move |e: web_sys::Event| {
                // `blur` doesn't bubble, but a capture listener on the window hears every
                // element's on its way down: only the window's own counts.
                if e.target().is_some_and(|t| t.dyn_ref::<web_sys::Window>().is_some()) {
                    lost(e.time_stamp());
                }
            }),
        );
    }
    let document = window.document();
    listen(
        "visibilitychange",
        Box::new(move |e: web_sys::Event| {
            if document.as_ref().is_some_and(|d| d.visibility_state() == web_sys::VisibilityState::Hidden) {
                lost(e.time_stamp());
            }
        }),
    );
    backend
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton};

    const P: Pos2 = Pos2::new(10.0, 20.0);

    fn raw(kind: RawKind, id: i32, pos: Pos2, buttons: u16, on_canvas: bool) -> RawPointerEvent {
        let pressure = if buttons == 0 { 0.0 } else { NO_PRESSURE };
        RawPointerEvent { kind, id, x: pos.x, y: pos.y, time: 1000.0, buttons, pressure, tilt_x: 0.0, tilt_y: 0.0, twist: 0.0, on_canvas }
    }

    fn press(id: i32, on_canvas: bool, pos: Pos2) -> RawPointerEvent {
        raw(RawKind::Down, id, pos, TIP, on_canvas)
    }

    fn lift(id: i32, pos: Pos2) -> RawPointerEvent {
        raw(RawKind::Up, id, pos, 0, true)
    }

    fn release(pos: Pos2) -> Event {
        Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }
    }

    /// One sample as a line of an expected file: what the model carries, rounded so the file
    /// reads the same on every machine.
    fn line(s: &PenSample) -> serde_json::Value {
        let round = |v: f32| (f64::from(v) * 1e4).round() / 1e4;
        serde_json::json!({
            "pen": s.pen.0,
            "phase": format!("{:?}", s.phase),
            "pos": [round(s.pos.x), round(s.pos.y)],
            "time": (s.time * 1e6).round() / 1e6,
            "contact": s.contact,
            "pressure": s.pressure.map(round),
            "tilt": s.tilt.map(|t| [round(t.x), round(t.y)]),
            "twist": s.twist.map(round),
            "tool": format!("{:?}", s.tool),
            "barrel": s.buttons.barrel,
            "side": s.buttons.side,
        })
    }

    /// Replay a recording through the mapper, a frame per event as the browser runs them, and
    /// tell it the way an expected file does: every sample that changes what the pen is doing in
    /// full, and each run of hovers or moves between them as its phase and how many there were.
    fn replay(recording: &str, linux: bool) -> (Vec<serde_json::Value>, PenCaps) {
        let mut mapper = Mapper { linux, ..Default::default() };
        let (mut lines, mut caps): (Vec<serde_json::Value>, _) = (Vec::new(), PenCaps::default());
        for (n, text) in recording.lines().enumerate() {
            let e: RawPointerEvent = serde_json::from_str(text).unwrap_or_else(|why| panic!("line {}: {why}", n + 1));
            let mut frame = PenFrame::default();
            mapper.map(&e, &mut frame);
            for s in &frame.samples {
                caps = frame.caps;
                if !matches!(s.phase, PenPhase::Hover | PenPhase::Move) {
                    lines.push(line(s));
                    continue;
                }
                let phase = format!("{:?}", s.phase);
                match lines.last_mut().filter(|l| l["phase"] == phase.as_str() && l["count"].is_u64()) {
                    Some(run) => run["count"] = (run["count"].as_u64().unwrap_or(0) + 1).into(),
                    None => lines.push(serde_json::json!({ "pen": s.pen.0, "phase": phase, "count": 1 })),
                }
            }
        }
        (lines, caps)
    }

    /// Each recording's name, events, expected samples, and whether its browser ran on Linux.
    const RECORDINGS: [(&str, &str, &str, bool); 4] = [
        (
            "spec-hover-tap-barrel-eraser",
            include_str!("../../../crates/ui-egui/src/test_data/pen/spec-hover-tap-barrel-eraser.jsonl"),
            include_str!("../../../crates/ui-egui/src/test_data/pen/spec-hover-tap-barrel-eraser.expected.jsonl"),
            false,
        ),
        (
            "chrome155-linux-elan2513",
            include_str!("../../../crates/ui-egui/src/test_data/pen/chrome155-linux-elan2513.jsonl"),
            include_str!("../../../crates/ui-egui/src/test_data/pen/chrome155-linux-elan2513.expected.jsonl"),
            true,
        ),
        (
            "firefox158-linux-elan2513",
            include_str!("../../../crates/ui-egui/src/test_data/pen/firefox158-linux-elan2513.jsonl"),
            include_str!("../../../crates/ui-egui/src/test_data/pen/firefox158-linux-elan2513.expected.jsonl"),
            true,
        ),
        (
            "chrome55-android7-directstylus",
            include_str!("../../../crates/ui-egui/src/test_data/pen/chrome55-android7-directstylus.jsonl"),
            include_str!("../../../crates/ui-egui/src/test_data/pen/chrome55-android7-directstylus.expected.jsonl"),
            false,
        ),
    ];

    /// Each recording under `test_data/pen` maps to the samples in its `.expected.jsonl`. To
    /// write the expected file of a new recording, run this test with `SOLIDCRAFT_PEN_EXPECTED`
    /// set to the folder to write into, and read the result before committing it.
    #[test]
    fn recordings_map_to_their_expected_samples() {
        for (name, recording, expected, linux) in RECORDINGS {
            let (lines, _) = replay(recording, linux);
            if let Some(dir) = std::env::var_os("SOLIDCRAFT_PEN_EXPECTED") {
                let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
                std::fs::write(std::path::Path::new(&dir).join(format!("{name}.expected.jsonl")), text).unwrap();
                continue;
            }
            let expected: Vec<serde_json::Value> = expected.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
            for (n, (got, want)) in lines.iter().zip(&expected).enumerate() {
                assert_eq!(got, want, "{name}: line {}", n + 1);
            }
            assert_eq!(lines.len(), expected.len(), "{name}: the number of lines");
        }
    }

    fn phases(lines: &[serde_json::Value]) -> Vec<&str> {
        lines.iter().filter_map(|l| l["phase"].as_str()).collect()
    }

    /// The hand-written session, told in phases: hover in, tap, drag with the barrel button
    /// held, flip to the eraser, hover out. The pen showed everything a browser reports.
    #[test]
    fn the_spec_session_reads_as_it_was_drawn() {
        let (lines, caps) = replay(RECORDINGS[0].1, false);
        let told = [
            "Enter", "Hover", "Down", "Up", "Hover", "Down", "Move", "Up", "Hover", "Leave", "Enter", "Hover", "Down", "Move", "Up", "Hover", "Leave",
        ];
        assert_eq!(phases(&lines), told);
        assert_eq!(caps, PenCaps { hover: true, pressure: true, tilt: true, twist: true, eraser: true, barrel: true, side: false });
        assert!(lines.iter().any(|l| l["tool"] == "Eraser" && l["phase"] == "Up"), "the eraser's lift is the eraser's");
    }

    /// The pen of an HP Envy x360 (ELAN2513) in Chrome 155 and Firefox 158 on Linux. It hovers
    /// and has pressure and tilt but no twist; its one plain button is the browser's middle
    /// button, which is its barrel button (`BTN_STYLUS` under Wayland), and its other button
    /// turns the tip into an eraser, as under Wayland. Every contact that began ended: a press
    /// is never left without its lift.
    #[test]
    fn a_real_pen_in_two_browsers_reads_the_same() {
        for (name, recording, _, linux) in &RECORDINGS[1..3] {
            let (lines, caps) = replay(recording, *linux);
            assert_eq!(caps, PenCaps { hover: true, pressure: true, tilt: true, twist: false, eraser: true, barrel: true, side: false }, "{name}");
            let count = |phase: &str| phases(&lines).iter().filter(|p| **p == phase).count();
            assert_eq!(count("Down"), count("Up"), "{name}");
            assert_eq!(count("Enter"), count("Leave"), "{name}");
            assert_eq!(count("Cancel"), 0, "{name}");
            assert!(lines.iter().any(|l| l["phase"] == "Down" && l["tool"] == "Eraser"), "{name}: the eraser button");
        }
    }

    /// The passive stylus of an NVIDIA Shield Tablet in Chrome 55 on Android 7: pressure and
    /// nothing else. It never hovers, so each tap is a pen that enters, presses and lifts.
    #[test]
    fn a_passive_stylus_reports_only_pressure() {
        let (lines, caps) = replay(RECORDINGS[3].1, false);
        assert_eq!(caps, PenCaps { pressure: true, ..Default::default() });
        let taps = ["Enter", "Down", "Move", "Up"];
        assert_eq!(phases(&lines).iter().filter(|p| **p != "Leave").copied().collect::<Vec<_>>(), [taps, taps, taps].concat());
        assert!(lines.iter().all(|l| l["tilt"].is_null() && l["twist"].is_null()));
    }

    /// A pen tap is the app's once, and only when the same contact began on the canvas.
    #[test]
    fn pen_release_matches_only_the_canvas_contact() {
        let mut b = Backend::default();
        b.note(&press(7, false, P));
        b.note(&lift(7, P));
        assert_eq!(b.take(&[release(P)]).pen_release, None, "pressed elsewhere on the page");

        b.note(&press(7, true, P));
        b.note(&lift(8, P));
        assert_eq!(b.take(&[release(P)]).pen_release, None, "another pen's lift");
        b.note(&lift(7, P));
        assert_eq!(b.take(&[release(P)]).pen_release, Some(P));
        assert_eq!(b.take(&[release(P)]).pen_release, None, "once");
    }

    /// Lost and cancelled contacts cannot mark a later mouse click as a pen tap.
    #[test]
    fn a_cancelled_or_lost_pen_is_not_a_tap() {
        let mut b = Backend::default();
        b.note(&press(7, true, P));
        b.note(&raw(RawKind::Cancel, 8, P, 0, true));
        b.note(&lift(7, P));
        assert_eq!(b.take(&[release(P)]).pen_release, Some(P), "another pointer's cancel changes nothing");

        b.note(&press(7, true, P));
        b.note(&raw(RawKind::Cancel, 7, P, 0, true));
        b.note(&lift(7, P));
        let frame = b.take(&[release(P)]);
        assert_eq!((frame.tip_press(), frame.pen_release), (None, None), "cancelled");

        b.note(&press(7, true, P));
        b.note(&lift(7, P));
        b.note(&raw(RawKind::Lost, 0, P, 0, false));
        let frame = b.take(&[release(P)]);
        assert_eq!(frame.pen_release, None, "the window lost the focus");
        assert_eq!(frame.samples.last().map(|s| s.phase), Some(PenPhase::Leave));
    }

    /// A finger down on the canvas is reported to the next frame once; one down elsewhere on the
    /// page is not reported at all. A pen's touches are reported once, each once: the ones the
    /// browser names a stylus's and the ones that start where the pen is in contact.
    #[test]
    fn fingers_and_stylus_touches_are_reported_once() {
        let mut b = Backend::default();
        b.note_finger(false, P);
        assert_eq!(b.take(&[]).finger_down, None);
        b.note_finger(true, P);
        assert_eq!(b.take(&[]).finger_down, Some(P));
        assert_eq!(b.take(&[]).finger_down, None);
        b.note_touch(egui::TouchId(3), P, true);
        b.note_touch(egui::TouchId(3), P, true);
        assert_eq!(b.take(&[]).pen_touches, vec![egui::TouchId(3)]);
        assert!(b.take(&[]).pen_touches.is_empty());
        b.note_touch(egui::TouchId(4), P, false);
        assert!(b.take(&[]).pen_touches.is_empty(), "no pen in contact: a finger");
        b.note(&press(1, true, P));
        b.note_touch(egui::TouchId(5), P + egui::vec2(3.0, 0.0), false);
        b.note_touch(egui::TouchId(6), P + egui::vec2(80.0, 0.0), false);
        assert_eq!(b.take(&[]).pen_touches, vec![egui::TouchId(5)], "the pen's touch, not the palm's");
        b.note(&lift(1, P));
        b.note_touch(egui::TouchId(7), P, false);
        assert!(b.take(&[]).pen_touches.is_empty(), "the pen lifted");
    }

    /// A pen with no hover, pressure, tilt or twist (a passive stylus) still presses and lifts:
    /// what it can't report is `None`, and its caps say so.
    #[test]
    fn a_plain_stylus_still_works() {
        let mut b = Backend::default();
        b.note(&press(1, true, P));
        b.note(&raw(RawKind::Move, 1, P + egui::vec2(3.0, 0.0), TIP, true));
        b.note(&lift(1, P));
        b.note(&raw(RawKind::Leave, 1, P, 0, true));
        let frame = b.take(&[]);
        let phases: Vec<PenPhase> = frame.samples.iter().map(|s| s.phase).collect();
        assert_eq!(phases, [PenPhase::Enter, PenPhase::Down, PenPhase::Move, PenPhase::Up, PenPhase::Leave]);
        assert_eq!(frame.caps, PenCaps::default());
        assert_eq!((frame.tip_press(), frame.tip_lift()), (Some(P), Some(P)));
        assert!(frame.samples.iter().all(|s| s.pressure.is_none() && s.tilt.is_none() && s.twist.is_none()));
    }

    /// A lift the browser reports at no place or time still ends the contact, as a cancel: the
    /// pen is no longer in contact, a finger where it was is a finger, and the next press is a
    /// press.
    #[test]
    fn a_lift_at_no_place_ends_the_contact() {
        for bad in [RawPointerEvent { x: f32::NAN, ..lift(1, P) }, RawPointerEvent { time: f64::NAN, ..lift(1, P) }] {
            let mut b = Backend::default();
            b.note(&press(1, true, P));
            b.note(&bad);
            let frame = b.take(&[release(P)]);
            assert_eq!(frame.samples.last().map(|s| s.phase), Some(PenPhase::Cancel));
            assert_eq!((frame.tip_press(), frame.tip_lift(), frame.pen_release), (None, None, None), "cancelled");
            b.note_touch(egui::TouchId(5), P, false);
            assert!(b.take(&[]).pen_touches.is_empty(), "a finger where the pen was");
            b.note(&press(1, true, P));
            assert_eq!(b.take(&[]).tip_press(), Some(P), "the next press");
        }
    }

    /// One line of a page's recording: a pointer event of a pen, a finger (`touch`) or a mouse,
    /// or a finger's touch event (`touchevent`), at the browser's time in milliseconds.
    #[derive(serde::Deserialize)]
    struct PageEvent {
        src: String,
        kind: String,
        id: i32,
        x: f32,
        y: f32,
        time: f64,
        #[serde(default)]
        buttons: u16,
        #[serde(default)]
        pressure: f32,
        #[serde(default)]
        tilt_x: f32,
        #[serde(default)]
        tilt_y: f32,
        #[serde(default)]
        twist: f32,
        #[serde(default)]
        on_canvas: bool,
        /// A touch event's `touchType` was `stylus` (an Apple Pencil in Safari).
        #[serde(default)]
        stylus: bool,
    }

    /// Replay a page as the browser ran it: this backend and `mouse_buttons` note each event (and
    /// the web shell's hook runs on each frame as it does), and
    /// eframe's own listeners make egui's events from the same ones, running a frame at once on
    /// `pointerdown` and `pointerup` and otherwise once every 16 ms. Returns, for each finger
    /// that went down, whether the view moved while it was down.
    fn replay_page(h: &mut solidcraft_ui_egui::scenario::Harness, recording: &str) -> Vec<bool> {
        replay_page_with_pens(h, recording, None).0
    }

    /// [`replay_page`], and how many of the pen's own touches (a stylus's `touchstart` to its
    /// `touchend`) touchscreen navigation took while no finger was down. `force` is each touch's,
    /// as eframe hands it on: Chrome on Linux gives NaN for a touchscreen that measures none.
    fn replay_page_with_pens(h: &mut solidcraft_ui_egui::scenario::Harness, recording: &str, force: Option<f32>) -> (Vec<bool>, usize) {
        use crate::mouse_buttons::{Happened, Tracker, corrections};
        let primary = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        let touch = |id: i32, phase, pos| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId::from(id), phase, pos, force };
        let mut backend = Backend { mapper: Mapper { linux: true, ..Default::default() }, ..Default::default() };
        let mut buttons = Tracker::default();
        let mut queued: Vec<Event> = Vec::new();
        let mut last_frame = f64::NEG_INFINITY;
        let mut moved = Vec::new();
        let mut finger_cam = None;
        let mut pen_cams = std::collections::HashMap::new();
        let mut pens_moved = 0;
        let run = |h: &mut solidcraft_ui_egui::scenario::Harness, backend: &mut Backend, buttons: &mut Tracker, queued: &mut Vec<Event>| {
            let mut events = std::mem::take(queued);
            let pen = backend.take(&events);
            if let Some(observed) = buttons.take() {
                let down = h.ctx.input(|i| PointerButton::ALL.map(|b| i.pointer.button_down(b)));
                let pos = h.ctx.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos())).unwrap_or_default();
                let fixes = corrections(down, &events, observed, pos, egui::Modifiers::NONE);
                events.extend(fixes);
            }
            // The rest of `Shell::raw_input_hook` before the app's own hook.
            let mut raw = egui::RawInput { events, ..Default::default() };
            solidcraft_ui_egui::window_chrome::release_stale_input_with_tracked_buttons(&h.ctx, &mut raw);
            h.frame_with_pen(raw.events, pen);
        };
        for (n, text) in recording.lines().enumerate() {
            let e: PageEvent = serde_json::from_str(text).unwrap_or_else(|why| panic!("line {}: {why}", n + 1));
            let pos = egui::pos2(e.x, e.y);
            if e.time - last_frame >= 16.0 {
                run(h, &mut backend, &mut buttons, &mut queued);
                last_frame = e.time;
            }
            let mut now = false;
            match (e.src.as_str(), e.kind.as_str()) {
                ("touchevent", kind) => {
                    let phase = match kind {
                        "touchstart" => {
                            backend.note_touch(egui::TouchId::from(e.id), pos, e.stylus);
                            queued.push(primary(pos, true));
                            // The backend's own call: a stylus's touch, or one where the pen is in contact.
                            if backend.frame.pen_touches.contains(&egui::TouchId::from(e.id)) {
                                pen_cams.insert(e.id, false);
                            } else {
                                finger_cam = Some(h.app.cam);
                            }
                            egui::TouchPhase::Start
                        }
                        "touchmove" => {
                            queued.push(Event::PointerMoved(pos));
                            egui::TouchPhase::Move
                        }
                        "touchend" => {
                            queued.extend([primary(pos, false), Event::PointerGone]);
                            egui::TouchPhase::End
                        }
                        _ => egui::TouchPhase::Cancel,
                    };
                    queued.push(touch(e.id, phase, pos));
                    if phase == egui::TouchPhase::End {
                        run(h, &mut backend, &mut buttons, &mut queued);
                        last_frame = e.time;
                        match pen_cams.remove(&e.id) {
                            Some(taken) => pens_moved += usize::from(taken),
                            None => moved.push(finger_cam.take().is_some_and(|before| before != h.app.cam)),
                        }
                    }
                }
                (src, kind) => {
                    let raw_kind = match kind {
                        "pointerdown" => RawKind::Down,
                        "pointermove" => RawKind::Move,
                        "pointerup" => RawKind::Up,
                        "pointerleave" => RawKind::Leave,
                        _ => RawKind::Cancel,
                    };
                    if src == "pen" {
                        backend.note(&RawPointerEvent {
                            kind: raw_kind,
                            id: e.id,
                            x: e.x,
                            y: e.y,
                            time: e.time,
                            buttons: e.buttons,
                            pressure: e.pressure,
                            tilt_x: e.tilt_x,
                            tilt_y: e.tilt_y,
                            twist: e.twist,
                            on_canvas: e.on_canvas,
                        });
                    } else if src == "touch" && raw_kind == RawKind::Down {
                        backend.note_finger(e.on_canvas, pos);
                    }
                    if src != "touch" && matches!(raw_kind, RawKind::Down | RawKind::Move | RawKind::Up) {
                        buttons.note(Happened::Pointer { buttons: e.buttons, down_on_canvas: raw_kind == RawKind::Down && e.on_canvas });
                    }
                    if raw_kind == RawKind::Cancel {
                        buttons.note(Happened::Lost);
                    }
                    match raw_kind {
                        // A pen's and a mouse's moves come to eframe as `mousemove`; a finger's none.
                        RawKind::Move if src != "touch" => queued.push(Event::PointerMoved(pos)),
                        RawKind::Down if e.on_canvas => {
                            queued.push(primary(pos, true));
                            now = true;
                        }
                        RawKind::Up => {
                            queued.push(primary(pos, false));
                            now = true;
                        }
                        _ => {}
                    }
                }
            }
            if now {
                run(h, &mut backend, &mut buttons, &mut queued);
            }
            if finger_cam.is_none() && h.app.touch_navigation_owns_touches() {
                pen_cams.values_mut().for_each(|taken| *taken = true);
            }
        }
        run(h, &mut backend, &mut buttons, &mut queued);
        (moved, pens_moved)
    }

    /// A page of the HP Envy x360's pen and touchscreen in Chrome on Linux, from a beta session:
    /// pen taps and three finger drags over the view, a pen tap that opens Extrude, then finger
    /// drags with Extrude open. The pen turns touchscreen navigation on, and with a pen doing the
    /// tools' work a finger drag moves the view with the dialog open too.
    #[test]
    fn a_finger_after_the_pen_moves_the_view() {
        let mut h = solidcraft_ui_egui::scenario::Harness::new();
        h.call("ui.resize", serde_json::json!({"width": 1504, "height": 702}));
        h.app.session.run_script(&solidcraft_engine::sample::script()).unwrap();
        h.app.fit_view();
        h.frames(2);
        let moved = replay_page(&mut h, include_str!("../../../crates/ui-egui/src/test_data/pen/chrome155-linux-elan2513-pen-then-finger.jsonl"));
        assert!(h.app.preferences.touchscreen_navigation, "the pen turned it on");
        assert!(h.app.dialog.is_some(), "the pen's tap opened Extrude");
        // Five drags, a tap, a finger that moved under six points, and one more drag.
        assert_eq!(moved, [true, true, true, true, true, false, false, true]);
    }

    /// The HP Envy x360 in Pen Preview 1.4 (Chrome on Linux, a fresh browser storage): the app
    /// starts on Home, the Sample Plate opens from there, then the pen, then fingers.
    #[test]
    fn the_beta_14_session_turns_touch_navigation_on_and_fingers_orbit() {
        let mut h = solidcraft_ui_egui::scenario::Harness::new();
        h.call("ui.resize", serde_json::json!({"width": 1495, "height": 718}));
        let rev = h.app.session.revision;
        h.app.home.show(rev);
        h.frames(2);
        solidcraft_ui_egui::home::open_sample(&mut h.app, 0);
        for _ in 0..3000 {
            if !h.app.home.open {
                break;
            }
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!h.app.home.open, "the Sample Plate opened from Home");
        let moved = replay_page(&mut h, include_str!("../../../crates/ui-egui/src/test_data/pen/chrome-linux-elan2513-beta14-session.jsonl"));
        assert!(h.app.preferences.touchscreen_navigation, "the pen turned it on");
        assert!(!h.app.preferences.touchscreen_navigation_set_by_user);
        // Four drags, a finger that moved under six points, a drag, a tap and a drag.
        assert_eq!(moved, [true, true, true, true, false, true, false, true]);
    }

    /// An iPad with an Apple Pencil in Safari 26 (Pen Preview 1.4, a new design): Safari also
    /// sends the Pencil's touches, typed `stylus`. The Pencil turns touchscreen navigation on, and
    /// its own touches must still never move the view; fingers do.
    #[test]
    fn an_apple_pencils_touches_never_move_the_view() {
        let mut h = solidcraft_ui_egui::scenario::Harness::new();
        h.screen_scale = Some(2.0);
        h.call("ui.resize", serde_json::json!({"width": 834, "height": 1078}));
        h.frames(2);
        let (fingers, pens_moved) = replay_page_with_pens(
            &mut h,
            include_str!("../../../crates/ui-egui/src/test_data/pen/safari26-ipados-applepencil-beta14-session.jsonl"),
            None,
        );
        assert!(h.app.preferences.touchscreen_navigation, "the Pencil turned it on");
        assert_eq!(pens_moved, 0, "touchscreen navigation took the Pencil's own touches");
        assert!(fingers.iter().any(|m| *m), "a finger moves the view: {fingers:?}");
    }

    /// Every recorded beta session, each at its own window size and pixels a point, from the start
    /// its design had: the pen's own touches never move the view, and the pen turns touchscreen
    /// navigation on unless the user set it.
    #[test]
    fn every_recorded_session_keeps_the_pen_off_touch_navigation() {
        // (fixture, width, height, pixels a point, opened the Sample Plate from Home)
        let sessions: [(&str, &str, f32, f32, f32, bool); 6] = [
            (
                "chrome155-linux-elan2513-beta15-session",
                include_str!("../../../crates/ui-egui/src/test_data/pen/chrome155-linux-elan2513-beta15-session.jsonl"),
                1504.0,
                702.0,
                1.25,
                true,
            ),
            (
                "vivaldi-chrome152-linux-elan2513-beta15-session",
                include_str!("../../../crates/ui-egui/src/test_data/pen/vivaldi-chrome152-linux-elan2513-beta15-session.jsonl"),
                1495.0,
                746.0,
                1.25,
                true,
            ),
            (
                "chrome152-linux-elan2513-beta13-session",
                include_str!("../../../crates/ui-egui/src/test_data/pen/chrome152-linux-elan2513-beta13-session.jsonl"),
                1495.0,
                718.0,
                1.25,
                true,
            ),
            (
                "safari27-ipados-applepencil-beta11-low-memory-session",
                include_str!("../../../crates/ui-egui/src/test_data/pen/safari27-ipados-applepencil-beta11-low-memory-session.jsonl"),
                820.0,
                1094.0,
                2.0,
                false,
            ),
            (
                "chrome158-android10-pen-beta12-session",
                include_str!("../../../crates/ui-egui/src/test_data/pen/chrome158-android10-pen-beta12-session.jsonl"),
                980.0,
                1788.0,
                3.5,
                false,
            ),
            (
                "chrome119-android-shield-beta13-session",
                include_str!("../../../crates/ui-egui/src/test_data/pen/chrome119-android-shield-beta13-session.jsonl"),
                960.0,
                432.0,
                2.0,
                true,
            ),
        ];
        for (name, recording, width, height, scale, sample) in sessions {
            let mut h = solidcraft_ui_egui::scenario::Harness::new();
            h.screen_scale = Some(scale);
            h.call("ui.resize", serde_json::json!({"width": width, "height": height}));
            h.frames(2);
            if sample {
                solidcraft_ui_egui::home::open_sample(&mut h.app, 0);
                for _ in 0..3000 {
                    if !h.app.home.open {
                        break;
                    }
                    h.frame();
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            // The HP laptop's touchscreen measures no force: Chrome gives NaN.
            let force = name.contains("linux-elan2513").then_some(f32::NAN);
            let (fingers, pens_taken) = replay_page_with_pens(&mut h, recording, force);
            eprintln!("{name}: finger drags moved the view {fingers:?}, pen touches taken {pens_taken}");
            assert_eq!(pens_taken, 0, "{name}: touchscreen navigation took the pen's own touches");
            let prefs = &h.app.preferences;
            assert!(prefs.touchscreen_navigation || prefs.touchscreen_navigation_set_by_user, "{name}: the pen turned touchscreen navigation on");
        }
    }

    /// The HP Envy x360 in Chrome 155 on Linux, Pen Preview 1.6's guided test, from when the Sample
    /// Plate opened: its touchscreen measures no force, and Chrome hands each touch on with NaN
    /// for it. The finger after the pen moves the view.
    #[test]
    fn a_touchscreen_without_force_moves_the_view() {
        let mut h = solidcraft_ui_egui::scenario::Harness::new();
        h.screen_scale = Some(1.25);
        h.call("ui.resize", serde_json::json!({"width": 1504.0, "height": 702.0}));
        h.frames(2);
        solidcraft_ui_egui::home::open_sample(&mut h.app, 0);
        for _ in 0..3000 {
            if !h.app.home.open {
                break;
            }
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (fingers, _) = replay_page_with_pens(
            &mut h,
            include_str!("../../../crates/ui-egui/src/test_data/pen/chrome155-linux-elan2513-beta16-guided-session.jsonl"),
            Some(f32::NAN),
        );
        assert!(h.app.preferences.touchscreen_navigation, "the pen turned it on");
        // Three drags before the pen turned touchscreen navigation on (Orbit, then Pinch and pan
        // with two fingers), and the one after it.
        assert_eq!(fingers, [false, false, false, true]);
    }

    /// Two fingers on the HP Envy x360's touchscreen in Chrome 155 on Linux (Wayland), from a
    /// test page on that laptop: the first finger's `touchstart` comes with no `pointerdown` at
    /// all, the second's with one. After the pen, the two fingers pan the view and turn nothing.
    #[test]
    fn two_fingers_after_the_pen_pan_the_view() {
        let mut h = solidcraft_ui_egui::scenario::Harness::new();
        h.call("ui.resize", serde_json::json!({"width": 1504, "height": 702}));
        h.app.session.run_script(&solidcraft_engine::sample::script()).unwrap();
        h.app.fit_view();
        h.frames(2);
        let mut backend = Backend { mapper: Mapper { linux: true, ..Default::default() }, ..Default::default() };
        backend.note(&raw(RawKind::Move, 2, egui::pos2(300.0, 300.0), 0, true));
        let pen = backend.take(&[]);
        h.frame_with_pen(vec![Event::PointerMoved(egui::pos2(300.0, 300.0))], pen);
        h.app.session.selection.clear();
        let before = h.app.cam;
        replay_page(&mut h, include_str!("../../../crates/ui-egui/src/test_data/pen/chrome155-linux-elan2513-two-fingers.jsonl"));
        assert_ne!(h.app.cam.target, before.target, "the fingers panned the view");
        assert_eq!((h.app.cam.yaw, h.app.cam.pitch), (before.yaw, before.pitch), "and turned nothing");
        assert!(!h.app.session.has_selection(), "and selected nothing");
    }

    /// Every beta of the web app on one address shares one settings entry, and an open tab writes
    /// its whole copy there, which the other tabs load (`load_other_tabs_prefs`). A tab of an older
    /// build, or one that never saw the pen, writes touchscreen navigation off. That isn't the
    /// user's choice: the pen turns it back on, and a finger drag moves the view.
    #[test]
    fn another_tabs_settings_dont_turn_touch_navigation_off_for_good() {
        let mut h = solidcraft_ui_egui::scenario::Harness::new();
        h.call("ui.resize", serde_json::json!({"width": 1504, "height": 702}));
        h.app.session.run_script(&solidcraft_engine::sample::script()).unwrap();
        h.app.fit_view();
        h.frames(2);
        let other_tab = solidcraft_ui_egui::SolveApp::new(Default::default(), Default::default()).prefs();
        let mut backend = Backend { mapper: Mapper { linux: true, ..Default::default() }, ..Default::default() };
        let mut hover = |h: &mut solidcraft_ui_egui::scenario::Harness, time: f64| {
            backend.note(&RawPointerEvent { time, ..raw(RawKind::Move, 2, egui::pos2(300.0, 300.0), 0, true) });
            let pen = backend.take(&[]);
            h.frame_with_pen(vec![Event::PointerMoved(egui::pos2(300.0, 300.0))], pen);
        };
        hover(&mut h, 1000.0);
        assert!(h.app.preferences.touchscreen_navigation, "the pen turned it on");
        h.app.load_prefs(&other_tab);
        assert!(!h.app.preferences.touchscreen_navigation, "the other tab's copy");
        h.frame();
        hover(&mut h, 2000.0);
        assert!(h.app.preferences.touchscreen_navigation, "the pen turns it on again");
        assert!(!h.app.preferences.touchscreen_navigation_set_by_user, "nobody chose");
        let at = h.app.viewport.rect.map(|r| r.center()).unwrap_or(egui::pos2(700.0, 350.0));
        let mut finger = vec![
            format!(
                r#"{{"src":"touch","kind":"pointerdown","id":9,"x":{},"y":{},"time":3000,"buttons":1,"pressure":0.5,"on_canvas":true}}"#,
                at.x, at.y
            ),
            format!(r#"{{"src":"touchevent","kind":"touchstart","id":0,"x":{},"y":{},"time":3000}}"#, at.x, at.y),
        ];
        for i in 1..=10 {
            let (x, y, t) = (at.x + 8.0 * i as f32, at.y + 3.0 * i as f32, 3000 + 20 * i);
            finger.push(format!(r#"{{"src":"touchevent","kind":"touchmove","id":0,"x":{x},"y":{y},"time":{t}}}"#));
        }
        let (x, y) = (at.x + 80.0, at.y + 30.0);
        finger.push(format!(r#"{{"src":"touch","kind":"pointerup","id":9,"x":{x},"y":{y},"time":3220,"buttons":0,"on_canvas":true}}"#));
        finger.push(format!(r#"{{"src":"touchevent","kind":"touchend","id":0,"x":{x},"y":{y},"time":3220}}"#));
        assert_eq!(replay_page(&mut h, &finger.join("\n")), [true], "a finger drag moves the view");
    }

    /// `?touch-log` tells the frames where a finger came, went or pressed, not each move.
    #[test]
    fn the_touch_log_tells_the_frames_that_matter() {
        let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(0), phase, pos: P, force: None };
        assert_eq!(touch_frame_summary(&[Event::PointerMoved(P), touch(egui::TouchPhase::Move)], false), None);
        assert_eq!(touch_frame_summary(&[], true).as_deref(), Some("nothing"), "a finger down with nothing from eframe");
        let start = touch_frame_summary(
            &[
                Event::PointerButton { pos: P, button: PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
                touch(egui::TouchPhase::Start),
            ],
            false,
        );
        assert_eq!(start.as_deref(), Some("Primary press at [10.0 20.0], touch 0 Start at [10.0 20.0]"));
    }

    /// A tip pressed with a barrel button held, then both let go together (the lift reports no
    /// buttons), is not a tap of the bare tip: the lift carries the contact's buttons.
    #[test]
    fn a_chord_let_go_together_is_not_a_tip_tap() {
        for linux in [false, true] {
            let mut b = Backend { mapper: Mapper { linux, ..Default::default() }, ..Default::default() };
            let barrel = if linux { SIDE } else { BARREL };
            b.note(&raw(RawKind::Down, 1, P, TIP | barrel, true));
            b.note(&raw(RawKind::Move, 1, P, TIP | barrel, true));
            b.note(&lift(1, P));
            let frame = b.take(&[release(P)]);
            assert_eq!(frame.samples.last().map(|s| (s.phase, s.buttons.barrel)), Some((PenPhase::Up, true)));
            assert_eq!((frame.tip_press(), frame.tip_lift(), frame.pen_release), (None, None, None), "linux: {linux}");
            // Pressed mid-stroke counts too; the next plain tap is a tap again.
            b.note(&press(1, true, P));
            b.note(&raw(RawKind::Move, 1, P, TIP | barrel, true));
            b.note(&raw(RawKind::Move, 1, P, TIP, true));
            b.note(&lift(1, P));
            assert_eq!(b.take(&[release(P)]).pen_release, None);
            b.note(&press(1, true, P));
            b.note(&lift(1, P));
            assert_eq!(b.take(&[release(P)]).pen_release, Some(P));
        }
    }

    /// A contact dragged onto the canvas from elsewhere on the page is not a press in the app,
    /// and a barrel button pressed while hovering is not a contact.
    #[test]
    fn only_a_contact_on_the_canvas_is_a_press() {
        let mut b = Backend::default();
        b.note(&raw(RawKind::Move, 1, P, TIP, true));
        b.note(&lift(1, P));
        let frame = b.take(&[]);
        assert!(frame.samples.iter().all(|s| !matches!(s.phase, PenPhase::Down | PenPhase::Up)), "{:?}", frame.samples);

        let mut b = Backend::default();
        b.note(&raw(RawKind::Move, 2, P, 0, true));
        b.note(&RawPointerEvent { pressure: 0.0, ..raw(RawKind::Down, 2, P, BARREL, true) });
        let frame = b.take(&[]);
        let last = frame.samples.last().unwrap();
        assert_eq!((last.phase, last.contact, last.buttons.barrel), (PenPhase::Hover, false, true));
        let mut linux = Mapper { linux: true, ..Default::default() };
        let mut frame = PenFrame::default();
        linux.map(&RawPointerEvent { pressure: 0.0, ..raw(RawKind::Move, 2, P, SIDE, true) }, &mut frame);
        assert_eq!(frame.samples.last().map(|s| s.buttons), Some(PenButtons { barrel: true, side: false }), "Linux's middle bit");
    }

    /// What a browser hands over is a device's numbers: nothing non-finite reaches a sample, a
    /// flood of events stays within the frame's cap, and nothing panics.
    #[test]
    fn hostile_events_never_panic() {
        let mut b = Backend::default();
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX, f32::MIN] {
            for kind in [RawKind::Down, RawKind::Move, RawKind::Up, RawKind::Cancel, RawKind::Leave, RawKind::Lost] {
                for buttons in [0, TIP, BARREL, SIDE, ERASER, u16::MAX] {
                    let wild = RawPointerEvent {
                        kind,
                        id: i32::MIN,
                        x: v,
                        y: v,
                        time: f64::from(v),
                        buttons,
                        pressure: v,
                        tilt_x: v,
                        tilt_y: v,
                        twist: v,
                        on_canvas: true,
                    };
                    b.note(&wild);
                    b.note(&RawPointerEvent { x: 1.0, y: 2.0, time: 5.0, ..wild });
                }
            }
        }
        for i in 0..10_000 {
            b.note(&raw(RawKind::Move, i % 3, P, TIP, true));
            b.note(&press(i % 3, true, P));
        }
        let frame = b.take(&[]);
        assert!(frame.samples.len() <= solidcraft_ui_egui::pen::MAX_SAMPLES);
        for s in &frame.samples {
            assert!(s.pos.is_finite() && s.time.is_finite());
            assert!(s.pressure.is_none_or(|p| (0.0..=1.0).contains(&p)));
            let right = std::f32::consts::FRAC_PI_2 + 1e-6;
            assert!(s.tilt.is_none_or(|t| t.is_finite() && t.x.abs() <= right && t.y.abs() <= right));
            assert!(s.twist.is_none_or(|t| (0.0..=std::f32::consts::TAU).contains(&t)));
        }
    }
}
