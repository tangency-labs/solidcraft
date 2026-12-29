//! The main window's mouse and pen events on X11, read through XInput2 with the device that made
//! each one, for the app's raw input stream (`solidcraft_ui_egui::input_sources`,
//! docs/input-sources.md).
//!
//! winit only sees the master pointer, where a pen and a mouse are one device, so on X11 a pen
//! moved the mouse. This opens a connection of its own and selects motion and buttons on the
//! window for each slave pointer device, which carry the device's id and its axes: pressure and
//! tilt for a pen. winit selects the master's buttons; X allows one client per device to select
//! button presses, so each slave is its own device here and winit's input is left as it is.
//! egui still gets its pointer from winit, as the web app's egui gets the browser's mouse events
//! for a pen.
//!
//! Hover follows the web's `pointerover` and `pointerleave`: a pen's first event over the window
//! comes after an Enter, and it gets a Leave when it moves off the window (the master pointer's
//! Leave, which names the device that caused it), or on Xorg when it goes out of range above it
//! (XInput 1's ProximityOut; XInput 2 has no proximity events). XWayland gives a pen no proximity
//! class and sends nothing when it goes out of range or moves onto a Wayland window (most windows
//! on KDE and GNOME), so there a pen only leaves by moving onto another X11 window, or when the
//! mouse takes the cursor away. A thread waits on the connection and wakes the app for each event,
//! so a pen taken out of range over an idle window still ends its hover.
//! X has one cursor for the mouse and the pen: when the mouse takes it off the window, a pen still
//! in range leaves too, since X sends the pen's events, its ProximityOut included, to whatever
//! window the cursor is over now.
//!
//! Which device is a pen comes from what X says about it: its XInput device type (`TABLET`,
//! `STYLUS`, `ERASER`) or an absolute `Abs Pressure` axis, never its name. A device X calls a
//! touchpad (`TOUCHPAD`, or `TOUCH` for a tablet's finger surface) stays the mouse, pressure axis or
//! not. Touchscreens are left to winit's touch events.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use x11rb::protocol::Event;

use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, Source};

/// The mouse's id in the stream, the same as winit's mouse (`winit_pointers`).
const MOUSE: i64 = -1;
/// Pens are ids from here up, by X device id, apart from touch ids.
const PEN_IDS: i64 = 1 << 40;

/// One axis of a device: its number in the event's axes and its range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub number: u16,
    pub min: f64,
    pub max: f64,
}

/// What a slave pointer device is, from what X reports about it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Device {
    pub source: Source,
    pub pressure: Option<Axis>,
    pub tilt_x: Option<Axis>,
    pub tilt_y: Option<Axis>,
}

/// One valuator as XIQueryDevice reports it, with its label's name.
pub struct Valuator<'a> {
    pub label: &'a str,
    pub axis: Axis,
    pub absolute: bool,
}

/// A device from its XInput type name and its axes; `None` for a touchscreen, whose touches winit
/// reads.
pub fn classify(type_name: Option<&str>, valuators: &[Valuator], direct_touch: bool) -> Option<Device> {
    if direct_touch {
        return None;
    }
    let axis = |label: &str| valuators.iter().find(|v| v.label == label && v.absolute).map(|v| v.axis);
    let pressure = axis("Abs Pressure");
    let source = match type_name {
        Some("ERASER") => Source::Eraser,
        Some("TABLET" | "STYLUS") => Source::Pen,
        // A touchpad or a tablet's finger surface reports pressure too; it stays the mouse.
        Some("TOUCHPAD" | "TOUCH") => Source::Mouse,
        _ if pressure.is_some() => Source::Pen,
        _ => Source::Mouse,
    };
    if source == Source::Mouse {
        return Some(Device { source, pressure: None, tilt_x: None, tilt_y: None });
    }
    Some(Device { source, pressure, tilt_x: axis("Abs Tilt X"), tilt_y: axis("Abs Tilt Y") })
}

/// What happened in one XInput2 device event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Motion,
    Press,
    Release,
    /// The pointer came over the window.
    Enter,
    /// It moved off the window, or out of range above it.
    Leave,
}

/// One XInput2 device event, as plain data (so the mapping is testable without an X server).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct XEvent {
    pub device: u16,
    pub kind: Option<Kind>,
    /// The button that changed, X's numbering (1 left or the pen's tip, 2 middle, 3 right, 4 to 7
    /// scrolling, 8 back, 9 forward).
    pub detail: u32,
    /// In the window, physical pixels.
    pub x: f64,
    pub y: f64,
    /// The buttons held before this event, X's `button_mask` (bit n: button n).
    pub held: u32,
    /// The axes this event carries: (number, value).
    pub axes: Vec<(u16, f64)>,
    /// The server's time, milliseconds.
    pub time: u32,
    /// Made up by X for a touch or a scroll; not the device's own.
    pub emulated: bool,
}

/// An X button's bit in a web `buttons` bitmask and its web `button` number; `None` for the
/// scroll buttons and any further button.
fn button_bits(x_button: u32) -> Option<(u16, u8)> {
    Some(match x_button {
        1 => (1, 0),
        2 => (4, 1),
        3 => (2, 2),
        8 => (8, 3),
        9 => (16, 4),
        _ => return None,
    })
}

/// X's held-button mask as a web `buttons` bitmask.
fn held_bits(held: u32) -> u16 {
    (1..32).filter(|b| held & (1 << b) != 0).filter_map(button_bits).fold(0, |bits, (bit, _)| bits | bit)
}

/// An axis value as 0..=1 of its range; `None` for an empty range.
fn normalized(value: f64, axis: Axis) -> Option<f32> {
    let span = axis.max - axis.min;
    (span > 0.0).then(|| ((value - axis.min) / span) as f32)
}

/// The stream's event for one device event; `None` for one it doesn't take (an emulated or
/// scroll event, an unusable position).
pub fn to_event(device: &Device, e: &XEvent, pixels_per_point: f32, time: f64) -> Option<PointerEvent> {
    if e.emulated {
        return None;
    }
    let kind = e.kind?;
    let pos = egui::pos2(e.x as f32, e.y as f32) / pixels_per_point;
    if !(pixels_per_point.is_finite() && pixels_per_point > 0.0 && pos.is_finite()) {
        return None;
    }
    let mut buttons = held_bits(e.held);
    let (phase, button) = match kind {
        Kind::Motion => (Phase::Move, None),
        Kind::Enter => (Phase::Enter, None),
        Kind::Leave => (Phase::Leave, None),
        Kind::Press | Kind::Release => {
            let (bit, number) = button_bits(e.detail)?;
            if kind == Kind::Press {
                buttons |= bit;
                (Phase::Down, Some(number))
            } else {
                buttons &= !bit;
                (Phase::Up, Some(number))
            }
        }
    };
    let id = if device.source == Source::Mouse { MOUSE } else { PEN_IDS + i64::from(e.device) };
    let mut event = PointerEvent { buttons, button, ..PointerEvent::new(device.source, id, phase, pos, time) };
    let value = |axis: Option<Axis>| axis.and_then(|a| e.axes.iter().find(|(n, _)| *n == a.number).map(|(_, v)| (*v, a)));
    event.sample.pressure = value(device.pressure).and_then(|(v, a)| normalized(v, a));
    // shortcut: X's tablet drivers (libinput, wacom, XWayland) report tilt in degrees; read the
    // axis resolution if a driver turns up that doesn't.
    event.sample.tilt.x = value(device.tilt_x).map(|(v, _)| v as f32);
    event.sample.tilt.y = value(device.tilt_y).map(|(v, _)| v as f32);
    Some(event)
}

/// Which pens are over the window, with their source (pen or eraser), so each one's Enter and
/// Leave come once, as the web's `pointerover` and `pointerleave` do. The mouse's pass through as
/// X sends them.
#[derive(Default)]
pub struct Over(HashMap<i64, Source>);

impl Over {
    /// One event, as the events to send: an Enter goes first when a pen wasn't over the window
    /// yet, and a pen's Enter or Leave only goes when it changes that. The mouse's Leave takes
    /// every pen still over the window with it, first.
    pub fn track(&mut self, e: PointerEvent, out: &mut Vec<PointerEvent>) {
        if !e.is_pen() {
            if e.phase == Phase::Leave {
                let mut pens: Vec<_> = self.0.drain().collect();
                pens.sort_unstable_by_key(|(id, _)| *id);
                for (id, source) in pens {
                    out.push(PointerEvent::new(source, id, Phase::Leave, e.sample.pos, e.sample.time));
                }
            }
            out.push(e);
            return;
        }
        match e.phase {
            Phase::Leave => {
                if self.0.remove(&e.id).is_some() {
                    out.push(e);
                }
            }
            Phase::Enter => {
                if self.0.insert(e.id, e.source).is_none() {
                    out.push(e);
                }
            }
            _ => {
                if self.0.insert(e.id, e.source).is_none() {
                    out.push(PointerEvent { phase: Phase::Enter, button: None, ..e.clone() });
                }
                out.push(e);
            }
        }
    }
}

/// X server milliseconds on the stream's clock: the first event fixes the offset.
#[derive(Default)]
pub struct Clock {
    first: Option<(u32, f64)>,
}

impl Clock {
    pub fn seconds(&mut self, server_ms: u32, now: f64) -> f64 {
        let (ms, at) = *self.first.get_or_insert((server_ms, now));
        at + f64::from(server_ms.wrapping_sub(ms)) / 1000.0
    }
}

/// The window's XInput2 events from a connection of its own.
pub struct Reader {
    conn: Arc<x11rb::rust_connection::RustConnection>,
    /// The connection's events, as the waiting thread reads them.
    events: Receiver<Event>,
    window: u32,
    devices: HashMap<u16, Device>,
    clock: Clock,
    over: Over,
}

/// The reader's error: X said no or the connection broke. The stream then reads winit as before.
type Failed = Box<dyn std::error::Error>;

impl Reader {
    /// Read the pointer devices of an X11 window; `Ok(None)` when it isn't one (native Wayland).
    /// `wake` is called from another thread when X has sent events.
    pub fn open(window: &dyn raw_window_handle::HasWindowHandle, wake: impl Fn() + Send + 'static) -> Result<Option<Self>, Failed> {
        use raw_window_handle::RawWindowHandle;
        use x11rb::connection::Connection;
        use x11rb::protocol::xinput::{ConnectionExt, EventMask, XIEventMask};

        let window = match window.window_handle()?.as_raw() {
            RawWindowHandle::Xlib(h) => u32::try_from(h.window)?,
            RawWindowHandle::Xcb(h) => h.window.get(),
            _ => return Ok(None),
        };
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots.get(screen).ok_or("no X11 screen")?.root;
        // 2.2 is what winit asks for; this connection must ask too before any XInput2 request.
        conn.xinput_xi_query_version(2, 2)?.reply()?;
        // Devices plugged in later (a pen's eraser often appears on first use) are selected then.
        conn.xinput_xi_select_events(root, &[EventMask { deviceid: 0, mask: vec![XIEventMask::HIERARCHY] }])?.check()?;
        let conn = Arc::new(conn);
        let waiting = Arc::clone(&conn);
        // The thread ends when the connection breaks; `poll` then reports it.
        let events = forward(move || waiting.wait_for_event().ok(), wake)?;
        let mut reader = Reader { conn, events, window, devices: HashMap::new(), clock: Clock::default(), over: Over::default() };
        reader.select_devices()?;
        Ok(Some(reader))
    }

    /// Learn every slave pointer device and select its motion and buttons on the window, the
    /// master pointer's Enter and Leave, and each pen's ProximityOut.
    fn select_devices(&mut self) -> Result<(), Failed> {
        use x11rb::protocol::xinput::{ConnectionExt, DeviceClassData, DeviceType, EventMask, ValuatorMode, XIEventMask};
        use x11rb::protocol::xproto::ConnectionExt as _;

        // XInput 1 keeps each device's type (`TABLET`, `ERASER`, ...); XInput 2 doesn't.
        let types: HashMap<u16, u32> =
            self.conn.xinput_list_input_devices()?.reply()?.devices.iter().map(|d| (u16::from(d.device_id), d.device_type)).collect();
        let mut names: HashMap<u32, String> = HashMap::new();
        let mut atom_name = |conn: &x11rb::rust_connection::RustConnection, atom: u32| -> Result<String, Failed> {
            if let Some(name) = names.get(&atom) {
                return Ok(name.clone());
            }
            let name = if atom == 0 { String::new() } else { String::from_utf8_lossy(&conn.get_atom_name(atom)?.reply()?.name).into_owned() };
            names.insert(atom, name.clone());
            Ok(name)
        };
        // XIAllMasterDevices: Enter and Leave name the slave that caused them. Only button presses
        // and touches are one client's per device, so winit's selection stays as it is.
        let mut masks = vec![EventMask { deviceid: 1, mask: vec![XIEventMask::ENTER | XIEventMask::LEAVE] }];
        let mut proximity = Vec::new();
        self.devices.clear();
        for info in self.conn.xinput_xi_query_device(0u16)?.reply()?.infos {
            // A crossing X makes without a slave (a window mapped under the pointer) names the
            // master: that one is the mouse's.
            if info.type_ == DeviceType::MASTER_POINTER {
                self.devices.insert(info.deviceid, Device { source: Source::Mouse, pressure: None, tilt_x: None, tilt_y: None });
                continue;
            }
            if !(info.type_ == DeviceType::SLAVE_POINTER && info.enabled) {
                continue;
            }
            let mut labels = Vec::new();
            let mut direct_touch = false;
            for class in &info.classes {
                match &class.data {
                    DeviceClassData::Valuator(v) => {
                        let fp = |f: x11rb::protocol::xinput::Fp3232| f64::from(f.integral) + f64::from(f.frac) / 4_294_967_296.0;
                        labels.push((
                            atom_name(&self.conn, v.label)?,
                            Axis { number: v.number, min: fp(v.min), max: fp(v.max) },
                            v.mode == ValuatorMode::ABSOLUTE,
                        ));
                    }
                    DeviceClassData::Touch(t) => direct_touch |= t.mode == x11rb::protocol::xinput::TouchMode::DIRECT,
                    _ => {}
                }
            }
            let type_name = match types.get(&info.deviceid) {
                Some(&atom) => Some(atom_name(&self.conn, atom)?),
                None => None,
            };
            let valuators: Vec<Valuator> =
                labels.iter().map(|(label, axis, absolute)| Valuator { label, axis: *axis, absolute: *absolute }).collect();
            if let Some(device) = classify(type_name.as_deref(), &valuators, direct_touch) {
                if device.source != Source::Mouse {
                    proximity.extend(self.proximity_out(info.deviceid));
                }
                self.devices.insert(info.deviceid, device);
                masks.push(EventMask {
                    deviceid: info.deviceid,
                    mask: vec![XIEventMask::MOTION | XIEventMask::BUTTON_PRESS | XIEventMask::BUTTON_RELEASE],
                });
            }
        }
        self.conn.xinput_xi_select_events(self.window, &masks)?.check()?;
        if !proximity.is_empty() {
            self.conn.xinput_select_extension_event(self.window, &proximity)?.check()?;
        }
        Ok(())
    }

    /// XInput 1's event class for a device's ProximityOut; `None` when the device has no
    /// proximity, as every XWayland pen (its pen then leaves only by moving onto another X11 window).
    fn proximity_out(&self, device: u16) -> Option<u32> {
        use x11rb::protocol::xinput::{ConnectionExt, InputClass};

        let id = u8::try_from(device).ok()?;
        let reply = self.conn.xinput_open_device(id).ok()?.reply().ok()?;
        let class = reply.class_info.iter().find(|c| c.class_id == InputClass::PROXIMITY)?;
        // ProximityIn is the class's base, ProximityOut the next.
        Some((u32::from(id) << 8) | u32::from(class.event_type_base.wrapping_add(1)))
    }

    /// The events X has sent since the last call, as stream events.
    pub fn poll(&mut self, pixels_per_point: f32, now: f64, out: &mut Vec<PointerEvent>) -> Result<(), Failed> {
        // Bounded: a flood is read over several frames.
        for _ in 0..4096 {
            let event = match self.events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err("the X connection closed".into()),
            };
            if let Event::XinputHierarchy(_) = event {
                self.select_devices()?;
                continue;
            }
            let Some(e) = x_event(&event) else { continue };
            let Some(device) = self.devices.get(&e.device) else { continue };
            let time = self.clock.seconds(e.time, now);
            if let Some(event) = to_event(device, &e, pixels_per_point, time) {
                self.over.track(event, out);
            }
        }
        Ok(())
    }
}

/// Hand each value `next` gives to the returned receiver from a thread of its own, calling `wake`
/// after each; the thread ends when `next` gives `None` or the receiver is gone.
fn forward<E: Send + 'static>(
    mut next: impl FnMut() -> Option<E> + Send + 'static,
    wake: impl Fn() + Send + 'static,
) -> std::io::Result<Receiver<E>> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("x11 pointers".into()).spawn(move || {
        while let Some(e) = next() {
            if send.send(e).is_err() {
                break;
            }
            wake();
        }
    })?;
    Ok(receive)
}

/// One X event as a device event, if it is one the stream takes.
fn x_event(event: &Event) -> Option<XEvent> {
    use x11rb::protocol::xinput::{ButtonPressEvent, EnterEvent, NotifyDetail, PointerEventFlags};

    let plain = |e: &ButtonPressEvent, kind: Kind| XEvent {
        device: e.deviceid,
        kind: Some(kind),
        detail: e.detail,
        x: f64::from(e.event_x) / 65536.0,
        y: f64::from(e.event_y) / 65536.0,
        held: e.button_mask.first().copied().unwrap_or(0),
        axes: axes(&e.valuator_mask, &e.axisvalues),
        time: e.time,
        emulated: e.flags.contains(PointerEventFlags::POINTER_EMULATED),
    };
    // The master's crossing, by the slave that caused it; one into or out of a child window
    // isn't one of the window's.
    let crossing = |e: &EnterEvent, kind: Kind| {
        (e.detail != NotifyDetail::INFERIOR).then(|| XEvent {
            device: e.sourceid,
            kind: Some(kind),
            x: f64::from(e.event_x) / 65536.0,
            y: f64::from(e.event_y) / 65536.0,
            held: e.buttons.first().copied().unwrap_or(0),
            time: e.time,
            ..XEvent::default()
        })
    };
    match event {
        Event::XinputMotion(e) => Some(plain(e, Kind::Motion)),
        Event::XinputButtonPress(e) => Some(plain(e, Kind::Press)),
        Event::XinputButtonRelease(e) => Some(plain(e, Kind::Release)),
        Event::XinputEnter(e) => crossing(e, Kind::Enter),
        Event::XinputLeave(e) => crossing(e, Kind::Leave),
        // The top bit says more events follow; the rest is the device.
        Event::XinputProximityOut(e) => Some(XEvent {
            device: u16::from(e.device_id & 0x7f),
            kind: Some(Kind::Leave),
            x: f64::from(e.event_x),
            y: f64::from(e.event_y),
            time: e.time,
            ..XEvent::default()
        }),
        _ => None,
    }
}

/// An event's axes as (number, value): the mask's set bits, in order, with the values sent.
fn axes(mask: &[u32], values: &[x11rb::protocol::xinput::Fp3232]) -> Vec<(u16, f64)> {
    let numbers = mask.iter().enumerate().flat_map(|(word, bits)| (0..32).filter(move |b| bits & (1 << b) != 0).map(move |b| word * 32 + b));
    numbers.zip(values).filter_map(|(n, v)| Some((u16::try_from(n).ok()?, f64::from(v.integral) + f64::from(v.frac) / 4_294_967_296.0))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(number: u16, min: f64, max: f64) -> Axis {
        Axis { number, min, max }
    }

    fn pen() -> Device {
        classify(
            Some("TABLET"),
            &[
                Valuator { label: "Abs Pressure", axis: axis(2, 0.0, 65535.0), absolute: true },
                Valuator { label: "Abs Tilt X", axis: axis(3, -64.0, 63.0), absolute: true },
                Valuator { label: "Abs Tilt Y", axis: axis(4, -64.0, 63.0), absolute: true },
            ],
            false,
        )
        .unwrap()
    }

    /// A device is a pen when X's device type says so, or when it has an absolute pressure axis and
    /// X doesn't call it a touchpad; an eraser device is the eraser, a touchscreen is left to winit, and anything else is a mouse.
    #[test]
    fn devices_are_what_x_says_they_are() {
        let pressure = [Valuator { label: "Abs Pressure", axis: axis(2, 0.0, 1.0), absolute: true }];
        assert_eq!(pen().source, Source::Pen);
        assert_eq!(classify(Some("STYLUS"), &[], false).unwrap().source, Source::Pen);
        assert_eq!(classify(Some("ERASER"), &[], false).unwrap().source, Source::Eraser);
        assert_eq!(classify(None, &pressure, false).unwrap().source, Source::Pen);
        assert_eq!(classify(Some("MOUSE"), &[], false).unwrap().source, Source::Mouse);
        assert_eq!(classify(Some("TOUCHPAD"), &[], false).unwrap().source, Source::Mouse);
        assert_eq!(classify(Some("TOUCHPAD"), &pressure, false).unwrap().source, Source::Mouse);
        assert_eq!(classify(Some("TOUCH"), &pressure, false).unwrap().source, Source::Mouse);
        let relative = [Valuator { label: "Abs Pressure", axis: axis(2, 0.0, 1.0), absolute: false }];
        assert_eq!(classify(None, &relative, false).unwrap().source, Source::Mouse);
        assert_eq!(classify(Some("TOUCHSCREEN"), &pressure, true), None);
    }

    /// A pen's tip press is the primary button with its pressure and tilt, in points, with its own
    /// id; the barrel button (X's 2) and the held buttons map to the web's numbers.
    #[test]
    fn a_pen_press_keeps_pressure_tilt_and_buttons() {
        let press = XEvent {
            device: 12,
            kind: Some(Kind::Press),
            detail: 1,
            x: 200.0,
            y: 100.0,
            axes: vec![(2, 32767.5), (3, -30.0), (4, 12.0)],
            time: 5,
            ..XEvent::default()
        };
        let e = to_event(&pen(), &press, 2.0, 1.5).unwrap();
        assert_eq!((e.source, e.id, e.phase, e.buttons, e.button), (Source::Pen, PEN_IDS + 12, Phase::Down, 1, Some(0)));
        assert_eq!(e.sample.pos, egui::pos2(100.0, 50.0));
        assert_eq!(e.sample.pressure, Some(0.5));
        assert_eq!((e.sample.tilt.x, e.sample.tilt.y), (Some(-30.0), Some(12.0)));
        assert_eq!(e.sample.tilt.altitude, None, "not derived");
        assert_eq!(e.sample.time, 1.5);
        let barrel = XEvent { kind: Some(Kind::Press), detail: 2, held: 1 << 1, ..press.clone() };
        let e = to_event(&pen(), &barrel, 1.0, 0.0).unwrap();
        assert_eq!((e.buttons, e.button), (5, Some(1)));
        let lift = XEvent { kind: Some(Kind::Release), detail: 1, held: 1 << 1, axes: vec![], ..press };
        let e = to_event(&pen(), &lift, 1.0, 0.0).unwrap();
        assert_eq!((e.phase, e.buttons, e.sample.pressure), (Phase::Up, 0, None));
    }

    /// The mouse keeps the stream's mouse id; scrolling, emulated events and unusable positions
    /// or scales give no event.
    #[test]
    fn mouse_scroll_and_hostile_values() {
        let mouse = classify(Some("MOUSE"), &[], false).unwrap();
        let moved = XEvent { device: 9, kind: Some(Kind::Motion), x: 10.0, y: 20.0, held: 1 << 3, ..XEvent::default() };
        let e = to_event(&mouse, &moved, 1.0, 0.0).unwrap();
        assert_eq!((e.source, e.id, e.phase, e.buttons, e.sample.pressure), (Source::Mouse, MOUSE, Phase::Move, 2, None));
        assert_eq!(to_event(&mouse, &XEvent { kind: Some(Kind::Press), detail: 4, ..moved.clone() }, 1.0, 0.0), None);
        assert_eq!(to_event(&mouse, &XEvent { emulated: true, ..moved.clone() }, 1.0, 0.0), None);
        assert_eq!(to_event(&mouse, &XEvent { x: f64::NAN, ..moved.clone() }, 1.0, 0.0), None);
        assert_eq!(to_event(&mouse, &moved, 0.0, 0.0), None);
        let flat = Device { pressure: Some(axis(2, 1.0, 1.0)), ..pen() };
        assert_eq!(to_event(&flat, &XEvent { axes: vec![(2, 1.0)], ..moved }, 1.0, 0.0).unwrap().sample.pressure, None);
    }

    /// Crossings keep their device: a pen's Enter and Leave are the pen's, a mouse's the mouse's.
    #[test]
    fn crossings_keep_their_device() {
        let leave = XEvent { device: 12, kind: Some(Kind::Leave), x: 4.0, y: 6.0, held: 1 << 3, ..XEvent::default() };
        let e = to_event(&pen(), &leave, 2.0, 0.0).unwrap();
        assert_eq!((e.source, e.phase, e.buttons, e.button), (Source::Pen, Phase::Leave, 2, None));
        assert_eq!(e.sample.pos, egui::pos2(2.0, 3.0));
        let mouse = classify(Some("MOUSE"), &[], false).unwrap();
        let e = to_event(&mouse, &XEvent { kind: Some(Kind::Enter), ..leave }, 1.0, 0.0).unwrap();
        assert_eq!((e.source, e.id, e.phase), (Source::Mouse, MOUSE, Phase::Enter));
    }

    /// A pen comes over the window once: its first event brings an Enter, X's own Enter after
    /// that brings nothing, and each Leave (off the window, out of range) goes once. Its hover
    /// moves and a barrel press while hovering keep it over; the mouse passes through.
    #[test]
    fn a_pen_enters_and_leaves_once() {
        let at = egui::pos2(1.0, 1.0);
        let pen = |phase| PointerEvent::new(Source::Pen, PEN_IDS + 12, phase, at, 0.0);
        let mut over = Over::default();
        let mut out = Vec::new();
        for phase in [Phase::Move, Phase::Enter, Phase::Move, Phase::Down, Phase::Leave, Phase::Leave, Phase::Enter, Phase::Leave] {
            over.track(pen(phase), &mut out);
        }
        let phases: Vec<_> = out.iter().map(|e| e.phase).collect();
        assert_eq!(phases, [Phase::Enter, Phase::Move, Phase::Move, Phase::Down, Phase::Leave, Phase::Enter, Phase::Leave]);
        assert_eq!(out[0].button, None);
        out.clear();
        over.track(PointerEvent::new(Source::Mouse, MOUSE, Phase::Leave, at, 0.0), &mut out);
        assert_eq!(out.len(), 1, "the mouse's Leave goes as X sent it");
    }

    /// A pen hovers, then the mouse takes the cursor off the window (seen on Xorg with a uinput
    /// tablet): X sends the pen's ProximityOut to the window under the cursor now, not this one,
    /// so the mouse's Leave is the pen's Leave too. Back over the window it enters again.
    #[test]
    fn the_mouse_taking_the_cursor_away_ends_a_pens_hover() {
        let mouse = classify(Some("MOUSE"), &[], false).unwrap();
        let eraser = Device { source: Source::Eraser, ..pen() };
        let hover = |device| XEvent { device, kind: Some(Kind::Motion), x: 4.0, y: 6.0, ..XEvent::default() };
        let mouse_leave = XEvent { device: 4, kind: Some(Kind::Leave), x: 2558.0, y: 799.0, time: 9, ..XEvent::default() };
        let mut over = Over::default();
        let mut out = Vec::new();
        over.track(to_event(&pen(), &hover(12), 1.0, 0.0).unwrap(), &mut out);
        over.track(to_event(&eraser, &hover(13), 1.0, 0.0).unwrap(), &mut out);
        out.clear();
        over.track(to_event(&mouse, &mouse_leave, 2.0, 1.0).unwrap(), &mut out);
        let left: Vec<_> = out.iter().map(|e| (e.source, e.id, e.phase, e.sample.pos)).collect();
        let at = egui::pos2(1279.0, 399.5);
        assert_eq!(
            left,
            [
                (Source::Pen, PEN_IDS + 12, Phase::Leave, at),
                (Source::Eraser, PEN_IDS + 13, Phase::Leave, at),
                (Source::Mouse, MOUSE, Phase::Leave, at)
            ]
        );
        out.clear();
        // A late ProximityOut for the pen that already left adds nothing.
        over.track(to_event(&pen(), &XEvent { kind: Some(Kind::Leave), ..hover(12) }, 1.0, 2.0).unwrap(), &mut out);
        assert!(out.is_empty());
        over.track(to_event(&pen(), &hover(12), 1.0, 3.0).unwrap(), &mut out);
        assert_eq!(out.iter().map(|e| e.phase).collect::<Vec<_>>(), [Phase::Enter, Phase::Move]);
    }

    /// A pen taken out of range over an idle window: the waiting thread wakes the app, and the
    /// ProximityOut it read becomes the pen's Leave with no other event.
    #[test]
    fn out_of_range_wakes_the_app_and_leaves() {
        use x11rb::protocol::xinput::ProximityOutEvent;
        let (woke, wakes) = std::sync::mpsc::channel();
        let mut queued =
            vec![Event::XinputProximityOut(ProximityOutEvent { device_id: 12, event_x: 4, event_y: 6, ..Default::default() })].into_iter();
        let events = forward(
            move || queued.next(),
            move || {
                woke.send(()).ok();
            },
        )
        .unwrap();
        wakes.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        let e = x_event(&events.recv().unwrap()).unwrap();
        assert_eq!((e.device, e.kind), (12, Some(Kind::Leave)));
        let mut over = Over::default();
        let mut out = Vec::new();
        let hover = XEvent { device: 12, kind: Some(Kind::Motion), x: 4.0, y: 6.0, ..XEvent::default() };
        for e in [hover, e] {
            over.track(to_event(&pen(), &e, 1.0, 0.0).unwrap(), &mut out);
        }
        let phases: Vec<_> = out.iter().map(|e| e.phase).collect();
        assert_eq!(phases, [Phase::Enter, Phase::Move, Phase::Leave]);
        assert!(events.recv().is_err(), "the thread ends with its source");
    }

    /// A pen as XWayland reports it: no XInput type, the pressure and tilt axes, and no proximity
    /// class. It is still a pen, and with no ProximityOut it stays over the window until it moves
    /// onto another X11 window.
    #[test]
    fn an_xwayland_pen_leaves_only_by_moving_off() {
        let xwayland = classify(
            None,
            &[
                Valuator { label: "Abs X", axis: axis(0, 0.0, 65535.0), absolute: true },
                Valuator { label: "Abs Y", axis: axis(1, 0.0, 65535.0), absolute: true },
                Valuator { label: "Abs Pressure", axis: axis(2, 0.0, 65535.0), absolute: true },
                Valuator { label: "Abs Tilt X", axis: axis(3, -90.0, 90.0), absolute: true },
                Valuator { label: "Abs Tilt Y", axis: axis(4, -90.0, 90.0), absolute: true },
            ],
            false,
        )
        .unwrap();
        assert_eq!(xwayland.source, Source::Pen);
        assert!(xwayland.pressure.is_some() && xwayland.tilt_x.is_some());
        let mut over = Over::default();
        let mut out = Vec::new();
        let hover = XEvent { device: 12, kind: Some(Kind::Motion), x: 4.0, y: 6.0, ..XEvent::default() };
        for _ in 0..3 {
            over.track(to_event(&xwayland, &hover, 1.0, 0.0).unwrap(), &mut out);
        }
        let phases: Vec<_> = out.iter().map(|e| e.phase).collect();
        assert_eq!(phases, [Phase::Enter, Phase::Move, Phase::Move, Phase::Move], "no Leave until it moves off");
        out.clear();
        let off = XEvent { kind: Some(Kind::Leave), ..hover };
        over.track(to_event(&xwayland, &off, 1.0, 0.0).unwrap(), &mut out);
        assert_eq!(out.iter().map(|e| e.phase).collect::<Vec<_>>(), [Phase::Leave]);
    }

    /// Axis numbers come from the mask's set bits, across words, matched to the values in order.
    #[test]
    fn axes_follow_the_mask() {
        use x11rb::protocol::xinput::Fp3232;
        let v = |integral, frac| Fp3232 { integral, frac };
        assert_eq!(axes(&[0b101, 1], &[v(3, 0), v(-2, 1 << 31), v(7, 0)]), vec![(0, 3.0), (2, -1.5), (32, 7.0)]);
        assert_eq!(axes(&[0b11], &[v(1, 0)]), vec![(0, 1.0)], "a short value list stops early");
    }

    /// Server time runs from the first event, and survives the server's clock wrapping.
    #[test]
    fn server_time_on_the_stream_clock() {
        let mut c = Clock::default();
        assert_eq!(c.seconds(u32::MAX - 499, 10.0), 10.0);
        assert_eq!(c.seconds(500, 99.0), 11.0);
    }
}
