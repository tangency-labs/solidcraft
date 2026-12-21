//! The window's pointer events from winit, source and all, for the app's raw input stream
//! (`solidcraft_ui_egui::input_sources`, docs/input-sources.md). egui-winit still makes egui's own
//! events from the same window events; this keeps what they drop: which device it was, each
//! touch's force and the pen's angle where the platform gives one.
//! On iPadOS, winit supplies an altitude only for `UITouchType::Pencil`. That explicit device
//! distinction identifies the Pencil; pressure alone never identifies a pen.
//! Android sends explicit Pen events for stylus/eraser tools, including S Pen. Finger
//! contacts keep their own touch stream and never become pens because of their pressure.
//!
//! What winit 0.30 does not give (for a later native-pen change): it has no pen events. On
//! Windows a pen's `WM_POINTER` messages arrive as touches (with its pressure as the force), on
//! macOS a tablet pen moves the mouse, and Wayland's tablet protocol is not read. Tilt, twist,
//! barrel buttons, the eraser and hover are therefore missing there, and on Windows a pen is
//! reported as a touch. On X11 the mouse and the pen come from `x11_pointers` instead, which
//! reads each device through XInput2; winit's mouse events are its fallback.
//! UIKit's separate Pencil hover/double-tap/squeeze stream retains its source and system action.

use std::time::Instant;

use egui::Pos2;
use solidcraft_ui_egui::input_sources::{MAX_CONTACTS, MAX_SAMPLES, PenAction, Phase, PointerEvent, PointerFrame, Source, Tilt};
use winit::event::{ElementState, Force, MouseButton, PenEvent, PencilAction, PencilEvent, TouchPhase, WindowEvent};

/// The mouse's id in the stream; touches use winit's own ids.
const MOUSE: i64 = -1;
/// Hover is not a contact and cannot inherit any UITouch's state.
const PENCIL_HOVER: i64 = i64::MIN;

/// The window's pointer events since the last frame.
pub struct WinitPointers {
    pub(super) frame: PointerFrame,
    pub(super) start: Instant,
    /// Where the mouse cursor is, in points.
    cursor: Option<Pos2>,
    /// The mouse buttons held, as a web `buttons` bitmask.
    pub(super) buttons: u16,
    /// Contacts in press order, retaining the device source through a lift without force data.
    touches: Vec<(u64, Source)>,
    /// A native reader is supplying mouse events instead of winit.
    pub(super) external_mouse: bool,
}

impl Default for WinitPointers {
    fn default() -> Self {
        Self { frame: PointerFrame::default(), start: Instant::now(), cursor: None, buttons: 0, touches: Vec::new(), external_mouse: false }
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
pub(super) fn push(frame: &mut PointerFrame, mut event: PointerEvent) {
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
    /// Note one window event of the main window.
    pub fn note(&mut self, event: &WindowEvent, pixels_per_point: f32) {
        self.note_platform(event, pixels_per_point, cfg!(target_os = "ios"));
    }

    fn note_platform(&mut self, event: &WindowEvent, pixels_per_point: f32, ios: bool) {
        self.frame.native_touch_pointer |= ios || cfg!(target_os = "android") || matches!(event, WindowEvent::Pen(_));
        let time = self.start.elapsed().as_secs_f64();
        let mouse = |phase, pos, buttons, button| PointerEvent { buttons, button, ..PointerEvent::new(Source::Mouse, MOUSE, phase, pos, time) };
        match event {
            WindowEvent::Pen(event) => self.note_pen(event, pixels_per_point, time),
            WindowEvent::Pencil(event) => match *event {
                PencilEvent::Hover { phase, position, altitude_angle, azimuth_angle, roll_angle } => {
                    let Some(pos) = points(position.x, position.y, pixels_per_point) else { return };
                    let phase = match phase {
                        TouchPhase::Started => Phase::Enter,
                        TouchPhase::Moved => Phase::Move,
                        TouchPhase::Ended | TouchPhase::Cancelled => Phase::Leave,
                    };
                    let mut e = PointerEvent::new(Source::Pen, PENCIL_HOVER, phase, pos, time);
                    e.sample.tilt =
                        Tilt { altitude: altitude_angle.map(|v| v as f32), azimuth: azimuth_angle.map(|v| v as f32), ..Default::default() };
                    e.sample.twist = roll_angle.map(|v| v.to_degrees() as f32);
                    push(&mut self.frame, e);
                }
                PencilEvent::DoubleTap { action } | PencilEvent::Squeeze { phase: TouchPhase::Ended, action } => {
                    let action = match action {
                        PencilAction::SwitchEraser => PenAction::ToggleEraser,
                        PencilAction::SwitchPrevious => PenAction::PreviousTool,
                        PencilAction::ShowColorPalette | PencilAction::ShowInkAttributes | PencilAction::ShowContextualPalette => {
                            PenAction::ToolPalette
                        }
                        PencilAction::Ignore | PencilAction::RunSystemShortcut | PencilAction::Unknown => return,
                    };
                    self.frame.push_pen_action(action);
                }
                PencilEvent::Squeeze { .. } => {}
            },
            WindowEvent::CursorMoved { position, .. } => {
                let Some(pos) = points(position.x, position.y, pixels_per_point) else { return };
                self.cursor = Some(pos);
                if !self.external_mouse {
                    push(&mut self.frame, mouse(Phase::Move, pos, self.buttons, None));
                }
            }
            WindowEvent::CursorEntered { .. } => {
                if let Some(pos) = self.cursor {
                    push(&mut self.frame, mouse(Phase::Enter, pos, self.buttons, None));
                }
            }
            WindowEvent::CursorLeft { .. } => {
                if let Some(pos) = self.cursor {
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
                let Some(pos) = self.cursor.filter(|_| !self.external_mouse) else { return };
                let phase = if pressed { Phase::Down } else { Phase::Up };
                push(&mut self.frame, mouse(phase, pos, self.buttons, bits.map(|(_, number)| number)));
            }
            WindowEvent::Touch(touch) => {
                let phase = match touch.phase {
                    TouchPhase::Started => Phase::Down,
                    TouchPhase::Moved => Phase::Move,
                    TouchPhase::Ended => Phase::Up,
                    TouchPhase::Cancelled => Phase::Cancel,
                };
                let Some(pos) = points(touch.location.x, touch.location.y, pixels_per_point) else {
                    if matches!(phase, Phase::Up | Phase::Cancel) {
                        self.touches.clear();
                        self.frame.lost = true;
                    }
                    return;
                };
                let known_source = self.touches.iter().find(|(id, _)| *id == touch.id).map(|(_, source)| *source);
                if phase == Phase::Down && known_source.is_none() && self.touches.len() >= MAX_CONTACTS {
                    // A source we cannot retain must not leave a pen held after a force-less lift.
                    self.touches.clear();
                    self.frame.lost = true;
                    return;
                }
                let source = known_source.unwrap_or({
                    if ios && matches!(touch.force, Some(Force::Calibrated { altitude_angle: Some(_), .. })) { Source::Pen } else { Source::Touch }
                });
                if phase == Phase::Down && known_source.is_none() {
                    self.touches.push((touch.id, source));
                }
                let is_primary = self.touches.iter().find(|(_, kind)| *kind == source).is_some_and(|(id, _)| *id == touch.id);
                if matches!(phase, Phase::Up | Phase::Cancel) {
                    self.touches.retain(|(id, _)| *id != touch.id);
                }
                self.frame.note_touch_source(egui::TouchId::from(touch.id), source);
                // The same bits, so every winit id stays its own (ids past i64::MAX turn negative).
                let id = i64::from_ne_bytes(touch.id.to_ne_bytes());
                let mut e = PointerEvent::new(source, id, phase, pos, time);
                e.is_primary = is_primary;
                e.buttons = u16::from(matches!(phase, Phase::Down | Phase::Move));
                e.button = matches!(phase, Phase::Down | Phase::Up).then_some(0);
                // Pressure calibration belongs to winit, not the CAD geometry layer.
                e.sample.pressure = touch.force.map(|force| Force::normalized(&force) as f32);
                if let Some(Force::Calibrated { altitude_angle: Some(altitude), .. }) = touch.force {
                    e.sample.tilt = Tilt { altitude: Some(altitude as f32), ..Tilt::default() };
                }
                push(&mut self.frame, e);
            }
            WindowEvent::Focused(false) | WindowEvent::Occluded(true) => {
                self.buttons = 0;
                self.touches.clear();
                self.frame.lost = true;
            }
            _ => {}
        }
    }

    /// Android supplies the actual tool type, independently of pressure. Hover cannot
    /// create a contact; contact cancellation must discard any pending widget click.
    fn note_pen(&mut self, pen: &PenEvent, pixels_per_point: f32, time: f64) {
        let source = if pen.eraser { Source::Eraser } else { Source::Pen };
        let phase = if pen.hovering {
            match pen.phase {
                TouchPhase::Started => Phase::Enter,
                TouchPhase::Moved => Phase::Move,
                TouchPhase::Ended | TouchPhase::Cancelled => Phase::Leave,
            }
        } else {
            match pen.phase {
                TouchPhase::Started => Phase::Down,
                TouchPhase::Moved => Phase::Move,
                TouchPhase::Ended => Phase::Up,
                TouchPhase::Cancelled => Phase::Cancel,
            }
        };
        let Some(pos) = points(pen.position.x, pen.position.y, pixels_per_point) else {
            if matches!(phase, Phase::Up | Phase::Cancel) {
                self.touches.clear();
                self.frame.lost = true;
            }
            return;
        };
        let known = self.touches.iter().any(|(id, _)| *id == pen.id);
        if phase == Phase::Down && !known {
            if self.touches.len() >= MAX_CONTACTS {
                self.touches.clear();
                self.frame.lost = true;
                return;
            }
            self.touches.push((pen.id, source));
        }
        let is_primary =
            pen.hovering || self.touches.iter().find(|(_, kind)| matches!(kind, Source::Pen | Source::Eraser)).is_some_and(|(id, _)| *id == pen.id);
        if matches!(phase, Phase::Up | Phase::Cancel) {
            self.touches.retain(|(id, _)| *id != pen.id);
        }
        let mut event = PointerEvent::new(source, i64::from_ne_bytes(pen.id.to_ne_bytes()), phase, pos, time);
        event.is_primary = is_primary;
        // A native tip lift ends the contact even when a barrel remains held. Later hover
        // samples retain barrel bits without leaving a stale contact in palm rejection.
        event.buttons = if matches!(phase, Phase::Up | Phase::Cancel | Phase::Leave) { 0 } else { pen.buttons };
        event.button = matches!(phase, Phase::Down | Phase::Up).then_some(0);
        event.sample.pressure = if pen.hovering { None } else { pen.pressure.map(|v| v as f32) };
        event.sample.tilt = Tilt { altitude: pen.altitude_angle.map(|v| v as f32), azimuth: pen.azimuth_angle.map(|v| v as f32), ..Tilt::default() };
        push(&mut self.frame, event);
    }

    /// The events since the last frame, once.
    pub fn take(&mut self) -> PointerFrame {
        std::mem::take(&mut self.frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ui_egui::input_sources::MAX_EVENTS;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, Touch};

    fn android_pen(id: u64, phase: TouchPhase, hovering: bool, eraser: bool, buttons: u16) -> WindowEvent {
        WindowEvent::Pen(android_pen_sample(id, phase, hovering, eraser, buttons))
    }

    fn android_pen_sample(id: u64, phase: TouchPhase, hovering: bool, eraser: bool, buttons: u16) -> PenEvent {
        PenEvent {
            device_id: DeviceId::dummy(),
            id,
            phase,
            hovering,
            eraser,
            position: PhysicalPosition::new(80.0, 100.0),
            pressure: Some(0.35),
            altitude_angle: Some(0.8),
            azimuth_angle: Some(1.2),
            buttons,
        }
    }

    #[test]
    fn android_stylus_retains_source_pose_and_barrel_while_fingers_stay_touches() {
        let mut p = WinitPointers::default();
        let pen = (2_u64 << 32) | 1;
        let finger = (3_u64 << 32) | 1;
        p.note_platform(&touch(finger, TouchPhase::Started, 12.0, Some(Force::Normalized(0.9))), 2.0, false);
        p.note_platform(&android_pen(pen, TouchPhase::Started, false, false, 3), 2.0, false);
        p.note_platform(&touch(finger, TouchPhase::Moved, 14.0, Some(Force::Normalized(1.0))), 2.0, false);
        let frame = p.take();
        assert!(frame.native_touch_pointer);
        assert_eq!(frame.events.iter().map(|event| event.source).collect::<Vec<_>>(), [Source::Touch, Source::Pen, Source::Touch]);
        assert_ne!(frame.events[0].id, frame.events[1].id);
        assert!(frame.events[0].is_primary && frame.events[1].is_primary);
        let stylus = &frame.events[1];
        assert_eq!(stylus.sample.pos, egui::pos2(40.0, 50.0));
        assert_eq!(stylus.sample.pressure, Some(0.35));
        assert_eq!(stylus.sample.tilt.altitude, Some(0.8));
        assert_eq!(stylus.sample.tilt.azimuth, Some(1.2));
        assert_eq!(stylus.buttons, 3);
        assert_eq!(stylus.button, Some(0));

        for x in [82.0, 84.0] {
            let mut sample = android_pen_sample(pen, TouchPhase::Moved, false, false, 3);
            sample.position.x = x;
            p.note_platform(&WindowEvent::Pen(sample), 2.0, false);
        }
        let frame = p.take();
        assert_eq!(frame.events.len(), 1);
        assert_eq!(frame.events[0].coalesced.iter().map(|sample| sample.pos.x).collect::<Vec<_>>(), [41.0, 42.0]);
    }

    #[test]
    fn android_hover_never_becomes_a_contact_even_with_pressure_from_the_device() {
        let mut p = WinitPointers::default();
        for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
            p.note_platform(&android_pen(42, phase, true, false, 0), 1.0, false);
        }
        let frame = p.take();
        assert!(frame.native_touch_pointer);
        assert_eq!(frame.events.iter().map(|e| e.phase).collect::<Vec<_>>(), [Phase::Enter, Phase::Move, Phase::Leave]);
        assert!(frame.events.iter().all(|e| e.source == Source::Pen && e.button.is_none() && e.buttons == 0 && e.sample.pressure.is_none()));
        assert!(p.touches.is_empty());
    }

    #[test]
    fn android_eraser_and_tip_cancel_keep_their_source_and_release_the_contact() {
        for eraser in [false, true] {
            for end in [TouchPhase::Ended, TouchPhase::Cancelled] {
                let mut p = WinitPointers::default();
                p.note_platform(&android_pen(42, TouchPhase::Started, false, eraser, if eraser { 33 } else { 3 }), 1.0, false);
                p.note_platform(&android_pen(42, end, false, eraser, 2), 1.0, false);
                let frame = p.take();
                let expected_source = if eraser { Source::Eraser } else { Source::Pen };
                assert!(frame.events.iter().all(|e| e.source == expected_source));
                assert_eq!(frame.events[1].phase, if end == TouchPhase::Cancelled { Phase::Cancel } else { Phase::Up });
                assert_eq!(frame.events[1].buttons, 0, "tip release must not leave a stale contact when a barrel remains held");
                assert!(p.touches.is_empty());
            }
        }
    }

    #[test]
    fn android_invalid_terminal_sample_cancels_the_held_pointer() {
        let mut p = WinitPointers::default();
        p.note_platform(&android_pen(42, TouchPhase::Started, false, false, 1), 1.0, false);
        p.take();
        let mut pen = android_pen_sample(42, TouchPhase::Ended, false, false, 0);
        pen.position.x = f64::NAN;
        p.note_platform(&WindowEvent::Pen(pen), 1.0, false);
        let frame = p.take();
        assert!(frame.native_touch_pointer && frame.lost);
        assert!(frame.events.is_empty());
        assert!(p.touches.is_empty());
    }

    #[test]
    fn android_focus_loss_drops_pen_state_before_reused_contacts() {
        let mut p = WinitPointers::default();
        p.note_platform(&android_pen(42, TouchPhase::Started, false, false, 1), 1.0, false);
        p.note_platform(&WindowEvent::Focused(false), 1.0, false);
        assert!(p.take().lost);
        assert!(p.touches.is_empty());
        p.note_platform(&touch(42, TouchPhase::Started, 12.0, Some(Force::Normalized(1.0))), 1.0, false);
        let frame = p.take();
        assert_eq!(frame.events[0].source, Source::Touch);
    }

    #[test]
    fn ipad_pencil_hover_preserves_pose_without_creating_a_touch_or_press() {
        let mut p = WinitPointers::default();
        for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
            p.note_platform(
                &WindowEvent::Pencil(PencilEvent::Hover {
                    phase,
                    position: PhysicalPosition::new(80.0, 100.0),
                    altitude_angle: Some(0.7),
                    azimuth_angle: Some(1.2),
                    roll_angle: Some(std::f64::consts::FRAC_PI_2),
                }),
                2.0,
                true,
            );
        }
        let frame = p.take();
        assert_eq!(frame.events.iter().map(|e| e.phase).collect::<Vec<_>>(), [Phase::Enter, Phase::Move, Phase::Leave]);
        for e in frame.events {
            assert_eq!(e.source, Source::Pen);
            assert_eq!(e.sample.pos, egui::pos2(40.0, 50.0));
            assert_eq!(e.sample.tilt.altitude, Some(0.7));
            assert_eq!(e.sample.tilt.azimuth, Some(1.2));
            assert_eq!(e.sample.twist, Some(90.0));
            assert_eq!(e.buttons, 0);
            assert_eq!(e.button, None);
        }
        assert!(p.touches.is_empty());
        assert!(frame.touch_sources.is_empty());
    }

    #[test]
    fn ipad_pencil_squeeze_only_commits_once_and_respects_system_actions() {
        let mut p = WinitPointers::default();
        for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Cancelled] {
            p.note_platform(&WindowEvent::Pencil(PencilEvent::Squeeze { phase, action: PencilAction::SwitchEraser }), 1.0, true);
        }
        assert!(p.take().is_empty(), "a cancelled squeeze must not switch tools");
        p.note_platform(&WindowEvent::Pencil(PencilEvent::Squeeze { phase: TouchPhase::Ended, action: PencilAction::SwitchEraser }), 1.0, true);
        p.note_platform(&WindowEvent::Pencil(PencilEvent::DoubleTap { action: PencilAction::SwitchPrevious }), 1.0, true);
        p.note_platform(&WindowEvent::Pencil(PencilEvent::DoubleTap { action: PencilAction::ShowContextualPalette }), 1.0, true);
        for action in [PencilAction::Ignore, PencilAction::RunSystemShortcut, PencilAction::Unknown] {
            p.note_platform(&WindowEvent::Pencil(PencilEvent::DoubleTap { action }), 1.0, true);
        }
        let frame = p.take();
        assert_eq!(frame.pen_actions, [PenAction::ToggleEraser, PenAction::PreviousTool, PenAction::ToolPalette]);
        assert!(frame.events.is_empty(), "barrel actions never become tip clicks");
    }

    fn touch(id: u64, phase: TouchPhase, x: f64, force: Option<Force>) -> WindowEvent {
        WindowEvent::Touch(Touch { device_id: DeviceId::dummy(), phase, location: PhysicalPosition::new(x, 40.0), force, id })
    }

    #[test]
    fn ipad_lost_or_untrackable_contacts_cannot_leave_a_pen_pressed() {
        let pencil = Force::Calibrated { force: 2.0, max_possible_force: 4.0, altitude_angle: Some(std::f64::consts::FRAC_PI_2) };
        let mut p = WinitPointers::default();
        p.note_platform(&touch(0, TouchPhase::Started, 10.0, Some(pencil)), 1.0, true);
        let mut pointers = solidcraft_ui_egui::input_sources::Pointers::default();
        pointers.begin_frame(p.take(), &[]);
        assert!(pointers.pen_down());
        p.note_platform(&touch(0, TouchPhase::Ended, f64::NAN, None), 1.0, true);
        let lost = p.take();
        assert!(lost.lost);
        pointers.begin_frame(lost, &[]);
        assert!(!pointers.pen_down());

        for id in 0..MAX_CONTACTS as u64 {
            p.note_platform(&touch(id, TouchPhase::Started, 10.0, None), 1.0, true);
        }
        p.note_platform(&touch(MAX_CONTACTS as u64, TouchPhase::Started, 10.0, Some(pencil)), 1.0, true);
        let lost = p.take();
        assert!(lost.lost);
        assert!(p.touches.is_empty());
        pointers.begin_frame(lost, &[]);
        assert!(!pointers.pen_down());
    }

    #[test]
    fn ipad_background_discards_contacts_without_waiting_for_a_force_less_lift() {
        for lost in [WindowEvent::Focused(false), WindowEvent::Occluded(true)] {
            let mut adapter = WinitPointers::default();
            let pencil = Force::Calibrated { force: 1.0, max_possible_force: 2.0, altitude_angle: Some(1.0) };
            adapter.note_platform(&touch(3, TouchPhase::Started, 10.0, None), 1.0, true);
            adapter.note_platform(&touch(4, TouchPhase::Started, 20.0, Some(pencil)), 1.0, true);
            let frame = adapter.take();
            assert!(frame.native_touch_pointer);
            let mut pointers = solidcraft_ui_egui::input_sources::Pointers::default();
            pointers.begin_frame(frame, &[]);
            assert!(pointers.pen_down());
            adapter.note_platform(&lost, 1.0, true);
            let frame = adapter.take();
            assert!(frame.native_touch_pointer && frame.lost);
            pointers.begin_frame(frame, &[]);
            assert!(!pointers.pen_down());
            assert!(pointers.contacts().is_empty());
            adapter.note_platform(&touch(4, TouchPhase::Started, 20.0, None), 1.0, true);
            assert_eq!(adapter.take().events[0].source, Source::Touch, "reused ids after backgrounding cannot inherit the old Pencil");
        }
    }

    /// Mouse motion and buttons come through as the mouse, in points, with the held buttons.
    #[test]
    fn the_mouse_stays_the_mouse() {
        let mut p = WinitPointers::default();
        p.note(&WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(200.0, 100.0) }, 2.0);
        p.note(&WindowEvent::MouseInput { device_id: DeviceId::dummy(), state: ElementState::Pressed, button: MouseButton::Right }, 2.0);
        p.note(&WindowEvent::MouseInput { device_id: DeviceId::dummy(), state: ElementState::Released, button: MouseButton::Right }, 2.0);
        let f = p.take();
        assert_eq!(f.events.len(), 3);
        assert!(f.events.iter().all(|e| e.source == Source::Mouse && e.sample.pos == egui::pos2(100.0, 50.0)));
        assert_eq!((f.events[1].phase, f.events[1].buttons, f.events[1].button), (Phase::Down, 2, Some(2)));
        assert_eq!((f.events[2].phase, f.events[2].buttons), (Phase::Up, 0));
        assert!(p.take().is_empty(), "taken once");
    }

    #[test]
    fn native_mouse_reader_suppresses_duplicate_motion_and_clicks_until_fallback() {
        let mut p = WinitPointers { external_mouse: true, ..Default::default() };
        let moved = WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: PhysicalPosition::new(10.0, 20.0) };
        let pressed = WindowEvent::MouseInput { device_id: DeviceId::dummy(), state: ElementState::Pressed, button: MouseButton::Left };
        p.note(&moved, 1.0);
        p.note(&pressed, 1.0);
        assert!(p.take().is_empty());
        p.external_mouse = false;
        p.note(&moved, 1.0);
        assert_eq!(p.take().events[0].source, Source::Mouse);
    }

    /// Touches keep their own ids, the first one down is primary, and the force is kept (with the
    /// pen's altitude where iOS gives it).
    #[test]
    fn touches_keep_force_and_order() {
        let mut p = WinitPointers::default();
        p.note_platform(&touch(5, TouchPhase::Started, 10.0, Some(Force::Normalized(0.25))), 1.0, false);
        let calibrated = Force::Calibrated { force: 2.0, max_possible_force: 4.0, altitude_angle: Some(std::f64::consts::FRAC_PI_2) };
        p.note_platform(&touch(6, TouchPhase::Started, 20.0, Some(calibrated)), 1.0, false);
        p.note_platform(&touch(5, TouchPhase::Ended, 10.0, None), 1.0, false);
        let f = p.take();
        assert_eq!(f.events.len(), 3);
        assert!(f.events.iter().all(|e| e.source == Source::Touch));
        assert_eq!((f.events[0].id, f.events[0].is_primary, f.events[0].sample.pressure), (5, true, Some(0.25)));
        assert_eq!((f.events[1].id, f.events[1].is_primary, f.events[1].sample.pressure), (6, false, Some(0.5)));
        assert_eq!(f.events[1].sample.tilt.altitude, Some(std::f32::consts::FRAC_PI_2));
        assert_eq!((f.events[2].phase, f.events[2].buttons), (Phase::Up, 0));
    }

    /// A Pencil is distinct from a pressure-sensitive finger, including releases in a later
    /// frame without force. The egui touch carries that same source for Pencil-mode filtering.
    #[test]
    fn ipad_pencil_keeps_its_source_until_release() {
        for end in [TouchPhase::Ended, TouchPhase::Cancelled] {
            let mut p = WinitPointers::default();
            let finger = Force::Calibrated { force: 2.0, max_possible_force: 4.0, altitude_angle: None };
            let pencil = Force::Calibrated { force: 2.0, max_possible_force: 4.0, altitude_angle: Some(std::f64::consts::FRAC_PI_2) };
            p.note_platform(&touch(5, TouchPhase::Started, 10.0, Some(finger)), 2.0, true);
            p.note_platform(&touch(6, TouchPhase::Started, 20.0, Some(pencil)), 2.0, true);
            let frame = p.take();
            assert_eq!(frame.events[0].source, Source::Touch);
            let pen = &frame.events[1];
            assert_eq!(pen.source, Source::Pen);
            assert!(pen.is_primary, "the first pen is primary even while a finger is down");
            assert_eq!(pen.sample.pos, egui::pos2(10.0, 20.0));
            assert_eq!(pen.sample.pressure, Some(0.5));
            assert_eq!(frame.touch_sources, vec![(egui::TouchId(5), Source::Touch), (egui::TouchId(6), Source::Pen)]);
            let mut pointers = solidcraft_ui_egui::input_sources::Pointers::default();
            pointers.begin_frame(frame, &[]);
            assert!(pointers.pen_down());

            p.note_platform(&touch(6, TouchPhase::Moved, 22.0, None), 2.0, true);
            p.note_platform(&touch(6, TouchPhase::Moved, 24.0, None), 2.0, true);
            p.note_platform(&touch(6, end, 24.0, None), 2.0, true);
            let frame = p.take();
            assert_eq!(frame.events.len(), 2);
            assert_eq!(frame.events[0].coalesced.iter().map(|sample| sample.pos.x).collect::<Vec<_>>(), [11.0, 12.0]);
            assert!(frame.events.iter().all(|e| e.source == Source::Pen));
            assert_eq!(frame.touch_sources, vec![(egui::TouchId(6), Source::Pen)]);
            pointers.begin_frame(frame, &[]);
            assert!(!pointers.pen_down(), "the pen cannot remain pressed after release or cancel");

            p.note_platform(&touch(6, TouchPhase::Started, 24.0, None), 2.0, true);
            assert_eq!(p.take().events[0].source, Source::Touch, "reused contact ids do not retain the Pencil source");
        }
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
        let f = p.take();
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
        let phases: Vec<_> = p.take().events.iter().map(|e| (e.phase, e.coalesced.len())).collect();
        assert_eq!(phases, vec![(Phase::Move, 1), (Phase::Down, 0), (Phase::Move, 2)]);

        // Only the newest samples are kept.
        for x in 0..(MAX_SAMPLES + 10) {
            p.note(&moved(x as f64), 1.0);
        }
        let f = p.take();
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
        let f = p.take();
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
        let f = p.take();
        assert_eq!(f.events.len(), 1);
        assert_eq!(f.events[0].id, -1, "the id keeps its bits");
        assert_eq!(f.events[0].sample.pressure, None);
        assert!(f.lost);
    }
}
