//! The canvas's PointerEvents as they are, source and all (`solidcraft_ui_egui::input_sources`,
//! docs/input-sources.md).
//!
//! eframe merges a mouse and a pen into egui's one pointer and turns touches into egui touches
//! plus a pretend pointer, so the source, pressure, tilt, twist, contact size and the coalesced
//! samples are gone by the time the app sees them. Every pointer event is read here first (the
//! window's capture phase, before eframe's own listeners run a frame from the same event) and put
//! in the frame's [`PointerFrame`], which the app takes before each frame. eframe's listeners stay
//! as they are.

use egui::{Pos2, Vec2};
use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, PointerFrame, Sample, Source, Tilt};

/// One browser `PointerEvent`'s fields, as plain data (so the conversion is testable off the web).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebPointer {
    /// The event's `type`: `pointerdown`, `pointermove`, ...
    pub kind: String,
    /// `pointerType`: `mouse`, `pen`, `touch`, or empty when the browser can't tell.
    pub pointer_type: String,
    pub pointer_id: i32,
    pub is_primary: bool,
    /// `clientX`, `clientY` in CSS pixels.
    pub client: (f64, f64),
    pub buttons: u16,
    /// `button`: the button that changed, -1 for none.
    pub button: i16,
    pub pressure: f64,
    pub tangential_pressure: f64,
    pub tilt_x: f64,
    pub tilt_y: f64,
    pub twist: f64,
    /// `altitudeAngle` and `azimuthAngle`, where the browser has them.
    pub altitude: Option<f64>,
    pub azimuth: Option<f64>,
    /// `width` and `height` of the contact, CSS pixels.
    pub width: f64,
    pub height: f64,
    /// `timeStamp`, milliseconds.
    pub time_stamp: f64,
}

/// Where the canvas is on the page and egui's zoom: CSS pixels to canvas points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Canvas {
    /// The canvas's top-left corner in client CSS pixels.
    pub origin: (f64, f64),
    /// egui's zoom factor.
    pub zoom: f32,
}

/// The browser's pen eraser bit in `buttons`, and its `button` number.
const ERASER_BIT: u16 = 32;
const ERASER_BUTTON: i16 = 5;

/// What made the event, as the browser said. A pen with its eraser end down, or its eraser button
/// held, is the eraser.
pub fn source(p: &WebPointer) -> Source {
    match p.pointer_type.as_str() {
        "mouse" => Source::Mouse,
        "pen" if p.buttons & ERASER_BIT != 0 || p.button == ERASER_BUTTON => Source::Eraser,
        "pen" => Source::Pen,
        "touch" => Source::Touch,
        _ => Source::Unknown,
    }
}

/// The phase for an event type; `None` for one the stream doesn't take.
pub fn phase(kind: &str) -> Option<Phase> {
    Some(match kind {
        "pointerdown" => Phase::Down,
        "pointermove" => Phase::Move,
        "pointerup" => Phase::Up,
        // A capture lost with a button still held (another element took it, or the browser let it
        // go): the release won't come here. The one after every `pointerup` holds none.
        "pointercancel" | "lostpointercapture" => Phase::Cancel,
        "pointerover" => Phase::Enter,
        "pointerleave" => Phase::Leave,
        _ => return None,
    })
}

fn finite(v: f64) -> Option<f32> {
    let narrowed = v as f32;
    (v.is_finite() && narrowed.is_finite()).then_some(narrowed)
}

/// One event's sample in canvas points. A mouse has no pressure, tilt or contact size; a touch no
/// tilt or twist (the browser's defaults for them are left out, not passed on as readings).
pub fn sample(p: &WebPointer, canvas: Canvas) -> Sample {
    let zoom = if canvas.zoom.is_finite() && canvas.zoom > 0.0 { f64::from(canvas.zoom) } else { 1.0 };
    let pos = Pos2::new(((p.client.0 - canvas.origin.0) / zoom) as f32, ((p.client.1 - canvas.origin.1) / zoom) as f32);
    let source = source(p);
    let pen = matches!(source, Source::Pen | Source::Eraser);
    let has_contact = source == Source::Touch || (pen && (p.width > 1.0 || p.height > 1.0));
    Sample {
        pos,
        time: p.time_stamp / 1000.0,
        pressure: if source == Source::Mouse { None } else { finite(p.pressure) },
        tangential_pressure: if pen { finite(p.tangential_pressure) } else { None },
        tilt: if pen {
            Tilt { x: finite(p.tilt_x), y: finite(p.tilt_y), altitude: p.altitude.and_then(finite), azimuth: p.azimuth.and_then(finite) }
        } else {
            Tilt::default()
        },
        twist: if pen { finite(p.twist) } else { None },
        contact: has_contact.then(|| Vec2::new((p.width / zoom) as f32, (p.height / zoom) as f32)),
    }
}

/// The stream's event for a browser event with its coalesced and predicted events; `None` for an
/// event type the stream doesn't take or a position that is not usable. An end without a usable
/// position becomes a cancellation, so the contact ends without a tap.
pub fn convert(p: &WebPointer, coalesced: &[WebPointer], predicted: &[WebPointer], canvas: Canvas, on_canvas: bool) -> Option<PointerEvent> {
    if p.kind == "lostpointercapture" && p.buttons == 0 {
        return None;
    }
    let mut phase = phase(&p.kind)?;
    let mut own_sample = sample(p, canvas);
    if own_sample.sanitized().is_none() && matches!(phase, Phase::Up | Phase::Cancel) {
        // End the contact without inventing a tap at a made-up position.
        phase = Phase::Cancel;
        own_sample.pos = Pos2::ZERO;
    }
    let button = (matches!(phase, Phase::Down | Phase::Up) && (0..=31).contains(&p.button)).then_some(p.button as u8);
    PointerEvent {
        source: source(p),
        id: i64::from(p.pointer_id),
        is_primary: p.is_primary,
        phase,
        buttons: p.buttons,
        button,
        on_canvas,
        sample: own_sample,
        coalesced: coalesced.iter().take(solidcraft_ui_egui::input_sources::MAX_SAMPLES).map(|c| sample(c, canvas)).collect(),
        predicted: predicted.iter().take(solidcraft_ui_egui::input_sources::MAX_PREDICTED).map(|c| sample(c, canvas)).collect(),
    }
    .sanitized()
}

/// The source of an Apple Pencil's or a finger's touch event (`touchType`, Safari only).
pub fn touch_source(touch_type: Option<&str>) -> Option<Source> {
    match touch_type? {
        "stylus" => Some(Source::Pen),
        "direct" => Some(Source::Touch),
        _ => None,
    }
}

/// Put an event in the frame; events off the canvas count only as a contact's end (the canvas
/// captures mouse and pen contacts it started, so theirs arrive here anyway). Returns whether
/// accepted pen input needs a frame, even when the browser sends no compatibility mouse event.
pub fn note(frame: &mut PointerFrame, event: PointerEvent) -> bool {
    if event.on_canvas || matches!(event.phase, Phase::Up | Phase::Cancel) {
        let pen = event.is_pen();
        frame.push(event);
        pen
    } else {
        false
    }
}

#[cfg(target_arch = "wasm32")]
pub use web::install;

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;
    use std::rc::Rc;

    use solidcraft_ui_egui::input_sources::{MAX_PREDICTED, MAX_SAMPLES, PointerFrame};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    use super::{Canvas, WebPointer};

    fn number(e: &web_sys::PointerEvent, name: &str) -> Option<f64> {
        js_sys::Reflect::get(e.as_ref(), &name.into()).ok().and_then(|v| v.as_f64())
    }

    /// The event's fields; the doubles are read as the browser holds them (web-sys rounds `width`
    /// and `height` to whole pixels, and has no `altitudeAngle` or `azimuthAngle`).
    fn read(e: &web_sys::PointerEvent) -> WebPointer {
        let mouse: &web_sys::MouseEvent = e.as_ref();
        WebPointer {
            kind: e.type_(),
            pointer_type: e.pointer_type(),
            pointer_id: e.pointer_id(),
            is_primary: e.is_primary(),
            client: (number(e, "clientX").unwrap_or(f64::from(mouse.client_x())), number(e, "clientY").unwrap_or(f64::from(mouse.client_y()))),
            buttons: mouse.buttons(),
            button: web_sys::MouseEvent::button(mouse),
            pressure: f64::from(e.pressure()),
            tangential_pressure: f64::from(e.tangential_pressure()),
            tilt_x: number(e, "tiltX").unwrap_or(0.0),
            tilt_y: number(e, "tiltY").unwrap_or(0.0),
            twist: number(e, "twist").unwrap_or(0.0),
            altitude: number(e, "altitudeAngle"),
            azimuth: number(e, "azimuthAngle"),
            width: number(e, "width").unwrap_or(1.0),
            height: number(e, "height").unwrap_or(1.0),
            time_stamp: e.time_stamp(),
        }
    }

    /// The events a `getCoalescedEvents`/`getPredictedEvents` method returns, when the browser
    /// has it (a missing method is an empty list, never a thrown error).
    fn listed(e: &web_sys::PointerEvent, method: &str, cap: usize) -> Vec<WebPointer> {
        let Ok(f) = js_sys::Reflect::get(e.as_ref(), &method.into()) else { return Vec::new() };
        let Some(f) = f.dyn_ref::<js_sys::Function>() else { return Vec::new() };
        let Ok(list) = f.call0(e.as_ref()) else { return Vec::new() };
        let Some(list) = list.dyn_ref::<js_sys::Array>() else { return Vec::new() };
        list.iter().take(cap).filter_map(|v| v.dyn_into::<web_sys::PointerEvent>().ok()).map(|p| read(&p)).collect()
    }

    /// Listen on the window in the capture phase, so each event is noted before eframe's own
    /// listeners run a frame from it. Returns the frame being filled, for the app to take.
    pub fn install(window: &web_sys::Window, canvas: &web_sys::HtmlCanvasElement, ctx: &egui::Context) -> Rc<RefCell<PointerFrame>> {
        let pending = Rc::new(RefCell::new(PointerFrame::default()));
        let listen = |name: &str, on: Box<dyn FnMut(web_sys::Event)>| {
            let on = Closure::<dyn FnMut(web_sys::Event)>::new(on);
            let _ = window.add_event_listener_with_callback_and_bool(name, on.as_ref().unchecked_ref(), true);
            // The listeners live as long as the page.
            on.forget();
        };
        for name in ["pointerdown", "pointermove", "pointerup", "pointercancel", "lostpointercapture", "pointerover", "pointerleave"] {
            let (pending, canvas, ctx) = (pending.clone(), canvas.clone(), ctx.clone());
            listen(
                name,
                Box::new(move |e: web_sys::Event| {
                    let Some(e) = e.dyn_ref::<web_sys::PointerEvent>() else { return };
                    let on_canvas = e.target().is_some_and(|t| canvas.is_same_node(t.dyn_ref::<web_sys::Node>()));
                    let rect = canvas.get_bounding_client_rect();
                    let at = Canvas { origin: (rect.left(), rect.top()), zoom: ctx.zoom_factor() };
                    let p = read(e);
                    let (coalesced, predicted) = if name == "pointermove" {
                        (listed(e, "getCoalescedEvents", MAX_SAMPLES), listed(e, "getPredictedEvents", MAX_PREDICTED))
                    } else {
                        (Vec::new(), Vec::new())
                    };
                    if let Some(event) = super::convert(&p, &coalesced, &predicted, at, on_canvas)
                        && super::note(&mut pending.borrow_mut(), event)
                    {
                        // eframe listens to compatibility mouse moves, not raw pen moves,
                        // and cannot name every pen button. Do not wait for a tip tap.
                        ctx.request_repaint();
                    }
                }),
            );
        }
        // Safari also sends touch events for an Apple Pencil (`touchType: "stylus"`), and eframe
        // hands them on as egui touches by their `identifier`: name each one's source.
        {
            let pending = pending.clone();
            listen(
                "touchstart",
                Box::new(move |e: web_sys::Event| {
                    let Some(list) = e.dyn_ref::<web_sys::TouchEvent>().map(web_sys::TouchEvent::changed_touches) else { return };
                    for i in 0..list.length() {
                        let Some(touch) = list.get(i) else { continue };
                        let kind = js_sys::Reflect::get(&touch, &"touchType".into()).ok().and_then(|v| v.as_string());
                        if let Some(source) = super::touch_source(kind.as_deref()) {
                            pending.borrow_mut().note_touch_source(egui::TouchId::from(touch.identifier()), source);
                        }
                    }
                }),
            );
        }
        // The window losing the focus or the page being hidden: no contact will be heard lifted.
        {
            let pending = pending.clone();
            listen(
                "blur",
                Box::new(move |e: web_sys::Event| {
                    if e.target().is_some_and(|t| t.dyn_ref::<web_sys::Window>().is_some()) {
                        pending.borrow_mut().lost = true;
                    }
                }),
            );
        }
        {
            let (pending, document) = (pending.clone(), window.document());
            listen(
                "visibilitychange",
                Box::new(move |_| {
                    if document.as_ref().is_some_and(|d| d.visibility_state() == web_sys::VisibilityState::Hidden) {
                        pending.borrow_mut().lost = true;
                    }
                }),
            );
        }
        pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: Canvas = Canvas { origin: (10.0, 20.0), zoom: 2.0 };

    fn pointer(kind: &str, pointer_type: &str) -> WebPointer {
        WebPointer {
            kind: kind.into(),
            pointer_type: pointer_type.into(),
            pointer_id: 3,
            is_primary: true,
            client: (110.0, 220.0),
            buttons: 1,
            button: 0,
            pressure: 0.5,
            width: 1.0,
            height: 1.0,
            time_stamp: 1500.0,
            ..Default::default()
        }
    }

    #[test]
    fn hovering_pen_buttons_wake_a_frame_without_a_mouse_event() {
        for kind in ["pointerdown", "pointermove"] {
            for buttons in [2, 4, 32] {
                let mut p = pointer(kind, "pen");
                p.buttons = buttons;
                p.button = match buttons {
                    2 => 2,
                    4 => 1,
                    _ => 5,
                };
                p.pressure = 0.0;
                let mut frame = PointerFrame::default();
                assert!(note(&mut frame, convert(&p, &[], &[], CANVAS, true).unwrap()));
                let mut pointers = solidcraft_ui_egui::input_sources::Pointers::default();
                pointers.begin_frame(frame, &[]);
                let caps = pointers.pen_caps();
                assert!(caps.pen && caps.hover);
                assert_eq!((caps.barrel, caps.side, caps.eraser), (buttons == 2, buttons == 4, buttons == 32));
                assert!(!pointers.pen_reading().unwrap().touching());
            }
        }
        let mut frame = PointerFrame::default();
        assert!(!note(&mut frame, convert(&pointer("pointermove", "pen"), &[], &[], CANVAS, false).unwrap()));
        assert!(frame.events.is_empty());
        assert!(!note(&mut frame, convert(&pointer("pointermove", "mouse"), &[], &[], CANVAS, true).unwrap()));
    }

    /// An Apple Pencil `pointermove` as Safari reports it: pressure, both tilts, the angles,
    /// coalesced samples, all kept and put in canvas points at the UI zoom.
    #[test]
    fn a_pen_event_keeps_its_detail() {
        let mut p = pointer("pointermove", "pen");
        p.pressure = 0.73;
        p.tangential_pressure = -0.25;
        p.tilt_x = 30.0;
        p.tilt_y = -15.0;
        p.twist = 90.0;
        p.altitude = Some(1.0);
        p.azimuth = Some(2.5);
        let mut earlier = p.clone();
        earlier.client = (100.0, 210.0);
        let e = convert(&p, &[earlier.clone(), earlier], &[p.clone()], CANVAS, true).unwrap();
        assert_eq!(e.source, Source::Pen);
        assert_eq!(e.phase, Phase::Move);
        assert_eq!((e.id, e.is_primary, e.buttons, e.button), (3, true, 1, None));
        assert_eq!(e.sample.pos, Pos2::new(50.0, 100.0));
        assert_eq!(e.sample.time, 1.5);
        assert_eq!(e.sample.pressure, Some(0.73));
        assert_eq!(e.sample.tangential_pressure, Some(-0.25));
        assert_eq!(e.sample.tilt, Tilt { x: Some(30.0), y: Some(-15.0), altitude: Some(1.0), azimuth: Some(2.5) });
        assert_eq!(e.sample.twist, Some(90.0));
        assert_eq!(e.sample.contact, None, "a 1x1 pen contact is the browser's default, not a reading");
        assert_eq!(e.coalesced.len(), 2);
        assert_eq!(e.coalesced[0].pos, Pos2::new(45.0, 95.0));
        assert_eq!(e.predicted.len(), 1);
    }

    /// A finger keeps its contact size and pressure; a mouse has neither, nor tilt.
    #[test]
    fn touch_and_mouse_keep_what_they_have() {
        let mut finger = pointer("pointerdown", "touch");
        finger.width = 40.0;
        finger.height = 30.0;
        finger.tilt_x = 12.0;
        let e = convert(&finger, &[], &[], CANVAS, true).unwrap();
        assert_eq!((e.source, e.phase, e.button), (Source::Touch, Phase::Down, Some(0)));
        assert_eq!(e.sample.contact, Some(Vec2::new(20.0, 15.0)));
        assert_eq!(e.sample.pressure, Some(0.5));
        assert_eq!(e.sample.tilt, Tilt::default());
        let e = convert(&pointer("pointerup", "mouse"), &[], &[], CANVAS, true).unwrap();
        assert_eq!((e.source, e.phase), (Source::Mouse, Phase::Up));
        assert_eq!((e.sample.pressure, e.sample.contact, e.sample.twist), (None, None, None));
    }

    /// The pen's eraser (its end or its button), an unknown pointer type, and every phase.
    #[test]
    fn sources_and_phases() {
        let mut eraser = pointer("pointerdown", "pen");
        eraser.buttons = 32;
        eraser.button = 5;
        assert_eq!(source(&eraser), Source::Eraser);
        eraser.buttons = 33;
        eraser.button = -1;
        assert_eq!(source(&eraser), Source::Eraser);
        assert_eq!(source(&pointer("pointerdown", "")), Source::Unknown);
        assert_eq!(source(&pointer("pointerdown", "joystick")), Source::Unknown);
        for (kind, phase) in [
            ("pointerdown", Phase::Down),
            ("pointermove", Phase::Move),
            ("pointerup", Phase::Up),
            ("pointercancel", Phase::Cancel),
            ("pointerover", Phase::Enter),
            ("pointerleave", Phase::Leave),
        ] {
            assert_eq!(convert(&pointer(kind, "pen"), &[], &[], CANVAS, true).map(|e| e.phase), Some(phase));
        }
        assert!(convert(&pointer("gotpointercapture", "pen"), &[], &[], CANVAS, true).is_none());
        // A lost capture cancels a contact only while it still holds a button.
        let mut lost = pointer("lostpointercapture", "pen");
        lost.buttons = 0;
        assert!(convert(&lost, &[], &[], CANVAS, true).is_none(), "the one after every pointerup");
        lost.buttons = 4;
        assert_eq!(convert(&lost, &[], &[], CANVAS, true).map(|e| e.phase), Some(Phase::Cancel));
        assert_eq!(touch_source(Some("stylus")), Some(Source::Pen));
        assert_eq!(touch_source(Some("direct")), Some(Source::Touch));
        assert_eq!(touch_source(Some("other")), None);
        assert_eq!(touch_source(None), None);
    }

    #[test]
    fn an_end_with_no_position_cancels_the_contact() {
        use solidcraft_ui_egui::input_sources::Pointers;
        for kind in ["pointerup", "pointercancel"] {
            for client in [(f64::NAN, 0.0), (0.0, f64::INFINITY), (1.0e300, 0.0)] {
                let mut pointers = Pointers::default();
                let mut frame = PointerFrame::default();
                note(&mut frame, convert(&pointer("pointerdown", "pen"), &[], &[], CANVAS, true).unwrap());
                pointers.begin_frame(frame, &[]);
                assert!(pointers.pen_down());
                let mut up = pointer(kind, "pen");
                up.client = client;
                up.buttons = 0;
                let end = convert(&up, &[], &[], CANVAS, false).unwrap();
                assert_eq!(end.phase, Phase::Cancel);
                let mut frame = PointerFrame::default();
                note(&mut frame, end);
                let taps = pointers.begin_frame(frame, &[]);
                assert!(!pointers.pen_down());
                assert!(pointers.contacts().is_empty());
                assert_eq!(taps.pen_release, None);
            }
        }
    }

    /// Hostile numbers: a position that is not a number drops the event, a zero or broken zoom
    /// counts as 1, and wild readings are clamped; events off the canvas count only as an end.
    #[test]
    fn hostile_events_are_dropped_or_clamped() {
        let mut p = pointer("pointermove", "pen");
        p.client = (f64::NAN, 0.0);
        assert!(convert(&p, &[], &[], CANVAS, true).is_none());
        p.client = (1.0e300, 0.0);
        assert!(convert(&p, &[], &[], CANVAS, true).is_none());
        let mut p = pointer("pointerdown", "pen");
        p.pressure = 9.0;
        p.tilt_x = f64::INFINITY;
        p.twist = -30.0;
        p.button = 999;
        let e = convert(&p, &[], &[], Canvas { origin: (0.0, 0.0), zoom: 0.0 }, true).unwrap();
        assert_eq!(e.sample.pos, Pos2::new(110.0, 220.0));
        assert_eq!(e.sample.pressure, Some(1.0));
        assert_eq!(e.sample.tilt.x, None);
        assert_eq!(e.sample.twist, Some(330.0));
        assert_eq!(e.button, None);
        let many = vec![pointer("pointermove", "pen"); 1000];
        let e = convert(&pointer("pointermove", "pen"), &many, &many, CANVAS, true).unwrap();
        assert_eq!(e.coalesced.len(), solidcraft_ui_egui::input_sources::MAX_SAMPLES);
        assert_eq!(e.predicted.len(), solidcraft_ui_egui::input_sources::MAX_PREDICTED);

        let mut frame = PointerFrame::default();
        note(&mut frame, convert(&pointer("pointermove", "mouse"), &[], &[], CANVAS, false).unwrap());
        note(&mut frame, convert(&pointer("pointerdown", "touch"), &[], &[], CANVAS, false).unwrap());
        assert!(frame.events.is_empty(), "motion and presses off the canvas are not the app's");
        note(&mut frame, convert(&pointer("pointerup", "pen"), &[], &[], CANVAS, false).unwrap());
        assert_eq!(frame.events.len(), 1, "a contact's end is heard wherever it happens");
    }
}
