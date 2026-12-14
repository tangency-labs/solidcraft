//! The window's pointer events from winit, source and all, for the app's raw input stream
//! (`solidcraft_ui_egui::input_sources`, docs/input-sources.md). egui-winit still makes egui's own
//! events from the same window events; this keeps what they drop: which device it was, each
//! touch's force and the pen's angle where the platform gives one.
//!
//! What winit 0.30 does not give (for a later native-pen change): it has no pen events. On
//! Windows a pen's `WM_POINTER` messages arrive as touches (with its pressure as the force), on
//! macOS a tablet pen moves the mouse, and Wayland's tablet protocol is not read. Tilt, twist,
//! barrel buttons, the eraser and hover are therefore missing there, and on Windows a pen is
//! reported as a touch. On X11 the mouse and the pen come from `x11_pointers` instead, which
//! reads each device through XInput2; winit's mouse events are its fallback.

use std::time::Instant;

use egui::Pos2;
use solidcraft_ui_egui::input_sources::{MAX_CONTACTS, MAX_SAMPLES, Phase, PointerEvent, PointerFrame, Source, Tilt};
use winit::event::{ElementState, Force, MouseButton, TouchPhase, WindowEvent};

/// The mouse's id in the stream; touches use winit's own ids.
const MOUSE: i64 = -1;

/// The window's pointer events since the last frame.
pub struct WinitPointers {
    frame: PointerFrame,
    start: Instant,
    /// Where the mouse cursor is, in points.
    cursor: Option<Pos2>,
    /// The mouse buttons held, as a web `buttons` bitmask.
    buttons: u16,
    /// The touches down now, first first: the first is the primary one.
    touches: Vec<u64>,
    /// X11: the mouse and pen devices, read through XInput2; `None` before the window is known,
    /// on native Wayland, and once it failed (winit's mouse events then stand).
    #[cfg(all(unix, not(target_os = "macos")))]
    x11: Option<crate::x11_pointers::Reader>,
    /// The reader was tried (once).
    #[cfg(all(unix, not(target_os = "macos")))]
    x11_tried: bool,
}

impl Default for WinitPointers {
    fn default() -> Self {
        Self {
            frame: PointerFrame::default(),
            start: Instant::now(),
            cursor: None,
            buttons: 0,
            touches: Vec::new(),
            #[cfg(all(unix, not(target_os = "macos")))]
            x11: None,
            #[cfg(all(unix, not(target_os = "macos")))]
            x11_tried: false,
        }
    }
}

/// A mouse button's bit in a web `buttons` bitmask and its web `button` number; `None` for a
/// further button, which has neither.
fn button_bits(button: MouseButton) -> Option<(u16, u8)> {
    Some(match button {
        MouseButton::Left => (1, 0),
        MouseButton::Right => (2, 2),
        MouseButton::Middle => (4, 1),
        MouseButton::Back => (8, 3),
        MouseButton::Forward => (16, 4),
        MouseButton::Other(_) => return None,
    })
}

/// Physical pixels to points; `None` for a scale or position that is not a usable number.
fn points(x: f64, y: f64, pixels_per_point: f32) -> Option<Pos2> {
    let pos = egui::pos2(x as f32, y as f32) / pixels_per_point;
    (pixels_per_point.is_finite() && pixels_per_point > 0.0 && pos.is_finite()).then_some(pos)
}

/// Add an event to the frame. A move joins the same pointer's last event in the frame when that
/// is a move with the same buttons held, as a browser joins a frame's moves: every sample since
/// then becomes the move's coalesced samples, oldest first and its own last, so the newest
/// `MAX_SAMPLES` of them are kept.
fn push(frame: &mut PointerFrame, mut event: PointerEvent) {
    if event.phase == Phase::Move && event.sample.sanitized().is_some() {
        let last = frame.events.iter().rposition(|e| e.source == event.source && e.id == event.id);
        let joined = last.filter(|&i| frame.events.get(i).is_some_and(|e| e.phase == Phase::Move && e.buttons == event.buttons));
        let Some((i, old)) = joined.and_then(|i| Some((i, frame.events.get_mut(i)?))) else {
            event.coalesced = vec![event.sample];
            frame.push(event);
            return;
        };
        let mut samples = std::mem::take(&mut old.coalesced);
        samples.push(event.sample);
        samples.drain(..samples.len().saturating_sub(MAX_SAMPLES));
        event.coalesced = samples;
        // The joined move takes the old one's room, so a frame full of state events keeps it.
        if let Some(event) = event.sanitized() {
            frame.events.remove(i);
            frame.events.push(event);
        }
        return;
    }
    frame.push(event);
}

impl WinitPointers {
    /// Read the main window's devices through XInput2 when it is an X11 window: tried once.
    #[cfg(all(unix, not(target_os = "macos")))]
    pub fn attach_x11(&mut self, window: &dyn raw_window_handle::HasWindowHandle, wake: impl Fn() + Send + 'static) {
        if std::mem::replace(&mut self.x11_tried, true) {
            return;
        }
        match crate::x11_pointers::Reader::open(window, wake) {
            Ok(reader) => self.x11 = reader,
            Err(e) => log::warn!("pen input: devices not read through XInput2 ({e}); the pen stays the mouse"),
        }
    }

    /// The X11 reader's events so far, into the frame, before the winit event that follows them.
    fn poll_x11(&mut self, pixels_per_point: f32) {
        #[cfg(all(unix, not(target_os = "macos")))]
        if let Some(reader) = &mut self.x11 {
            let mut events = Vec::new();
            let read = reader.poll(pixels_per_point, self.start.elapsed().as_secs_f64(), &mut events);
            for e in events {
                push(&mut self.frame, e);
            }
            if let Err(e) = read {
                log::warn!("pen input: XInput2 stopped ({e}); the pen is the mouse again");
                self.x11 = None;
                self.buttons = 0;
                self.frame.lost = true;
            }
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let _ = pixels_per_point;
    }

    /// A device reader runs, so a pen comes as a pen.
    #[cfg(all(unix, not(target_os = "macos")))]
    pub fn reads_pens(&self) -> bool {
        self.x11.is_some()
    }

    /// winit's mouse events go in the stream: no device reader has them.
    fn winit_mouse(&self) -> bool {
        #[cfg(all(unix, not(target_os = "macos")))]
        return self.x11.is_none();
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        true
    }

    /// Note one window event of the main window.
    pub fn note(&mut self, event: &WindowEvent, pixels_per_point: f32) {
        self.poll_x11(pixels_per_point);
        let time = self.start.elapsed().as_secs_f64();
        let mouse = |phase, pos, buttons, button| PointerEvent { buttons, button, ..PointerEvent::new(Source::Mouse, MOUSE, phase, pos, time) };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                let Some(pos) = points(position.x, position.y, pixels_per_point) else { return };
                self.cursor = Some(pos);
                if self.winit_mouse() {
                    push(&mut self.frame, mouse(Phase::Move, pos, self.buttons, None));
                }
            }
            WindowEvent::CursorEntered { .. } => {
                if let Some(pos) = self.cursor.filter(|_| self.winit_mouse()) {
                    push(&mut self.frame, mouse(Phase::Enter, pos, self.buttons, None));
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(pos) = self.cursor.filter(|_| self.winit_mouse()) {
                    push(&mut self.frame, mouse(Phase::Leave, pos, self.buttons, None));
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let bits = button_bits(*button);
                let pressed = *state == ElementState::Pressed;
                if let Some((bit, _)) = bits {
                    if pressed {
                        self.buttons |= bit;
                    } else {
                        self.buttons &= !bit;
                    }
                }
                let Some(pos) = self.cursor.filter(|_| self.winit_mouse()) else { return };
                let phase = if pressed { Phase::Down } else { Phase::Up };
                push(&mut self.frame, mouse(phase, pos, self.buttons, bits.map(|(_, number)| number)));
            }
            WindowEvent::Touch(touch) => {
                let Some(pos) = points(touch.location.x, touch.location.y, pixels_per_point) else { return };
                let phase = match touch.phase {
                    TouchPhase::Started => Phase::Down,
                    TouchPhase::Moved => Phase::Move,
                    TouchPhase::Ended => Phase::Up,
                    TouchPhase::Cancelled => Phase::Cancel,
                };
                if phase == Phase::Down && !self.touches.contains(&touch.id) && self.touches.len() < MAX_CONTACTS {
                    self.touches.push(touch.id);
                }
                let is_primary = self.touches.first() == Some(&touch.id);
                if matches!(phase, Phase::Up | Phase::Cancel) {
                    self.touches.retain(|t| *t != touch.id);
                }
                // The same bits, so every winit id stays its own (ids past i64::MAX turn negative).
                let id = i64::from_ne_bytes(touch.id.to_ne_bytes());
                let mut e = PointerEvent::new(Source::Touch, id, phase, pos, time);
                e.is_primary = is_primary;
                e.buttons = u16::from(matches!(phase, Phase::Down | Phase::Move));
                e.button = matches!(phase, Phase::Down | Phase::Up).then_some(0);
                e.sample.pressure = touch.force.map(|f| f.normalized() as f32);
                if let Some(Force::Calibrated { altitude_angle: Some(altitude), .. }) = touch.force {
                    e.sample.tilt = Tilt { altitude: Some(altitude as f32), ..Tilt::default() };
                }
                push(&mut self.frame, e);
            }
            WindowEvent::Focused(false) => {
                self.buttons = 0;
                self.touches.clear();
                self.frame.lost = true;
            }
            _ => {}
        }
    }

    /// The events since the last frame, once.
    pub fn take(&mut self, pixels_per_point: f32) -> PointerFrame {
        self.poll_x11(pixels_per_point);
        std::mem::take(&mut self.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ui_egui::input_sources::MAX_EVENTS;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, Touch};

    fn touch(id: u64, phase: TouchPhase, x: f64, force: Option<Force>) -> WindowEvent {
        WindowEvent::Touch(Touch { device_id: DeviceId::dummy(), phase, location: PhysicalPosition::new(x, 40.0), force, id })
    }

    /// Mouse motion and buttons come through as the mouse, in points, with the held buttons.
    #[test]
    fn the_mouse_stays_the_mouse() {
        let mut p = WinitPointers::default();
        p.note(&WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(200.0, 100.0) }, 2.0);
        p.note(&WindowEvent::MouseInput { device_id: DeviceId::dummy(), state: ElementState::Pressed, button: MouseButton::Right }, 2.0);
        p.note(&WindowEvent::MouseInput { device_id: DeviceId::dummy(), state: ElementState::Released, button: MouseButton::Right }, 2.0);
        let f = p.take(1.0);
        assert_eq!(f.events.len(), 3);
        assert!(f.events.iter().all(|e| e.source == Source::Mouse && e.sample.pos == egui::pos2(100.0, 50.0)));
        assert_eq!((f.events[1].phase, f.events[1].buttons, f.events[1].button), (Phase::Down, 2, Some(2)));
        assert_eq!((f.events[2].phase, f.events[2].buttons), (Phase::Up, 0));
        assert!(p.take(1.0).is_empty(), "taken once");
    }

    /// Touches keep their own ids, the first one down is primary, and the force is kept (with the
    /// pen's altitude where iOS gives it).
    #[test]
    fn touches_keep_force_and_order() {
        let mut p = WinitPointers::default();
        p.note(&touch(5, TouchPhase::Started, 10.0, Some(Force::Normalized(0.25))), 1.0);
        let calibrated = Force::Calibrated { force: 2.0, max_possible_force: 4.0, altitude_angle: Some(std::f64::consts::FRAC_PI_2) };
        p.note(&touch(6, TouchPhase::Started, 20.0, Some(calibrated)), 1.0);
        p.note(&touch(5, TouchPhase::Ended, 10.0, None), 1.0);
        let f = p.take(1.0);
        assert_eq!(f.events.len(), 3);
        assert!(f.events.iter().all(|e| e.source == Source::Touch));
        assert_eq!((f.events[0].id, f.events[0].is_primary, f.events[0].sample.pressure), (5, true, Some(0.25)));
        assert_eq!((f.events[1].id, f.events[1].is_primary, f.events[1].sample.pressure), (6, false, Some(0.5)));
        assert_eq!(f.events[1].sample.tilt.altitude, Some(std::f32::consts::FRAC_PI_2));
        assert_eq!((f.events[2].phase, f.events[2].buttons), (Phase::Up, 0));
    }

    /// A frame's moves of one pointer become one move carrying every sample, its own last, as a
    /// browser reports them; another pointer's moves stay its own, and a press starts over.
    #[test]
    fn moves_join_per_pointer_like_the_browser() {
        let mut p = WinitPointers::default();
        p.note(&touch(1, TouchPhase::Started, 10.0, None), 1.0);
        p.note(&touch(1, TouchPhase::Moved, 11.0, None), 1.0);
        p.note(&touch(2, TouchPhase::Started, 50.0, None), 1.0);
        p.note(&touch(1, TouchPhase::Moved, 12.0, None), 1.0);
        p.note(&touch(2, TouchPhase::Moved, 51.0, None), 1.0);
        p.note(&touch(1, TouchPhase::Moved, 13.0, None), 1.0);
        let f = p.take(1.0);
        let summary: Vec<_> = f.events.iter().map(|e| (e.id, e.phase, e.coalesced.iter().map(|s| s.pos.x).collect::<Vec<_>>())).collect();
        assert_eq!(
            summary,
            vec![(1, Phase::Down, vec![]), (2, Phase::Down, vec![]), (2, Phase::Move, vec![51.0]), (1, Phase::Move, vec![11.0, 12.0, 13.0]),]
        );
        assert_eq!(f.events[3].sample.pos.x, 13.0);

        // A held button changes what the move means: the mouse's drag doesn't join its hover.
        let moved = |x| WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(x, 0.0) };
        p.note(&moved(1.0), 1.0);
        p.note(&WindowEvent::MouseInput { device_id: DeviceId::dummy(), state: ElementState::Pressed, button: MouseButton::Left }, 1.0);
        p.note(&moved(2.0), 1.0);
        p.note(&moved(3.0), 1.0);
        let phases: Vec<_> = p.take(1.0).events.iter().map(|e| (e.phase, e.coalesced.len())).collect();
        assert_eq!(phases, vec![(Phase::Move, 1), (Phase::Down, 0), (Phase::Move, 2)]);

        // Only the newest samples are kept.
        for x in 0..(MAX_SAMPLES + 10) {
            p.note(&moved(x as f64), 1.0);
        }
        let f = p.take(1.0);
        assert_eq!(f.events.len(), 1);
        assert_eq!(f.events[0].coalesced.len(), MAX_SAMPLES);
        assert_eq!(f.events[0].coalesced.last().map(|s| s.pos.x), Some((MAX_SAMPLES + 9) as f32));

        // A frame already full of downs and ups still takes the joined move: it takes the old one's room.
        p.note(&moved(1.0), 1.0);
        for _ in 0..MAX_EVENTS {
            p.note(&touch(1, TouchPhase::Started, 10.0, None), 1.0);
            p.note(&touch(1, TouchPhase::Ended, 10.0, None), 1.0);
        }
        p.note(&moved(2.0), 1.0);
        let f = p.take(1.0);
        assert!(f.events.len() >= MAX_EVENTS);
        let mouse: Vec<_> = f.events.iter().filter(|e| e.source == Source::Mouse).map(|e| e.coalesced.len()).collect();
        assert_eq!(mouse, vec![2]);
    }

    /// Unusable scales and positions are dropped; losing the focus loses every contact.
    #[test]
    fn hostile_values_and_lost_focus() {
        let mut p = WinitPointers::default();
        p.note(&WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(f64::NAN, 1.0) }, 1.0);
        p.note(&WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(1.0, 1.0) }, 0.0);
        p.note(&touch(1, TouchPhase::Started, f64::INFINITY, None), 1.0);
        p.note(&touch(u64::MAX, TouchPhase::Started, 1.0, Some(Force::Normalized(f64::NAN))), 1.0);
        p.note(&WindowEvent::Focused(false), 1.0);
        let f = p.take(1.0);
        assert_eq!(f.events.len(), 1);
        assert_eq!(f.events[0].id, -1, "the id keeps its bits");
        assert_eq!(f.events[0].sample.pressure, None);
        assert!(f.lost);
    }
}
