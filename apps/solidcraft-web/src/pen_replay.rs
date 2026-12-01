//! Recorded browser input through the real pointer reader and the app's input hook.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use egui::{Event, Modifiers, PointerButton, TouchPhase, pos2};
use serde_json::Value;
use solidcraft_ui_egui::input_sources::PointerFrame;
use solidcraft_ui_egui::scenario::Harness;

use crate::mouse_buttons::{Happened, Tracker, corrections};
use crate::pointer_stream::{self, Canvas, WebPointer};

const CANVAS: Canvas = Canvas { origin: (0.0, 0.0), zoom: 1.0 };
const TWO_FINGERS: &str = include_str!("../../../crates/ui-egui/src/test_data/pen/chrome155-linux-elan2513-two-fingers.jsonl");
const PENCIL: &str = include_str!("../../../crates/ui-egui/src/test_data/pen/safari26-ipados-applepencil-beta14-session.jsonl");

/// Old recordings omit `button`: their down/up is the primary button. They also omit
/// `src` in pen-only recordings. No platform-specific button remapping is done here.
fn pointer(e: &Value) -> WebPointer {
    let number = |key: &str| e[key].as_f64().unwrap_or(0.0);
    WebPointer {
        kind: e["kind"].as_str().unwrap().to_owned(),
        pointer_type: e["src"].as_str().unwrap_or("pen").to_owned(),
        pointer_id: i32::try_from(e["id"].as_i64().unwrap()).unwrap(),
        is_primary: e["is_primary"].as_bool().unwrap_or(true),
        client: (number("x"), number("y")),
        buttons: e["buttons"].as_u64().unwrap_or(0) as u16,
        button: e["button"].as_i64().unwrap_or(if matches!(e["kind"].as_str(), Some("pointerdown" | "pointerup")) { 0 } else { -1 }) as i16,
        pressure: number("pressure"),
        tangential_pressure: number("tangential_pressure"),
        tilt_x: number("tilt_x"),
        tilt_y: number("tilt_y"),
        twist: number("twist"),
        altitude: e["altitude"].as_f64(),
        azimuth: e["azimuth"].as_f64(),
        width: e["width"].as_f64().unwrap_or(1.0),
        height: e["height"].as_f64().unwrap_or(1.0),
        time_stamp: number("time"),
    }
}

fn primary(pos: egui::Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

#[derive(Default, Debug)]
struct Replay {
    touch_starts: usize,
    touch_frames_seen: usize,
    pointer_events: usize,
}

fn run(h: &mut Harness, input: &mut PointerFrame, buttons: &mut Tracker, queued: &mut Vec<Event>, result: &mut Replay) {
    let mut events = std::mem::take(queued);
    if let Some(observed) = buttons.take() {
        let down = h.ctx.input(|i| PointerButton::ALL.map(|b| i.pointer.button_down(b)));
        let pos = h.ctx.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos())).unwrap_or_default();
        events.extend(corrections(down, &events, observed, pos, Modifiers::NONE));
    }
    let mut raw = egui::RawInput { events, ..Default::default() };
    solidcraft_ui_egui::window_chrome::release_stale_input_with_tracked_buttons(&h.ctx, &mut raw);
    h.frame_with_input(raw.events, std::mem::take(input));
    result.touch_frames_seen += usize::from(h.ctx.input(|i| i.raw.events.iter().any(|e| matches!(e, Event::Touch { .. }))));
}

/// The capture listeners feed pointer_stream and mouse_buttons first. Eframe then makes
/// mouse events for a mouse/pen, and a primary pointer plus touches for touch events.
/// Down/up run a frame immediately; other events are batched at a 16 ms interval.
/// Coordinates are CSS pixels, already canvas points at zoom 1 (not device pixels).
fn replay(h: &mut Harness, recording: &str, force: Option<f32>) -> Replay {
    let mut input = PointerFrame::default();
    let mut buttons = Tracker::default();
    let mut queued = Vec::new();
    let mut last_frame = f64::NEG_INFINITY;
    let mut result = Replay::default();
    let mut touches: Vec<(i32, egui::Pos2)> = Vec::new();
    let mut primary_touch = None;
    for (n, text) in recording.lines().enumerate() {
        let e: Value = serde_json::from_str(text).unwrap_or_else(|why| panic!("line {}: {why}", n + 1));
        let p = pointer(&e);
        let pos = pos2(p.client.0 as f32, p.client.1 as f32);
        if p.time_stamp - last_frame >= 16.0 {
            run(h, &mut input, &mut buttons, &mut queued, &mut result);
            last_frame = p.time_stamp;
        }
        let mut now = false;
        if p.pointer_type == "touchevent" {
            // Eframe uses the same primary touch for its pretend mouse until that touch
            // disappears from both touches and changedTouches. Recordings flatten each
            // changed touch into a line, so rebuild the active list here.
            if p.kind == "touchstart" {
                touches.push((p.pointer_id, pos));
            } else if let Some(touch) = touches.iter_mut().find(|(id, _)| *id == p.pointer_id) {
                touch.1 = pos;
            }
            if primary_touch.is_none_or(|id| id != p.pointer_id && !touches.iter().any(|(t, _)| *t == id)) {
                primary_touch = touches.first().map(|(id, _)| *id).or(Some(p.pointer_id));
            }
            let mouse_pos = touches.iter().find(|(id, _)| Some(*id) == primary_touch).map_or(pos, |(_, at)| *at);
            let phase = match p.kind.as_str() {
                "touchstart" => {
                    result.touch_starts += 1;
                    queued.push(primary(mouse_pos, true));
                    TouchPhase::Start
                }
                "touchmove" => {
                    queued.push(Event::PointerMoved(mouse_pos));
                    TouchPhase::Move
                }
                "touchend" => {
                    queued.extend([primary(mouse_pos, false), Event::PointerGone]);
                    now = true;
                    TouchPhase::End
                }
                "touchcancel" => TouchPhase::Cancel,
                kind => panic!("unhandled touch event {kind}"),
            };
            let id = egui::TouchId::from(p.pointer_id);
            if let Some(source) = pointer_stream::touch_source(e["stylus"].as_bool().filter(|s| *s).map(|_| "stylus")) {
                input.note_touch_source(id, source);
            }
            queued.push(Event::Touch { device_id: egui::TouchDeviceId(0), id, phase, pos, force });
            if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                touches.retain(|(id, _)| *id != p.pointer_id);
            }
        } else {
            let on_canvas = e["on_canvas"].as_bool().unwrap_or(false);
            if let Some(event) = pointer_stream::convert(&p, &[], &[], CANVAS, on_canvas) {
                pointer_stream::note(&mut input, event);
                result.pointer_events += 1;
            }
            if p.pointer_type != "touch" && matches!(p.kind.as_str(), "pointerdown" | "pointermove" | "pointerup") {
                buttons.note(Happened::Pointer { buttons: p.buttons, down_on_canvas: p.kind == "pointerdown" && on_canvas });
            }
            if matches!(p.kind.as_str(), "pointercancel" | "lostpointercapture") {
                buttons.note(Happened::Lost);
            }
            let button = match p.button {
                0 => Some(PointerButton::Primary),
                1 => Some(PointerButton::Middle),
                2 => Some(PointerButton::Secondary),
                3 => Some(PointerButton::Extra1),
                4 => Some(PointerButton::Extra2),
                _ => None,
            };
            match p.kind.as_str() {
                "pointermove" if p.pointer_type != "touch" => queued.push(Event::PointerMoved(pos)),
                "pointerdown" | "pointerup" if on_canvas || p.kind == "pointerup" => {
                    if let Some(button) = button {
                        queued.push(Event::PointerButton { pos, button, pressed: p.kind == "pointerdown", modifiers: Modifiers::NONE });
                    }
                    now = true;
                }
                _ => {}
            }
        }
        if now {
            run(h, &mut input, &mut buttons, &mut queued, &mut result);
            last_frame = p.time_stamp;
        }
    }
    run(h, &mut input, &mut buttons, &mut queued, &mut result);
    result
}

fn harness(width: f32, height: f32, scale: f32) -> Harness {
    let mut h = Harness::new();
    h.screen_scale = Some(scale);
    h.call("ui.resize", serde_json::json!({"width": width, "height": height}));
    h.frames(2);
    h
}

#[test]
fn recorded_two_finger_drag_pans_when_touch_navigation_is_enabled() {
    let mut h = harness(1504.0, 702.0, 1.25);
    h.app.preferences.touchscreen_navigation = true;
    let before = h.app.cam;
    let result = replay(&mut h, TWO_FINGERS, Some(0.5));
    assert_eq!(result.touch_starts, 2);
    assert!(result.pointer_events > 0);
    assert!(result.touch_frames_seen > 0);
    assert_ne!(before, h.app.cam);
    assert_eq!(before.yaw, h.app.cam.yaw);
    assert_eq!(before.pitch, h.app.cam.pitch);
}

#[test]
fn recorded_pen_does_not_enable_touch_navigation() {
    let mut h = harness(834.0, 1078.0, 2.0);
    let result = replay(&mut h, PENCIL, Some(0.5));
    assert!(result.pointer_events > 0);
    assert!(result.touch_starts > 0);
    assert!(!h.app.preferences.touchscreen_navigation);
}

#[test]
fn recorded_pencil_touches_are_filtered_in_pencil_mode() {
    let mut h = harness(820.0, 1094.0, 2.0);
    h.app.preferences.touchscreen_navigation = true;
    h.app.preferences.pencil_mode = true;
    // The recording begins partway through a stroke. A fresh app hasn't heard that
    // contact start, so replay from the first complete contact instead.
    let recording = include_str!("../../../crates/ui-egui/src/test_data/pen/safari27-ipados-applepencil-beta11-low-memory-session.jsonl");
    let lines: Vec<_> = recording.lines().collect();
    let first = lines
        .iter()
        .position(|line| {
            let e: Value = serde_json::from_str(line).unwrap();
            e["src"] == "pen" && e["kind"] == "pointerdown"
        })
        .unwrap();
    let result = replay(&mut h, &lines[first..].join("\n"), Some(0.5));
    assert_eq!(result.touch_starts, 25);
    assert!(result.pointer_events > 0);
    assert_eq!(result.touch_frames_seen, 0);
}

#[test]
fn recorded_pen_contacts_release_in_chrome_firefox_and_android() {
    for recording in [
        include_str!("../../../crates/ui-egui/src/test_data/pen/chrome155-linux-elan2513.jsonl"),
        include_str!("../../../crates/ui-egui/src/test_data/pen/firefox158-linux-elan2513.jsonl"),
        include_str!("../../../crates/ui-egui/src/test_data/pen/chrome55-android7-directstylus.jsonl"),
    ] {
        let mut h = harness(1504.0, 702.0, 1.0);
        let result = replay(&mut h, recording, None);
        assert!(result.pointer_events > 0);
        assert_eq!(result.touch_starts, 0);
        assert!(h.app.pointers.contacts().is_empty());
        assert!(!h.app.pointers.pen_down());
        assert!(h.ctx.input(|i| PointerButton::ALL.iter().all(|b| !i.pointer.button_down(*b))));
    }
}
