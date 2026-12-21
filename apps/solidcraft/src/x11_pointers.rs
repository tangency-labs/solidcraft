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
//! Which device is a pen comes from what X says about it: its XInput device type (`TABLET`,
//! `STYLUS`, `ERASER`) or an absolute `Abs Pressure` axis, never its name. A device X calls a
//! touchpad (`TOUCHPAD`, or `TOUCH` for a tablet's finger surface) stays the mouse, pressure axis or
//! not. Touchscreens are left to winit's touch events.

use std::collections::HashMap;

use solidcraft_ui_egui::input_sources::{Phase, PointerEvent, Source};

use crate::winit_pointers::{WinitPointers, push};

/// XInput2 belongs to the desktop window. The same winit adapter also runs in mobile
/// hosts and their tests, where there is no X11 connection, even on a Linux build host.
#[derive(Default)]
pub struct WindowInput {
    reader: Option<Reader>,
    tried: bool,
}

impl WindowInput {
    /// Try opening the window's XInput2 reader once and return whether it is active.
    pub fn attach(&mut self, window: &dyn raw_window_handle::HasWindowHandle) -> bool {
        if !self.tried {
            self.tried = true;
            match Reader::open(window) {
                Ok(reader) => self.reader = reader,
                Err(e) => log::warn!("pen input: devices not read through XInput2 ({e}); the pen stays the mouse"),
            }
        }
        self.reader.is_some()
    }

    /// Drain the native samples and return whether the reader is still active.
    pub fn poll(&mut self, input: &mut WinitPointers, pixels_per_point: f32) -> bool {
        if let Some(reader) = &mut self.reader {
            let mut events = Vec::new();
            let read = reader.poll(pixels_per_point, input.start.elapsed().as_secs_f64(), &mut events);
            for event in events {
                push(&mut input.frame, event);
            }
            if let Err(e) = read {
                log::warn!("pen input: XInput2 stopped ({e}); the pen is the mouse again");
                self.reader = None;
                input.buttons = 0;
                input.frame.lost = true;
            }
        }
        let active = self.reader.is_some();
        input.external_mouse = active;
        active
    }
}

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
    conn: x11rb::rust_connection::RustConnection,
    window: u32,
    devices: HashMap<u16, Device>,
    clock: Clock,
}

/// The reader's error: X said no or the connection broke. The stream then reads winit as before.
type Failed = Box<dyn std::error::Error>;

impl Reader {
    /// Read the pointer devices of an X11 window; `Ok(None)` when it isn't one (native Wayland).
    pub fn open(window: &dyn raw_window_handle::HasWindowHandle) -> Result<Option<Self>, Failed> {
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
        let mut reader = Reader { conn, window, devices: HashMap::new(), clock: Clock::default() };
        reader.select_devices()?;
        Ok(Some(reader))
    }

    /// Learn every slave pointer device and select its motion and buttons on the window.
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
        let mut masks = Vec::new();
        self.devices.clear();
        for info in self.conn.xinput_xi_query_device(0u16)?.reply()?.infos {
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
                self.devices.insert(info.deviceid, device);
                masks.push(EventMask {
                    deviceid: info.deviceid,
                    mask: vec![XIEventMask::MOTION | XIEventMask::BUTTON_PRESS | XIEventMask::BUTTON_RELEASE],
                });
            }
        }
        if !masks.is_empty() {
            self.conn.xinput_xi_select_events(self.window, &masks)?.check()?;
        }
        Ok(())
    }

    /// The events X has sent since the last call, as stream events.
    pub fn poll(&mut self, pixels_per_point: f32, now: f64, out: &mut Vec<PointerEvent>) -> Result<(), Failed> {
        use x11rb::connection::Connection;
        use x11rb::protocol::Event;
        use x11rb::protocol::xinput::{ButtonPressEvent, PointerEventFlags};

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
        // Bounded: a flood is read over several frames.
        for _ in 0..4096 {
            let Some(event) = self.conn.poll_for_event()? else { return Ok(()) };
            let (e, kind) = match &event {
                Event::XinputMotion(e) => (e, Kind::Motion),
                Event::XinputButtonPress(e) => (e, Kind::Press),
                Event::XinputButtonRelease(e) => (e, Kind::Release),
                Event::XinputHierarchy(_) => {
                    self.select_devices()?;
                    continue;
                }
                _ => continue,
            };
            let Some(device) = self.devices.get(&e.deviceid) else { continue };
            let time = self.clock.seconds(e.time, now);
            out.extend(to_event(device, &plain(e, kind), pixels_per_point, time));
        }
        Ok(())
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
