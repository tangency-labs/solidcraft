//! 3D mouse navigation on Windows and macOS (through hidapi) and Linux (through smed or spacenavd when one
//! runs, else hidraw). Read directly, any HID multi-axis controller works: 3Dconnexion's and homemade ones.
//! The device reader never touches the document or UI; it publishes the latest axes, and the egui
//! thread applies them once per frame.

#[cfg(target_os = "linux")]
mod hidraw;
#[cfg(target_os = "linux")]
mod lcd;
#[cfg(target_os = "linux")]
mod smed;
#[cfg(target_os = "linux")]
mod spacenavd;
#[cfg(target_os = "windows")]
mod windows_hid;

#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::ffi::CString;
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicU8;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::Context;
#[cfg(target_os = "macos")]
use hidapi::DeviceInfo;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use hidapi::HidApi;
use quick_xml::Reader;
use quick_xml::events::Event;
use solidcraft_space_mouse::{ButtonSet, Layout};
use solidcraft_ui_egui::SolveApp;
#[cfg(target_os = "linux")]
use solidcraft_ui_egui::prefs::SpaceMouseDriver;
#[cfg(target_os = "linux")]
use solidcraft_ui_egui::space_mouse::DriversPresent;
use solidcraft_ui_egui::space_mouse::{
    Axes, AxisRule, Calibration, DriverMapping, Settle, WheelGuard, calibration, moving_as_navigated, navigate_frame,
};

/// The fastest the window repaints for the device's reports: a device sends them faster than anyone
/// sees, and each one used to be a frame of its own.
const REPAINT_EVERY: Duration = Duration::from_millis(16);

const STALE_AFTER: Duration = Duration::from_millis(150);
/// How long a held (spacenavd) reading that is nearly at rest may go without a new record before
/// it reads as rest, when its last record didn't come as the cap sprang back: spacenavd sends no
/// final record when the cap springs back, only the last small leftover, and a release is told
/// apart by its fall (`RELEASED_SETTLE_AFTER`). This is the fallback for a leftover whose fall wasn't
/// seen; a light, steady hold that sends nothing new for this long ends with it, so it is long
/// enough not to cut a hold (it was half a second, which cut slow, steady moves short: #32226).
const HELD_SETTLE_AFTER: Duration = Duration::from_millis(1000);
/// How long a held reading whose last record came as the cap sprang back towards rest
/// (`Reading::released`) may go without a new record before it reads as rest: the leftover of a
/// release drifts only briefly.
const RELEASED_SETTLE_AFTER: Duration = Duration::from_millis(100);
/// How far back the records go that a record's fall is measured against (`Reading::note_held`): a
/// cap let go springs back to rest in a few tens of milliseconds, a hand easing off takes longer.
#[cfg(target_os = "linux")]
const RELEASE_WINDOW: Duration = Duration::from_millis(200);
/// A held record smaller than this many tenths of the largest record of the `RELEASE_WINDOW` before
/// it came as the cap sprang back. The last records of real releases fell to under half of what was
/// held (tangency-labs/solidcraft#3523: 129 at most, after full pushes); a hand holding steady
/// wavers by far less.
#[cfg(target_os = "linux")]
const RELEASE_FALL_TENTHS: u32 = 6;
/// How many held records `Reading::recent` keeps: more than the `RELEASE_WINDOW` holds at
/// spacenavd's rate while the cap moves.
#[cfg(target_os = "linux")]
const RECENT_RECORDS: usize = 32;
/// The longest the frame's mean of the reading reaches back (`Reading::take_mean`): after a longer
/// gap (the window idle while the cap rested) only what came since counts, so the first frame of a
/// push is not diluted by the rest before it.
const MEAN_WINDOW: Duration = Duration::from_millis(50);
/// How far from rest (raw units, full deflection is 350) every axis of a held reading must be for
/// it to settle. The dead zone is 20, but the last records of real releases reach 129 on one axis
/// (tangency-labs/solidcraft#3523), so this sits well above it. A firmer push is a deliberate
/// hold and stays.
const HELD_SETTLE_BAND: u16 = 150;
/// Whether the 3Dconnexion driver (macOS) has the device: it then reports the cap, and reading
/// the HID device would fail or report it twice.
static DRIVER_CONNECTED: AtomicBool = AtomicBool::new(false);
/// Whether this app registered with the 3Dconnexion driver (macOS). The driver then has the device
/// whether or not it has said so yet, so a failure to open it by HID is no news.
#[cfg(any(target_os = "windows", target_os = "macos"))]
static DRIVER_REGISTERED: AtomicBool = AtomicBool::new(false);

const RETRY_AFTER: Duration = Duration::from_secs(2);
const MAX_PROFILE_BYTES: u64 = 1024 * 1024;
/// Room for one input report: the 4096 bytes `solidcraft_space_mouse` places fields in, plus the
/// report id. A smaller buffer would cut a longer report short, and a cut report is dropped whole.
const REPORT_BUFFER_BYTES: usize = 4096 + 1;

/// The mapping used when no 3DxWare profile is found: what the driver applies by default in
/// object mode. On Linux there is no 3DxWare (#1172); on Windows 3DxWare has no profile for
/// SolidCraft until one is made, and the raw axes swap roll and spin (#1380).
fn without_profile() -> DriverMapping {
    DriverMapping::object_mode()
}

#[derive(Clone, Copy, Debug, Default)]
struct ProfileAxis {
    input: Option<usize>,
    output: Option<usize>,
    enabled: bool,
    reversed: bool,
    scale: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ProfilePart {
    Input,
    Output,
}

fn axis_index(name: &str) -> Option<usize> {
    match name.trim() {
        "HIDMultiAxis_X" => Some(0),
        "HIDMultiAxis_Y" => Some(1),
        "HIDMultiAxis_Z" => Some(2),
        "HIDMultiAxis_Rx" => Some(3),
        "HIDMultiAxis_Ry" => Some(4),
        "HIDMultiAxis_Rz" => Some(5),
        _ => None,
    }
}

/// 3DxWare stores the active KMJ application's axis selection, swapping, inversion and speed in
/// `%APPDATA%/3Dconnexion/3DxWare/Cfg/<app>-KMJ.xml`. Direct HID reads bypass the driver, so apply
/// that profile explicitly when it exists. Unknown or incomplete fields retain the raw HID axis.
fn parse_driver_mapping(xml: &[u8]) -> Option<DriverMapping> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut mapping = DriverMapping::default();
    let mut axis: Option<ProfileAxis> = None;
    let mut part = None;
    let mut field = Vec::new();
    let mut found = false;
    loop {
        match reader.read_event_into(&mut buf).ok()? {
            Event::Start(start) => match start.local_name().as_ref() {
                b"Axis" => axis = Some(ProfileAxis { enabled: true, scale: 1.0, ..Default::default() }),
                b"Input" => part = Some(ProfilePart::Input),
                b"Output" => part = Some(ProfilePart::Output),
                name @ (b"ActionID" | b"Enabled" | b"Reversed" | b"Scale" | b"OverallScale") => field = name.to_vec(),
                _ => {}
            },
            Event::Text(text) => {
                let value = String::from_utf8_lossy(text.as_ref());
                match field.as_slice() {
                    b"ActionID" => {
                        if let Some(current) = axis.as_mut() {
                            match part {
                                Some(ProfilePart::Input) => current.input = axis_index(&value),
                                Some(ProfilePart::Output) => current.output = axis_index(&value),
                                None => {}
                            }
                        }
                    }
                    b"Enabled" => {
                        if let Some(current) = axis.as_mut() {
                            current.enabled = value.trim().eq_ignore_ascii_case("true");
                        }
                    }
                    b"Reversed" => {
                        if part == Some(ProfilePart::Output)
                            && let Some(current) = axis.as_mut()
                        {
                            current.reversed = value.trim().eq_ignore_ascii_case("true");
                        }
                    }
                    b"Scale" => {
                        if part == Some(ProfilePart::Output)
                            && let Some(scale) = value.trim().parse::<f64>().ok().filter(|scale| scale.is_finite())
                            && let Some(current) = axis.as_mut()
                        {
                            current.scale = scale.clamp(0.0, 10.0);
                        }
                    }
                    b"OverallScale" => {
                        if let Some(scale) = value.trim().parse::<f64>().ok().filter(|scale| scale.is_finite()) {
                            mapping.overall_scale = scale.clamp(0.0, 10.0);
                        }
                    }
                    _ => {}
                }
            }
            Event::End(end) => match end.local_name().as_ref() {
                b"Axis" => {
                    if let Some(current) = axis.take()
                        && let (Some(input), Some(output)) = (current.input, current.output)
                    {
                        mapping.axes[input] = AxisRule { output, enabled: current.enabled, reversed: current.reversed, scale: current.scale };
                        found = true;
                    }
                }
                b"Input" | b"Output" => part = None,
                b"ActionID" | b"Enabled" | b"Reversed" | b"Scale" | b"OverallScale" => field.clear(),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    found.then_some(mapping)
}

fn load_driver_mapping() -> Option<DriverMapping> {
    let cfg = std::path::PathBuf::from(std::env::var_os("APPDATA")?).join("3Dconnexion").join("3DxWare").join("Cfg");
    // The driver names the profile after the executable.
    let profile = cfg.join("solidcraft-KMJ.xml");
    if !profile.is_file() {
        return None;
    }
    if std::fs::metadata(&profile).ok()?.len() > MAX_PROFILE_BYTES {
        log::warn!("3D mouse: ignoring oversized 3DxWare profile {}", profile.display());
        return None;
    }
    let xml = std::fs::read(&profile).ok()?;
    parse_driver_mapping(&xml)
}

/// Where the reading comes from, which a calibration is saved under (`Source::key`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// The device itself, with its vendor and product ids when known.
    Hid(Option<(u16, u16)>),
    /// spacenavd, which may have swapped or inverted axes on its own (`spnavcfg`).
    #[cfg(target_os = "linux")]
    Spacenavd,
    /// smed, the SpaceMouse Enterprise driver daemon, with the ids of the device it has. It passes
    /// the raw axes on unchanged and reports every key by its 3Dconnexion id, short and long.
    #[cfg(target_os = "linux")]
    Smed(Option<(u16, u16)>),
    /// The 3Dconnexion driver (macOS), which applies its own settings first.
    #[cfg(target_os = "macos")]
    Driver,
}

impl Source {
    /// Which read path the source is, for the log.
    fn path(self) -> &'static str {
        match self {
            Self::Hid(_) => "the hidraw device",
            #[cfg(target_os = "linux")]
            Self::Spacenavd => "spacenavd",
            #[cfg(target_os = "linux")]
            Self::Smed(_) => "smed",
            #[cfg(target_os = "macos")]
            Self::Driver => "the 3Dconnexion driver",
        }
    }

    /// The key a device's saved settings are kept under: where the reading comes from and, for a device
    /// read directly, its vendor and product ids (`hid 046d:c62b`). Never the hidraw node or a device
    /// number, which change at every replug. Two mice of one model share a slot (the kernel gives no
    /// serial here); the calibration is of the model's axes, so that is the same calibration. A reading
    /// through spacenavd or the 3Dconnexion driver is a different reading of the device (processed by
    /// them), so it has its own key and its own calibration. That key is shared by every device the
    /// daemon reads, so it cannot hold a device's own settings: Automatic therefore reads a device
    /// directly whenever it opens, and the daemon only when no device does (see `choose`).
    fn key(self) -> String {
        match self {
            Self::Hid(Some((vendor, product))) => format!("hid {vendor:04x}:{product:04x}"),
            Self::Hid(None) => "hid".into(),
            #[cfg(target_os = "linux")]
            Self::Spacenavd => "spacenavd".into(),
            // smed hands on the raw axes, so the device keeps a key of its own (`smed 256f:c633`).
            #[cfg(target_os = "linux")]
            Self::Smed(Some((vendor, product))) => format!("smed {vendor:04x}:{product:04x}"),
            #[cfg(target_os = "linux")]
            Self::Smed(None) => "smed".into(),
            #[cfg(target_os = "macos")]
            Self::Driver => "3dxware".into(),
        }
    }
}

#[derive(Clone, Copy)]
struct Reading {
    /// The device being read; none between devices, and none while a daemon's socket is only reachable.
    device: Option<Source>,
    /// A source that is connected but has not yet shown a device behind it (spacenavd's socket answers
    /// with no mouse plugged in; its protocol has no enumeration, so the first record is the evidence).
    #[cfg(target_os = "linux")]
    awaiting: Option<Source>,
    axes: Axes,
    /// When each of X, Y, Z, Rx, Ry and Rz last arrived. Each ages on its own: a device may send
    /// translation and rotation in separate reports, or spread even one group over several.
    at: [Instant; 6],
    /// The source sends a record only when the values change, so a reading stays until the next
    /// one: a steady hold can go seconds without one. It never says when the cap springs back,
    /// though, so a reading within `HELD_SETTLE_BAND` of rest on every axis settles after
    /// `RELEASED_SETTLE_AFTER` when its last record came as the cap sprang back (`released`), else
    /// after `HELD_SETTLE_AFTER`. A HID device repeats its report while the cap is held, so it ages
    /// out per axis instead.
    held: bool,
    /// The buttons that are down, by number from 1 (spacenavd's, which count from 0, plus one).
    buttons: ButtonSet,
    /// The buttons that went down since the UI last looked, even if they came up again before it
    /// did: a quick tap between two frames is still a press. It is a set, not a queue: two taps of one
    /// button between two looks are one press, and run its job once.
    taps: ButtonSet,
    /// The buttons held past the long-press threshold, and those that went so since the UI last looked:
    /// only smed reports long presses.
    long_buttons: ButtonSet,
    long_taps: ButtonSet,
    /// The device's rotation lock, from a reader that keeps one (smed).
    lock: Option<bool>,
    /// A motion report or record arrived since the UI last looked. Not whether the value changed: a
    /// ball rolling at one speed sends the same reading again and again, and a daemon that truncates
    /// it can send two different records that decode alike. The calibration window needs the
    /// difference between that and a last value kept with nothing arriving.
    arrived: bool,
    /// The buttons' state has been seen once since this source connected. A HID device's first report
    /// that carries buttons says which are down; one already down then is held (a reader swapped under
    /// it, or the device was plugged in with it down), not pressed. Sources that send each press and
    /// release as an event (spacenavd, the macOS driver) start from nothing down.
    buttons_known: bool,
    /// Which connection of the reader this reading belongs to; it changes at every connect, so a look
    /// that missed a whole disconnect and reconnect of the same device can tell it was one.
    generation: u32,
    /// The reading over the whole frame, not only its last report (#32226): each axis's value summed
    /// over time (raw units × seconds) from its `mean_from`, counted up to `counted_from`
    /// (`take_mean`). A device reports several times between two frames, and the last report alone
    /// carried its noise straight into the frame's motion. `since` is when the frame's mean began.
    sum: [f64; 6],
    counted_from: [Instant; 6],
    since: Instant,
    /// Where each axis's mean starts: `None` until the axis has reported since the source connected,
    /// as the 0 it starts at is no reading of the device's; a device resting at 100 would average
    /// that 0 into its first frame and move the view (#32226).
    mean_from: [Option<Instant>; 6],
    /// The size of the last held records (their largest axis, raw units) and when each came, newest
    /// last, to tell a release (the cap springing back) from a hold (`note_held`).
    #[cfg(target_os = "linux")]
    recent: [Option<(Instant, u16)>; RECENT_RECORDS],
    /// The held reading's last record came as the cap sprang back towards rest: let go, not held, so
    /// its leftover settles after `RELEASED_SETTLE_AFTER`.
    released: bool,
}

impl Reading {
    /// The buttons that are down now; those that just went down are kept as taps until taken. The first
    /// state a HID source reports is only taken as the baseline: a button down in it is held, not a tap.
    fn set_buttons(&mut self, buttons: ButtonSet) {
        if !self.buttons_known {
            self.buttons_known = true;
            self.buttons = buttons;
            return;
        }
        self.taps |= buttons.minus(self.buttons);
        self.buttons = buttons;
    }

    /// A record arrived from the source being waited on: there is a device.
    #[cfg(target_os = "linux")]
    fn heard(&mut self) {
        if self.device.is_none() {
            self.device = self.awaiting.take();
        }
    }

    fn new(now: Instant) -> Self {
        Self {
            device: None,
            #[cfg(target_os = "linux")]
            awaiting: None,
            axes: Axes::default(),
            at: [now; 6],
            held: false,
            buttons: ButtonSet::EMPTY,
            taps: ButtonSet::EMPTY,
            long_buttons: ButtonSet::EMPTY,
            long_taps: ButtonSet::EMPTY,
            lock: None,
            arrived: false,
            buttons_known: true,
            generation: 0,
            sum: [0.0; 6],
            counted_from: [now; 6],
            since: now,
            mean_from: [None; 6],
            #[cfg(target_os = "linux")]
            recent: [None; RECENT_RECORDS],
            released: false,
        }
    }

    /// A new value of one axis (0 to 5: X, Y, Z, Rx, Ry, Rz), arrived at `now`: the old value is
    /// counted into the frame's mean up to `now` (from the axis's first report on), and the axis is
    /// fresh.
    fn record(&mut self, axis: usize, value: i16, now: Instant) {
        if now.saturating_duration_since(self.since) > MEAN_WINDOW {
            self.restart_mean(now);
        }
        self.count_until(axis, now);
        if let (Some(from), Some(&counted)) = (self.mean_from.get_mut(axis), self.counted_from.get(axis))
            && from.is_none()
        {
            *from = Some(counted);
        }
        let mut values: [i16; 6] = self.axes.into();
        if let (Some(slot), Some(at)) = (values.get_mut(axis), self.at.get_mut(axis)) {
            *slot = value;
            *at = now;
        }
        self.axes = values.into();
    }

    /// A new value of all six axes, arrived at `now` ([`Reading::record`]). Only the spacenavd, smed
    /// and 3Dconnexion driver paths send all six together; Windows reads per axis, so there it
    /// would be dead code (#34814).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn record_all(&mut self, axes: Axes, now: Instant) {
        let values: [i16; 6] = axes.into();
        for (axis, value) in values.into_iter().enumerate() {
            self.record(axis, value, now);
        }
    }

    /// Counts axis `axis`'s value into the sum up to `now`, once the axis has reported.
    fn count_until(&mut self, axis: usize, now: Instant) {
        let values: [i16; 6] = self.axes.into();
        let reported = self.mean_from.get(axis).is_some_and(Option::is_some);
        if let (Some(&value), Some(sum), Some(from)) = (values.get(axis), self.sum.get_mut(axis), self.counted_from.get_mut(axis)) {
            if reported {
                *sum += f64::from(value) * now.saturating_duration_since(*from).as_secs_f64();
            }
            *from = (*from).max(now);
        }
    }

    /// Starts the frame's mean afresh at `now`.
    fn restart_mean(&mut self, now: Instant) {
        self.sum = [0.0; 6];
        self.counted_from = [now; 6];
        self.since = now;
        self.mean_from = self.mean_from.map(|from| from.map(|_| now));
    }

    /// The mean of each axis over the time since the frame last took it (at most `MEAN_WINDOW` back),
    /// and the start of the next frame's: what the device reported over the frame, every report
    /// weighted by how long it stood, rather than whichever report came last. An axis with no time
    /// yet, or no report since the source connected: its latest value.
    ///
    /// The frame's clock is read before it takes the reading's lock, so a report may have come
    /// after `now`: the mean then runs to that report, so the time summed and the time divided by
    /// are the same, and the next frame's mean never starts before a report already counted.
    fn take_mean(&mut self, now: Instant) -> Axes {
        let now = self.counted_from.iter().fold(now, |now, &at| now.max(at));
        for axis in 0..6 {
            self.count_until(axis, now);
        }
        let latest: [i16; 6] = self.axes.into();
        let mean: [i16; 6] = std::array::from_fn(|axis| {
            let span = self.mean_from[axis].map_or(0.0, |from| now.saturating_duration_since(from).as_secs_f64());
            // Within the values summed, so within i16.
            if span > 0.0 { (self.sum[axis] / span).round().clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16 } else { latest[axis] }
        });
        self.restart_mean(now);
        mean.into()
    }

    /// Notes a held record of `axes` arriving at `now`, and returns whether it came as the cap sprang
    /// back towards rest: smaller than `RELEASE_FALL_TENTHS` of the largest record of the
    /// `RELEASE_WINDOW` before it.
    #[cfg(target_os = "linux")]
    fn note_held(&mut self, axes: Axes, now: Instant) -> bool {
        let values: [i16; 6] = axes.into();
        let size = values.iter().map(|value| value.unsigned_abs()).max().unwrap_or(0);
        let peak = self
            .recent
            .iter()
            .flatten()
            .filter(|(at, _)| now.saturating_duration_since(*at) <= RELEASE_WINDOW)
            .map(|&(_, size)| size)
            .max()
            .unwrap_or(0);
        self.recent.rotate_left(1);
        if let Some(last) = self.recent.last_mut() {
            *last = Some((now, size));
        }
        u32::from(size) * 10 < u32::from(peak) * RELEASE_FALL_TENTHS
    }

    /// The axes at `now`. One with nothing fresh reads as `rest`: the device's own rest when it
    /// is calibrated, so a device that rests off zero calibrates to no motion rather than drifting.
    #[cfg(test)]
    fn current(self, now: Instant, rest: Axes) -> Axes {
        self.current_with(now, rest, Some(HELD_SETTLE_BAND))
    }

    /// [`Reading::current`] with the held-reading settle's `band` (see [`settle_band`]); `None`
    /// turns it off, as for a trackball, whose reading is a speed and a steady slow roll is meant.
    ///
    /// Reads only `self.at[0]` for the age: `publish_held`, the only producer of a held reading,
    /// stamps all six axes together, so they are never apart.
    fn current_with(self, now: Instant, rest: Axes, band: Option<u16>) -> Axes {
        let mut axes = self.axes;
        if self.held {
            let values = axes.translation.into_iter().chain(axes.rotation);
            let rests = rest.translation.into_iter().chain(rest.rotation);
            let near_rest = band.is_some_and(|band| values.zip(rests).all(|(value, rest)| value.abs_diff(rest) <= band));
            // A cap that sprang back is let go and settles at once; anything else may be a hold.
            let after = if self.released { RELEASED_SETTLE_AFTER } else { HELD_SETTLE_AFTER };
            if near_rest && now.duration_since(self.at[0]) >= after {
                return rest;
            }
        } else {
            let rest = rest.translation.into_iter().chain(rest.rotation);
            for ((value, at), rest) in axes.translation.iter_mut().chain(axes.rotation.iter_mut()).zip(self.at).zip(rest) {
                if now.duration_since(at) >= STALE_AFTER {
                    *value = rest;
                }
            }
        }
        axes
    }
}

/// The raw axes at the device's rest, which calibrate to no motion; 0 without a calibration.
/// How near rest (raw units) every axis of a held reading must be for it to settle, or `None` for a
/// device whose steady reading is meant (a trackball). Without a calibration it is
/// `HELD_SETTLE_BAND`; with one it shrinks in step with the device's shortest calibrated travel (the
/// band is for a travel of 350), so a cap whose full push is 50 units does not lose a held full push.
fn settle_band(calibration: Option<Calibration>) -> Option<u16> {
    let Some(calibration) = calibration else { return Some(HELD_SETTLE_BAND) };
    if calibration.kind == solidcraft_space_mouse::Kind::Trackball {
        return None;
    }
    let travel =
        calibration.axes.iter().filter(|axis| axis.source != solidcraft_space_mouse::NO_SOURCE).flat_map(|axis| axis.full).min().unwrap_or(350);
    let band = u32::from(HELD_SETTLE_BAND) * u32::from(travel) / 350;
    Some(u16::try_from(band).unwrap_or(HELD_SETTLE_BAND).min(HELD_SETTLE_BAND))
}

fn at_rest(calibration: Option<Calibration>) -> Axes {
    calibration.map(|calibration| calibration.raw_rest().into()).unwrap_or_default()
}

/// The Generic Desktop "Multi-Axis Controller" usage names a 3D mouse's motion interface, whoever
/// made it, and excludes ordinary mice and the keyboard interfaces of 3D mice. (Windows asks Plug
/// and Play for the same usage: `windows_hid`.)
#[cfg(target_os = "macos")]
fn is_3d_mouse(info: &DeviceInfo) -> bool {
    info.usage_page() == 0x01 && info.usage() == 0x08
}

/// Takes the axes an input report carries, as the device's descriptor laid them out, and leaves
/// the others as they were: translation and rotation may come in separate reports (3Dconnexion's
/// wired devices) or one (its wireless ones and most homemade devices).
fn decode_report(report: &[u8], layout: Layout, reading: &mut Reading, now: Instant) -> bool {
    let Some(decoded) = layout.decode(report) else { return false };
    for (axis, new) in decoded.axes.into_iter().enumerate() {
        if let Some(new) = new {
            reading.record(axis, new, now);
        }
    }
    // A report that carries buttons says which are down, all up included.
    if let Some(buttons) = decoded.buttons {
        reading.set_buttons(ButtonSet::from_mask(buttons));
    }
    true
}

/// Publishes one input report from the device to the egui thread. A report that reads the same as
/// the reading it replaces is no news — a device may repeat its report at rest — so it asks for no
/// frame; while the cap moves, the view asks for the next frame itself.
fn publish(ctx: &Context, shared: &Mutex<Reading>, layout: Layout, report: &[u8]) {
    if DRIVER_CONNECTED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(mut reading) = shared.lock() {
        let before = (reading.axes, reading.buttons, reading.taps);
        if decode_report(report, layout, &mut reading, Instant::now()) {
            // The calibration window needs to know a report arrived even when it reads the same.
            reading.arrived = true;
            if (reading.axes, reading.buttons, reading.taps) != before {
                ctx.request_repaint_after(REPAINT_EVERY);
            }
        }
    }
}

/// Publishes the cap's position from spacenavd.
#[cfg(target_os = "linux")]
fn publish_held(ctx: &Context, shared: &Mutex<Reading>, axes: Axes) {
    publish_held_at(ctx, shared, axes, Instant::now());
}

/// [`publish_held`] for a record that arrived at `now`.
#[cfg(target_os = "linux")]
fn publish_held_at(ctx: &Context, shared: &Mutex<Reading>, axes: Axes, now: Instant) {
    if let Ok(mut reading) = shared.lock() {
        reading.heard();
        let released = reading.note_held(axes, now);
        reading.record_all(axes, now);
        *reading = Reading {
            device: reading.device,
            axes,
            held: true,
            buttons: reading.buttons,
            taps: reading.taps,
            long_buttons: reading.long_buttons,
            long_taps: reading.long_taps,
            lock: reading.lock,
            arrived: true,
            generation: reading.generation,
            sum: reading.sum,
            counted_from: reading.counted_from,
            since: reading.since,
            mean_from: reading.mean_from,
            recent: reading.recent,
            released,
            ..Reading::new(now)
        };
        ctx.request_repaint_after(REPAINT_EVERY);
    }
}

/// A button pressed or released, from spacenavd, which numbers them from 0.
#[cfg(target_os = "linux")]
fn publish_button(ctx: &Context, shared: &Mutex<Reading>, button: u32, down: bool) {
    let number = button.checked_add(1).and_then(|number| u8::try_from(number).ok());
    if let (Ok(mut reading), Some(number)) = (shared.lock(), number) {
        reading.heard();
        let mut buttons = reading.buttons;
        if down {
            buttons.insert(number);
        } else {
            buttons.remove(number);
        }
        reading.set_buttons(buttons);
        ctx.request_repaint_after(REPAINT_EVERY);
    }
}

/// One motion message from smed: the raw axes of one device report, all six fresh. smed forwards
/// every report, repeated while the cap is held as the device does, so the reading ages like a HID
/// device's.
#[cfg(target_os = "linux")]
fn publish_smed_motion(ctx: &Context, shared: &Mutex<Reading>, axes: Axes) {
    if let Ok(mut reading) = shared.lock() {
        reading.record_all(axes, Instant::now());
        reading.held = false;
        reading.arrived = true;
        ctx.request_repaint_after(REPAINT_EVERY);
    }
}

/// A key from smed, by its 3Dconnexion id, short or long. The device decides which: a short press
/// arrives (down, then up about 100 ms later) once the key is let go, a long one while it is held.
#[cfg(target_os = "linux")]
fn publish_smed_key(ctx: &Context, shared: &Mutex<Reading>, id: u8, long: bool, down: bool) {
    if let Ok(mut reading) = shared.lock() {
        let reading = &mut *reading;
        let (buttons, taps) = if long { (&mut reading.long_buttons, &mut reading.long_taps) } else { (&mut reading.buttons, &mut reading.taps) };
        if down {
            if !buttons.contains(id) {
                taps.insert(id);
            }
            buttons.insert(id);
        } else {
            buttons.remove(id);
        }
        ctx.request_repaint_after(REPAINT_EVERY);
    }
}

/// The rotation lock smed reports.
#[cfg(target_os = "linux")]
fn publish_lock(ctx: &Context, shared: &Mutex<Reading>, lock: Option<bool>) {
    if let Ok(mut reading) = shared.lock() {
        reading.lock = lock;
    }
    ctx.request_repaint();
}

/// Whether a connection to `source` says nothing about a device being there until it sends a record.
fn needs_evidence(source: Source) -> bool {
    #[cfg(target_os = "linux")]
    {
        matches!(source, Source::Spacenavd)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = source;
        false
    }
}

/// How many times a reader has connected to a source, for `Reading::generation`.
static CONNECTIONS: AtomicU32 = AtomicU32::new(0);

/// A device is open: say which, so its calibration applies.
fn connected(ctx: &Context, shared: &Mutex<Reading>, source: Source) {
    if let Ok(mut reading) = shared.lock() {
        // Nothing has arrived from it yet, so every axis starts out stale.
        let now = Instant::now();
        let stale = now.checked_sub(STALE_AFTER).unwrap_or(now);
        // A daemon is not yet a device: it counts once a record comes from it.
        let waiting = needs_evidence(source);
        // A HID device reports the state of its buttons, so the first state seen is a baseline; the daemon
        // and the driver send presses and releases, which start from nothing down.
        let buttons_known = !matches!(source, Source::Hid(_));
        let generation = CONNECTIONS.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        *reading = Reading {
            device: (!waiting).then_some(source),
            #[cfg(target_os = "linux")]
            awaiting: waiting.then_some(source),
            at: [stale; 6],
            buttons_known,
            generation,
            ..Reading::new(now)
        };
    }
    ctx.request_repaint();
}

/// The device is gone: stop reporting its last position.
fn reset(ctx: &Context, shared: &Mutex<Reading>) {
    if let Ok(mut reading) = shared.lock() {
        *reading = Reading::new(Instant::now());
    }
    ctx.request_repaint();
}

/// The HID interfaces that are 3D mice, by path. Windows asks Plug and Play, which sends nothing to
/// the devices: hidapi's enumeration would ask every keyboard and mouse for its strings on each scan
/// (#2614, `windows_hid`).
#[cfg(target_os = "windows")]
fn candidates(_api: &mut HidApi) -> Vec<CString> {
    windows_hid::multi_axis_controllers()
}

/// The HID interfaces that are 3D mice, by path, from hidapi's enumeration (IOKit's registry).
#[cfg(target_os = "macos")]
fn candidates(api: &mut HidApi) -> Vec<CString> {
    if let Err(error) = api.refresh_devices() {
        log::warn!("3D mouse: device scan failed: {error}");
        return Vec::new();
    }
    api.device_list().filter(|info| is_3d_mouse(info)).map(|info| info.path().to_owned()).collect()
}

/// The HID context. On Windows hidapi's own device discovery is off, so making it asks no device
/// anything either (`candidates` finds the 3D mice). Turning discovery off panics only once a
/// context with discovery exists; the reader is the one place the app makes a context, once.
#[cfg(target_os = "windows")]
fn hid_api() -> hidapi::HidResult<HidApi> {
    HidApi::disable_device_discovery();
    HidApi::new()
}

#[cfg(target_os = "macos")]
fn hid_api() -> hidapi::HidResult<HidApi> {
    HidApi::new()
}

/// An open 3D-mouse interface: the device, how its reports are laid out, and its vendor and
/// product ids.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
struct Candidate<D> {
    device: D,
    layout: Layout,
    /// None where the system doesn't say (Linux without a `HID_ID`).
    ids: Option<(u16, u16)>,
    /// The device's manufacturer and product strings ([`device_strings`]).
    #[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
    strings: Vec<String>,
}

/// Input reports read with a timeout in milliseconds: hidapi's devices, Linux's hidraw nodes (which
/// never wait), and the tests' simulated ones. `Ok(0)` is nothing to read; an error means the device
/// is gone.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
trait ReportSource {
    fn read_report(&self, report: &mut [u8], timeout_ms: i32) -> Result<usize, String>;
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
impl ReportSource for hidapi::HidDevice {
    fn read_report(&self, report: &mut [u8], timeout_ms: i32) -> Result<usize, String> {
        self.read_timeout(report, timeout_ms).map_err(|error| error.to_string())
    }
}

/// What following the candidates tells the reader.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
enum Followed<'a> {
    /// This device is the one read now, so its calibration applies. With the buttons it last
    /// reported down, when it reported them while another was read: they are its baseline, so a
    /// press that makes it the device in use counts as a press, not as a button already held.
    Device(Option<(u16, u16)>, Option<u32>),
    /// An input report from it.
    Report(&'a Layout, &'a [u8]),
    /// It is gone.
    Gone,
}

/// Whether a report shows its device in use: an axis off rest or a button down. A cap at rest
/// sends zeros at most, and an idle 3Dconnexion Universal Receiver sends nothing at all. A device
/// that rests off zero is at rest where its own `calibration` says, so it doesn't count as in use
/// and keep another from being followed; a cap held still away from rest does.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
fn shows_use(layout: Layout, report: &[u8], calibration: Option<Calibration>) -> bool {
    layout.decode(report).is_some_and(|decoded| {
        // An axis this report doesn't carry says nothing: it stands at rest here.
        let rest = calibration.map_or([0; 6], |calibration| calibration.raw_rest());
        let raw: [i16; 6] = std::array::from_fn(|axis| decoded.axes[axis].unwrap_or(rest[axis]));
        calibration.map_or(raw, |calibration| calibration.apply(raw)) != [0; 6] || decoded.buttons.is_some_and(|down| down != 0)
    })
}

/// A candidate's saved calibration, by its ids.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
type CalibrationOf<'a> = &'a dyn Fn(Option<(u16, u16)>) -> Option<Calibration>;

/// The candidates being read, and which of them is the one in use (#3988). The first is followed
/// from the start, as when it was the only one read. Another takes over once it shows use while the
/// followed one has shown none for `STALE_AFTER`, so two devices moved together don't hand the
/// reading back and forth. An idle Universal Receiver opens fine and never fails; read on its own it
/// kept a SpaceMouse next to it from ever being read. A candidate that fails is dropped. If it was
/// the followed one, the reading is reset and the next takes over.
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
struct Following<D> {
    candidates: Vec<Candidate<D>>,
    followed: usize,
    /// When the followed device last showed use.
    used_at: Option<Instant>,
    /// The buttons each candidate last reported down, by index, as long as it has reported them.
    buttons: Vec<Option<u32>>,
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
impl<D: ReportSource> Following<D> {
    fn new() -> Self {
        Self { candidates: Vec::new(), followed: 0, used_at: None, buttons: Vec::new() }
    }

    /// Takes another candidate in; when there was none, it is the one followed.
    fn add(&mut self, candidate: Candidate<D>, emit: &mut impl FnMut(Followed<'_>)) {
        if self.candidates.is_empty() {
            self.followed = 0;
            self.used_at = None;
            emit(Followed::Device(candidate.ids, None));
        }
        self.candidates.push(candidate);
        self.buttons.push(None);
    }

    /// Reads at most one report from each candidate, and returns whether any had one.
    fn pass(&mut self, report: &mut [u8], now: &impl Fn() -> Instant, calibration: CalibrationOf<'_>, emit: &mut impl FnMut(Followed<'_>)) -> bool {
        // One device is waited on as before; several take turns, briefly, so none waits behind
        // an idle one. Reports queue in the system meanwhile, so none is lost.
        let timeout_ms = if self.candidates.len() == 1 { 100 } else { 10 };
        let mut heard = false;
        let mut index = 0;
        while let Some(candidate) = self.candidates.get(index) {
            match candidate.device.read_report(report, timeout_ms) {
                Ok(0) => {}
                Ok(size) => {
                    heard = true;
                    let bytes = report.get(..size).unwrap_or_default();
                    let before = self.buttons.get(index).copied().flatten();
                    if let (Some(seen), Some(down)) =
                        (self.buttons.get_mut(index), candidate.layout.decode(bytes).and_then(|decoded| decoded.buttons))
                    {
                        *seen = Some(down);
                    }
                    if shows_use(candidate.layout, bytes, calibration(candidate.ids)) {
                        let at = now();
                        if index != self.followed && self.used_at.is_none_or(|used| at.duration_since(used) >= STALE_AFTER) {
                            let (vendor, product) = candidate.ids.unwrap_or_default();
                            log::info!("3D mouse: reading {vendor:04x}:{product:04x}, the device in use");
                            self.followed = index;
                            emit(Followed::Device(candidate.ids, before));
                        }
                        if index == self.followed {
                            self.used_at = Some(at);
                        }
                    }
                    if index == self.followed {
                        emit(Followed::Report(&candidate.layout, bytes));
                    }
                }
                Err(error) => {
                    log::info!("3D mouse disconnected: {error}");
                    self.candidates.remove(index);
                    if index < self.buttons.len() {
                        self.buttons.remove(index);
                    }
                    if index == self.followed {
                        emit(Followed::Gone);
                        self.followed = 0;
                        self.used_at = None;
                        if let Some(next) = self.candidates.first() {
                            emit(Followed::Device(next.ids, self.buttons.first().copied().flatten()));
                        }
                    } else if index < self.followed {
                        self.followed -= 1;
                    }
                    continue;
                }
            }
            index += 1;
        }
        heard
    }
}

/// Reads every candidate and follows the one in use ([`Following`]). Returns when none is left.
#[cfg(any(target_os = "windows", target_os = "macos", test))]
fn follow<D: ReportSource>(candidates: Vec<Candidate<D>>, now: impl Fn() -> Instant, mut emit: impl FnMut(Followed<'_>)) {
    let mut following = Following::new();
    for candidate in candidates {
        following.add(candidate, &mut emit);
    }
    let mut report = [0_u8; REPORT_BUFFER_BYTES];
    while !following.candidates.is_empty() {
        // Windows and macOS take zero as every device's rest.
        following.pass(&mut report, &now, &|_| None, &mut emit);
    }
}

/// The device being read is this one now ([`Followed::Device`]).
#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux", test))]
fn follow_device(ctx: &Context, shared: &Mutex<Reading>, ids: Option<(u16, u16)>, buttons: Option<u32>) {
    connected(ctx, shared, Source::Hid(ids));
    // Taken over from another device: what it reported meanwhile is its baseline.
    if let Some(buttons) = buttons
        && let Ok(mut reading) = shared.lock()
    {
        reading.set_buttons(ButtonSet::from_mask(buttons));
    }
}

/// Isolate Windows HID backend panics (including unterminated device strings). The closure
/// owns any device it opens; after an unwind nothing from that probe is reused. The outer
/// reader boundary likewise discards its HID context rather than resuming it.
#[cfg(any(target_os = "windows", test))]
fn hid_guard<T>(operation: &'static str, work: impl FnOnce() -> T) -> Option<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(value) => Some(value),
        Err(_) => {
            log::warn!("3D mouse: {operation} panicked; abandoning it");
            None
        }
    }
}

/// The device's manufacturer and product strings, which say whether a device app has it
/// ([`crate::nav_bridge::Claim`]). Asked of the opened 3D mouse only.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn device_strings(device: &hidapi::HidDevice) -> Vec<String> {
    [device.get_manufacturer_string(), device.get_product_string()].into_iter().filter_map(|s| s.ok().flatten()).collect()
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn reader(ctx: Context, shared: Arc<Mutex<Reading>>, bridge: crate::nav_bridge::Claim) {
    let Ok(mut api) = hid_api() else {
        log::warn!("3D mouse: HID initialization failed");
        return;
    };
    loop {
        let open: Vec<_> = candidates(&mut api)
            .into_iter()
            .filter_map(|path| {
                let probe = || {
                    let device = api
                        .open_path(&path)
                        .inspect_err(|error| {
                            // On macOS: missing Input Monitoring permission, or the 3DxWare helper holding the device.
                            // The driver having the device is the reason it cannot be opened, not a problem.
                            if !DRIVER_CONNECTED.load(Ordering::Relaxed) && !DRIVER_REGISTERED.load(Ordering::Relaxed) {
                                log::warn!("3D mouse: cannot open the device: {error}");
                            }
                        })
                        .ok()?;
                    // Read when the device was opened, from this device alone.
                    let info = device.get_device_info().ok()?;
                    let layout = device_layout(&device, info.vendor_id())?;
                    let strings = device_strings(&device);
                    Some(Candidate { device, layout, ids: Some((info.vendor_id(), info.product_id())), strings })
                };
                #[cfg(target_os = "windows")]
                {
                    hid_guard("device probe (skipping device)", probe).flatten()
                }
                #[cfg(target_os = "macos")]
                {
                    probe()
                }
            })
            .collect();
        let names: Vec<_> = open.iter().map(|candidate| (candidate.ids, candidate.strings.clone())).collect();
        // Whether the device read now is one a device app has: it moves the view over the navigation
        // bridge, so read here as well the device would move it twice. What was read before ages out.
        let mut strings: &[String] = &[];
        follow(open, Instant::now, |event| match event {
            Followed::Device(ids, buttons) => {
                strings = names.iter().find(|(known, _)| *known == ids).map_or(&[][..], |(_, strings)| strings.as_slice());
                follow_device(&ctx, &shared, ids, buttons);
            }
            Followed::Report(..) if bridge.claims(strings) => {}
            Followed::Report(layout, report) => publish(&ctx, &shared, *layout, report),
            Followed::Gone => reset(&ctx, &shared),
        });
        std::thread::sleep(RETRY_AFTER);
    }
}

/// How the device packs its axes, from its report descriptor, or None when it isn't one to read:
/// a controller whose descriptor names no motion axis. Without a descriptor to go on (it can't be
/// read, or it's empty), a 3Dconnexion device (Logitech's id for the old SpaceNavigator,
/// 3Dconnexion's own for the rest) gets 3Dconnexion's layout, and any other device is left alone
/// rather than guessed at.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn device_layout(device: &hidapi::HidDevice, vendor_id: u16) -> Option<Layout> {
    let mut descriptor = [0_u8; hidapi::MAX_REPORT_DESCRIPTOR_SIZE];
    let read = device.get_report_descriptor(&mut descriptor);
    if let Ok(size @ 1..) = read {
        return solidcraft_space_mouse::Descriptor::parse(descriptor.get(..size).unwrap_or_default()).layout();
    }
    let why = match read {
        Err(error) => error.to_string(),
        Ok(_) => "it is empty".to_string(),
    };
    if matches!(vendor_id, 0x046d | 0x256f) {
        log::info!("3D mouse: no report descriptor ({why}), assuming separate translation and rotation reports");
        Some(Layout::default())
    } else {
        log::debug!("3D mouse: skipping a multi-axis controller without a report descriptor ({why})");
        None
    }
}

#[cfg(target_os = "linux")]
type Calibrations = std::collections::BTreeMap<String, Calibration>;

/// What the user chose for the reader and what the reader found, shared with the egui thread.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Drivers {
    /// `SpaceMouseDriver::to_u8` of the preference.
    choice: AtomicU8,
    /// `PRESENT_SPACENAVD`, `PRESENT_DIRECT` and `PRESENT_DENIED`, as of the reader's last look.
    found: AtomicU8,
    /// Ends the reader.
    quit: AtomicBool,
    /// A change of smed's rotation lock asked for in Preferences: `LOCK_ON`, `LOCK_OFF` or 0 for none.
    lock_request: AtomicU8,
    /// What smed's display should show, set by the egui thread and sent by the reader.
    display: Mutex<Display>,
    /// The saved calibrations, by [`Source::key`]: where each device read directly rests.
    calibrations: Mutex<Calibrations>,
}

/// The display's page and whether SolidCraft's window has the focus, with what changed since the
/// reader last sent them.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Display {
    /// None until a device read through smed has been seen.
    page: Option<lcd::Page>,
    focused: bool,
    page_changed: bool,
    /// Only the page's name changed (the keys paused or running again): its environment alone is
    /// sent.
    name_changed: bool,
    /// The unavailable commands changed: smed gets the new list (an empty one too, so it stops
    /// greying).
    unavailable_changed: bool,
    focus_changed: bool,
}

#[cfg(target_os = "linux")]
const PRESENT_SPACENAVD: u8 = 1;
#[cfg(target_os = "linux")]
const PRESENT_DIRECT: u8 = 2;
#[cfg(target_os = "linux")]
const PRESENT_DENIED: u8 = 4;
#[cfg(target_os = "linux")]
const PRESENT_SMED: u8 = 8;
#[cfg(target_os = "linux")]
const LOCK_OFF: u8 = 1;
#[cfg(target_os = "linux")]
const LOCK_ON: u8 = 2;
/// How often a connected reader looks again at what is there, and how long a read of spacenavd
/// waits for a record before it checks the choice.
#[cfg(target_os = "linux")]
const LOOK_EVERY: Duration = Duration::from_secs(1);
#[cfg(target_os = "linux")]
const SPACENAVD_WAKE: Duration = Duration::from_millis(250);

#[cfg(target_os = "linux")]
impl Drivers {
    fn choice(&self) -> SpaceMouseDriver {
        SpaceMouseDriver::from_u8(self.choice.load(Ordering::Relaxed))
    }

    fn present(&self) -> DriversPresent {
        let found = self.found.load(Ordering::Relaxed);
        DriversPresent {
            smed: found & PRESENT_SMED != 0,
            spacenavd: found & PRESENT_SPACENAVD != 0,
            direct: found & PRESENT_DIRECT != 0,
            denied: found & PRESENT_DENIED != 0,
        }
    }

    /// The saved calibration of the device with these ids, read directly.
    fn calibration(&self, ids: Option<(u16, u16)>) -> Option<Calibration> {
        self.calibrations.lock().ok()?.get(&Source::Hid(ids).key()).copied()
    }

    /// The saved calibrations as of this frame.
    fn calibrate(&self, saved: &Calibrations) {
        let Ok(mut calibrations) = self.calibrations.lock() else { return };
        if *calibrations != *saved {
            calibrations.clone_from(saved);
        }
    }

    /// Asks the reader to switch smed's rotation lock.
    fn request_lock(&self, on: bool) {
        self.lock_request.store(if on { LOCK_ON } else { LOCK_OFF }, Ordering::Relaxed);
    }

    /// The lock change asked for since the last call, if any.
    fn take_lock_request(&self) -> Option<bool> {
        match self.lock_request.swap(0, Ordering::Relaxed) {
            LOCK_ON => Some(true),
            LOCK_OFF => Some(false),
            _ => None,
        }
    }

    /// The display's page and the window's focus as of this frame.
    fn show(&self, page: lcd::Page, focused: bool) {
        let Ok(mut display) = self.display.lock() else { return };
        if display.page.as_ref() != Some(&page) {
            let (same_keys, name, unavailable) = match &display.page {
                Some(shown) => (shown.tiles == page.tiles && shown.long == page.long, shown.name != page.name, shown.unavailable != page.unavailable),
                None => (false, true, !page.unavailable.is_empty()),
            };
            if same_keys {
                display.name_changed |= name;
            } else {
                display.page_changed = true;
            }
            display.unavailable_changed |= unavailable;
            display.page = Some(page);
        }
        if display.focused != focused {
            display.focused = focused;
            display.focus_changed = true;
        }
    }

    /// What to send smed for its display now: what changed since the last call, or with `fresh` (a
    /// new connection, where smed knows nothing yet) everything; a page that only changed its name,
    /// its environment alone, and one that only changed what is unavailable, that list alone. The
    /// focus goes after the page, so smed draws the new page once.
    fn take_display(&self, fresh: bool) -> Vec<smed_client::ClientMessage> {
        let Ok(mut display) = self.display.lock() else { return Vec::new() };
        let mut messages = Vec::new();
        if let Some(page) = display.page.as_ref() {
            if fresh || display.page_changed {
                messages = lcd::messages(page);
            } else if display.name_changed {
                messages.push(lcd::environments(page));
            }
            // A new connection starts with nothing greyed, so an empty list need not be sent then.
            let send_unavailable = if fresh { !page.unavailable.is_empty() } else { display.unavailable_changed };
            if send_unavailable {
                messages.push(lcd::unavailable(page));
            }
        }
        if display.page.is_some() && (fresh || display.focus_changed) {
            messages.push(smed_client::ClientMessage::Focus { on: display.focused });
        }
        if display.page.is_some() {
            display.page_changed = false;
            display.name_changed = false;
            display.unavailable_changed = false;
            display.focus_changed = false;
        }
        messages
    }

    fn publish(&self, present: DriversPresent) {
        let found = (u8::from(present.smed) * PRESENT_SMED)
            | (u8::from(present.spacenavd) * PRESENT_SPACENAVD)
            | (u8::from(present.direct) * PRESENT_DIRECT)
            | (u8::from(present.denied) * PRESENT_DENIED);
        self.found.store(found, Ordering::Relaxed);
    }
}

/// The reader that was picked.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pick {
    Spacenavd,
    Direct,
}

/// How long a direct device that failed to open stays out of the choice before it is tried again.
#[cfg(target_os = "linux")]
const UNREADABLE_RETRY: Duration = Duration::from_secs(30);

/// How long smed has to send its hello and first state after a connect: it answers a local socket in
/// milliseconds, so one that stays silent is left (as a refusal is) and the others are read.
#[cfg(target_os = "linux")]
const SMED_ANSWER: Duration = Duration::from_secs(1);

/// When the direct device last failed to open, and which nodes have had their failure said out loud:
/// a device that is there but unreadable (no permission) does not keep the choice from a daemon that
/// works, and the warning about the udev rule is made once per node, not every retry.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Unreadable {
    at: Option<Instant>,
    said: std::collections::BTreeSet<std::path::PathBuf>,
}

#[cfg(target_os = "linux")]
impl Unreadable {
    /// No device opened, `path` among them. Whether to say so: not if this node's failure was already
    /// said.
    fn failed(&mut self, path: &std::path::Path) -> bool {
        self.at = Some(Instant::now());
        self.say(path)
    }

    /// Whether to say that `path` could not be opened, without holding it against the direct reader:
    /// another device did open.
    fn say(&mut self, path: &std::path::Path) -> bool {
        self.said.insert(path.to_owned())
    }

    /// A device opened: nothing is held against it, and another node's failure is news again.
    fn opened(&mut self) {
        *self = Self::default();
    }
}

/// Whether the direct reader can be chosen: a device was found, and none just failed to open
/// (`since_failed`, how long ago, if it did): without that a device that is there but unreadable
/// (no permission) would keep winning and a working spacenavd would never be tried.
#[cfg(target_os = "linux")]
fn direct_usable(found: bool, since_failed: Option<Duration>, retry: Duration) -> bool {
    found && since_failed.is_none_or(|ago| ago >= retry)
}

/// Leave the daemon when the direct device comes back. If an earlier open failed, wait out the
/// backoff and require a successful probe before leaving.
#[cfg(target_os = "linux")]
fn switch_back(
    wanted: SpaceMouseDriver,
    pick: Option<Pick>,
    present: DriversPresent,
    failed: Option<Duration>,
    retry: Duration,
    probe: impl FnOnce() -> bool,
) -> bool {
    pick == Some(Pick::Spacenavd)
        && choose(wanted, present.spacenavd, direct_usable(present.direct, failed, retry)) == Some(Pick::Direct)
        && (failed.is_none() || probe())
}

/// Which reader to use: the one asked for when it is there, else the other, else none. Automatic
/// asks for the device itself (`/dev/hidraw`) and falls back to spacenavd when no device opens (none
/// there, no permission, still backing off after a failed open): spacenavd has been a known source of
/// trouble, and a device read directly keeps its own settings (key `hid VVVV:PPPP`) across a replug,
/// where the daemon's key is shared by whatever it reads. Direct and Spacenavd mean what they say, with
/// the other as the fallback.
#[cfg(target_os = "linux")]
fn choose(wanted: SpaceMouseDriver, spacenavd: bool, direct: bool) -> Option<Pick> {
    let first = match wanted {
        // smed is tried before this choice (`smed_wanted`); without it, Smed reads like Automatic.
        SpaceMouseDriver::Automatic | SpaceMouseDriver::Direct | SpaceMouseDriver::Smed => Pick::Direct,
        SpaceMouseDriver::Spacenavd => Pick::Spacenavd,
    };
    let there = |pick| match pick {
        Pick::Spacenavd => spacenavd,
        Pick::Direct => direct,
    };
    let other = if first == Pick::Spacenavd { Pick::Direct } else { Pick::Spacenavd };
    [first, other].into_iter().find(|&pick| there(pick))
}

/// What the reader looks at, so that a test can stand in for the machine.
#[cfg(target_os = "linux")]
trait System {
    /// Every 3D mouse there is, readable or not.
    fn find(&self) -> Vec<hidraw::Device>;
    fn daemon_exists(&self) -> bool;
    fn daemon_connect(&self) -> Option<std::os::unix::net::UnixStream>;
    fn smed_exists(&self) -> bool;
    fn smed_connect(&self) -> Option<std::os::unix::net::UnixStream>;
    /// Whether smed has a device now, asked without reading it (None: it does not answer).
    fn smed_has_device(&self) -> Option<bool>;
    fn open(&self, path: &std::path::Path) -> std::io::Result<Box<dyn std::io::Read>>;
    fn times(&self) -> Times;
}

/// The waits of the reader.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy)]
struct Times {
    /// How often a read looks again at what is there.
    look_every: Duration,
    /// How long before the next try when nothing could be read.
    retry_after: Duration,
    /// How long a device that failed to open stays out of the choice.
    unreadable_retry: Duration,
    /// How long a read of the daemon waits for a record before it checks for a change.
    wake: Duration,
    /// How long smed has to answer a connect with its hello and first state.
    smed_answer: Duration,
}

/// Opens `devices`, leaving out those that can't be: one without permission doesn't keep the others
/// from being read. `reading` says whether any is read already.
#[cfg(target_os = "linux")]
fn open_devices<S: System>(system: &S, devices: Vec<hidraw::Device>, reading: bool, unreadable: &mut Unreadable) -> Vec<Candidate<hidraw::Node>> {
    let (mut open, mut failed) = (Vec::new(), Vec::new());
    for device in devices {
        match system.open(&device.path) {
            Ok(file) => open.push((device, file)),
            Err(error) => failed.push((device.path, error)),
        }
    }
    let none = open.is_empty() && !reading;
    if !open.is_empty() && !reading {
        unreadable.opened();
    }
    for (path, error) in failed {
        let say = if none { unreadable.failed(&path) } else { unreadable.say(&path) };
        if say {
            log::warn!("3D mouse: cannot open {}: {error}. A udev rule granting the logged-in user access is needed.", path.display());
        }
    }
    open.into_iter()
        .map(|(device, file)| {
            log::info!("3D mouse: reading {}", device.path.display());
            Candidate { device: hidraw::Node::new(device.path, file), layout: device.layout, ids: device.ids, strings: Vec::new() }
        })
        .collect()
}

/// The machine itself.
#[cfg(target_os = "linux")]
struct Machine;

#[cfg(target_os = "linux")]
impl System for Machine {
    fn find(&self) -> Vec<hidraw::Device> {
        hidraw::find()
    }

    fn daemon_exists(&self) -> bool {
        spacenavd::exists()
    }

    fn daemon_connect(&self) -> Option<std::os::unix::net::UnixStream> {
        spacenavd::connect()
    }

    fn smed_exists(&self) -> bool {
        smed::exists()
    }

    fn smed_connect(&self) -> Option<std::os::unix::net::UnixStream> {
        smed::connect()
    }

    fn smed_has_device(&self) -> Option<bool> {
        let stream = smed::connect()?;
        stream.set_read_timeout(Some(SPACENAVD_WAKE)).ok()?;
        smed::has_device(stream, SMED_ANSWER)
    }

    fn open(&self, path: &std::path::Path) -> std::io::Result<Box<dyn std::io::Read>> {
        Ok(Box::new(hidraw::open(path)?))
    }

    fn times(&self) -> Times {
        Times { look_every: LOOK_EVERY, retry_after: RETRY_AFTER, unreadable_retry: UNREADABLE_RETRY, wake: SPACENAVD_WAKE, smed_answer: SMED_ANSWER }
    }
}

/// A change of driver, or the device being back, is looked at when a read goes idle (250 ms of quiet)
/// and, for the daemon's stream, at least every 250 ms while records keep arriving, so the wait is
/// bounded whatever the cap is doing.
/// Reads the 3D mouse through spacenavd or `/dev/hidrawN`, as `Drivers::choice` says (Automatic
/// is the device itself when one opens, else spacenavd, whose `spnavcfg` settings, swapped and
/// inverted axes, sensitivity, dead zones, apply then as in other programs). Read directly, every
/// 3D mouse that opens is read and the one in use followed ([`Following`]). Both reads wake up when
/// idle to see whether the choice changed, which then moves to the other reader without a restart.
/// hidraw is opened non-blocking and ends with an error when the device is unplugged; one plugged
/// in meanwhile is picked up. Opening needs permission: most distributions grant it to the
/// logged-in user for devices that carry the `uaccess` udev tag, which a rule for the 3D mouse has
/// to add. Ends when `Drivers::quit` is set.
#[cfg(target_os = "linux")]
fn reader<S: System>(ctx: Context, shared: Arc<Mutex<Reading>>, drivers: Arc<Drivers>, system: S) {
    let times = system.times();
    let mut unreadable = Unreadable::default();
    let mut told = None;
    // When smed's socket last failed to connect: a stale socket file is not tried again at once.
    let mut smed_failed: Option<Instant> = None;
    // When smed, read by Automatic, last had no device: the others are read meanwhile, and smed is
    // looked at again after a wait, or at once when it restarts.
    let mut smed_empty: Option<Instant> = None;
    while !drivers.quit.load(Ordering::Relaxed) {
        let devices = system.find();
        let present = DriversPresent {
            smed: system.smed_exists(),
            spacenavd: system.daemon_exists(),
            direct: !devices.is_empty(),
            denied: unreadable.at.is_some() && !devices.is_empty(),
        };
        drivers.publish(present);
        let wanted = drivers.choice();
        if !present.smed {
            smed_empty = None;
        }
        // smed comes first where it is wanted (Automatic and Smed): it owns the device and reports
        // all of it, long presses and its rotation lock included. Automatic leaves a smed without a
        // device for the others (another 3D mouse, or the Enterprise unplugged); Smed stays with it.
        let smed_wanted = matches!(wanted, SpaceMouseDriver::Automatic | SpaceMouseDriver::Smed);
        let smed_ready = |failed: Option<Instant>| failed.is_none_or(|at| at.elapsed() >= times.unreadable_retry);
        if smed_wanted && present.smed && smed_ready(smed_failed) && smed_ready(smed_empty) {
            if let Some(stream) = system.smed_connect() {
                smed_failed = None;
                match read_smed(&ctx, &shared, &drivers, stream, wanted, times) {
                    SmedRead::Empty => {
                        if smed_empty.is_none() {
                            log::info!("3D mouse: smed has no device; reading the others meanwhile");
                        }
                        smed_empty = Some(Instant::now());
                    }
                    // It refused the handshake (another API version), went away before answering or did
                    // not answer in time: tried again after the wait, the others are read meanwhile.
                    SmedRead::Refused => smed_failed = Some(Instant::now()),
                    SmedRead::Ended => {
                        smed_empty = None;
                        if drivers.choice() == wanted {
                            std::thread::sleep(times.retry_after);
                        }
                        continue;
                    }
                }
            } else {
                log::info!("3D mouse: smed's socket is there but does not answer; trying again later");
                smed_failed = Some(Instant::now());
            }
        }
        // The wait after a failed open is for a daemon that works to be read meanwhile; with none there
        // is nothing else to read, so the device is tried again at the usual pace.
        let since_failed = unreadable.at.filter(|_| present.spacenavd).map(|at| at.elapsed());
        let direct = direct_usable(present.direct, since_failed, times.unreadable_retry);
        let mut pick = choose(wanted, present.spacenavd, direct);
        // A socket file with no daemon behind it is no spacenavd, and then the device is tried again too.
        let daemon = if pick == Some(Pick::Spacenavd) { system.daemon_connect() } else { None };
        if pick == Some(Pick::Spacenavd) && daemon.is_none() {
            pick = choose(wanted, false, present.direct);
        }
        let asked_for = match wanted {
            SpaceMouseDriver::Automatic | SpaceMouseDriver::Smed => None,
            SpaceMouseDriver::Spacenavd => Some(Pick::Spacenavd),
            SpaceMouseDriver::Direct => Some(Pick::Direct),
        };
        if let (Some(asked), Some(pick)) = (asked_for, pick)
            && asked != pick
            && told != Some((wanted, pick))
        {
            log::info!("3D mouse: {asked:?} is not available, reading {pick:?} instead");
            told = Some((wanted, pick));
        }
        // Asked at every idle moment of a read: has the choice changed, and what is there now.
        let mut looked = Instant::now();
        let mut failed_at = unreadable.at;
        // smed went away during this read: when it comes back it is read at once, device or not yet.
        let mut smed_gone = !present.smed;
        let mut smed_restarted = false;
        let mut stop = || {
            if drivers.quit.load(Ordering::Relaxed) {
                return true;
            }
            if looked.elapsed() >= times.look_every {
                looked = Instant::now();
                let now_devices = system.find();
                let now_smed = system.smed_exists();
                smed_gone |= !now_smed;
                // smed started (its socket appeared since this read began): it is read instead, where it
                // is wanted. One that was there already, without a device or not answering (a stale
                // socket), does not interrupt the read of another device; it is looked at again after it.
                if smed_wanted && now_smed && smed_gone {
                    smed_restarted = true;
                    return true;
                }
                // A smed left for having no device is asked again after the wait, without reading it:
                // when it has one now (the Enterprise plugged in), it is read instead.
                if smed_wanted && now_smed && smed_empty.is_some_and(|at| at.elapsed() >= times.unreadable_retry) {
                    if system.smed_has_device() == Some(true) {
                        smed_restarted = true;
                        return true;
                    }
                    smed_empty = Some(Instant::now());
                }
                let now_present = DriversPresent {
                    smed: now_smed,
                    spacenavd: system.daemon_exists(),
                    direct: !now_devices.is_empty(),
                    // Not while the device itself is what is being read: it opened.
                    denied: pick != Some(Pick::Direct) && failed_at.is_some() && !now_devices.is_empty(),
                };
                drivers.publish(now_present);
                if switch_back(wanted, pick, now_present, failed_at.map(|at| at.elapsed()), times.unreadable_retry, || {
                    let opened = now_devices.iter().any(|device| system.open(&device.path).is_ok());
                    if !opened {
                        failed_at = Some(Instant::now());
                    }
                    opened
                }) {
                    return true;
                }
            }
            drivers.choice() != wanted
        };
        match (pick, daemon) {
            (Some(Pick::Spacenavd), Some(daemon)) => {
                log::info!("3D mouse: reading spacenavd, which applies the spnavcfg settings");
                if let Err(error) = daemon.set_read_timeout(Some(times.wake)) {
                    log::warn!("3D mouse: spacenavd reads cannot time out ({error}); a change of driver waits for the next event");
                }
                connected(&ctx, &shared, Source::Spacenavd);
                spacenavd::read(
                    daemon,
                    |axes| publish_held(&ctx, &shared, axes),
                    |button, down| publish_button(&ctx, &shared, button, down),
                    &mut stop,
                    times.wake,
                );
                reset(&ctx, &shared);
                // What the read found out about the device (it was tried again, and still would not
                // open) is kept for the next choice.
                unreadable.at = failed_at;
            }
            (Some(Pick::Direct), _) => {
                let open = open_devices(&system, devices, false, &mut unreadable);
                if !open.is_empty() {
                    let mut scanned = Instant::now();
                    hidraw::follow_reports(
                        open,
                        &|ids| drivers.calibration(ids),
                        |event| match event {
                            Followed::Device(ids, buttons) => follow_device(&ctx, &shared, ids, buttons),
                            Followed::Report(layout, report) => publish(&ctx, &shared, *layout, report),
                            Followed::Gone => reset(&ctx, &shared),
                        },
                        |is_read| {
                            if stop() {
                                return None;
                            }
                            if scanned.elapsed() < times.look_every {
                                return Some(Vec::new());
                            }
                            // A device plugged in since, or one that now has permission.
                            scanned = Instant::now();
                            let new = system.find().into_iter().filter(|device| !is_read(&device.path)).collect();
                            Some(open_devices(&system, new, true, &mut unreadable))
                        },
                    );
                    reset(&ctx, &shared);
                }
            }
            _ => {}
        }
        if smed_restarted {
            smed_empty = None;
            smed_failed = None;
        }
        // A new choice is taken up at once; anything else waits to try again.
        if drivers.choice() == wanted {
            std::thread::sleep(times.retry_after);
        }
    }
}

/// How a read of smed ended.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SmedRead {
    /// It went away, or the choice changed, after the handshake.
    Ended,
    /// Automatic left it for having no device.
    Empty,
    /// It refused the handshake, went away before answering, or did not answer in time.
    Refused,
}

/// Reads smed until it goes away or the choice changes: the device it reports, its motion, every key
/// short and long, and its rotation lock. A lock change asked for in Preferences is passed on. For
/// Automatic it also ends when smed has no device, so the others are read.
#[cfg(target_os = "linux")]
fn read_smed(
    ctx: &Context,
    shared: &Mutex<Reading>,
    drivers: &Drivers,
    stream: std::os::unix::net::UnixStream,
    wanted: SpaceMouseDriver,
    times: Times,
) -> SmedRead {
    log::info!("3D mouse: reading smed");
    if let Err(error) = stream.set_read_timeout(Some(times.wake)) {
        log::warn!("3D mouse: smed reads cannot time out ({error}); not reading smed");
        return SmedRead::Refused;
    }
    let mut lock = None;
    let empty = std::cell::Cell::new(false);
    let greeted = smed::read(
        stream,
        times.smed_answer,
        |event| match event {
            smed::Event::Device(device, said) => {
                lock = said.or(lock);
                match device {
                    Some(ids) => connected(ctx, shared, Source::Smed(Some(ids))),
                    None => {
                        reset(ctx, shared);
                        empty.set(wanted == SpaceMouseDriver::Automatic);
                    }
                }
                publish_lock(ctx, shared, lock);
            }
            smed::Event::Motion(axes) => publish_smed_motion(ctx, shared, axes),
            smed::Event::Key { id, long, down } => publish_smed_key(ctx, shared, id, long, down),
            smed::Event::Lock(on) => {
                lock = Some(on);
                publish_lock(ctx, shared, lock);
            }
        },
        || empty.get() || drivers.quit.load(Ordering::Relaxed) || drivers.choice() != wanted,
        || drivers.take_lock_request(),
        |fresh| drivers.take_display(fresh),
    );
    reset(ctx, shared);
    match (greeted, empty.get()) {
        (false, _) => SmedRead::Refused,
        (true, true) => SmedRead::Empty,
        (true, false) => SmedRead::Ended,
    }
}

/// macOS: the 3Dconnexion driver gives the device to its own clients only, so SolidCraft registers
/// as one. Without the driver (or with its helper not running) the HID reader above takes over.
#[cfg(target_os = "macos")]
fn start_driver_client(ctx: &Context, shared: &Arc<Mutex<Reading>>) {
    use solidcraft_3dx_client::Event;
    let (ctx, shared) = (ctx.clone(), Arc::clone(shared));
    let started = solidcraft_3dx_client::start(
        "SolidCraft",
        move |event| match event {
            Event::DeviceAdded => {
                DRIVER_CONNECTED.store(true, Ordering::Relaxed);
                connected(&ctx, &shared, Source::Driver);
            }
            Event::DeviceRemoved => {
                DRIVER_CONNECTED.store(false, Ordering::Relaxed);
                reset(&ctx, &shared);
            }
            Event::Axes { translation, rotation } => {
                if let Ok(mut reading) = shared.lock() {
                    reading.record_all(Axes { translation, rotation }, Instant::now());
                    reading.arrived = true;
                    ctx.request_repaint_after(REPAINT_EVERY);
                }
            }
            Event::Buttons(buttons) => {
                if let Ok(mut reading) = shared.lock() {
                    reading.set_buttons(ButtonSet::from_mask(buttons));
                    ctx.request_repaint_after(REPAINT_EVERY);
                }
            }
        },
        |connected| match connected {
            Ok(()) => DRIVER_REGISTERED.store(true, Ordering::Relaxed),
            Err(error) => log::info!("3D mouse: no driver client: {error}"),
        },
    );
    if let Err(error) = started {
        log::info!("3D mouse: no driver client: {error}");
    }
}

pub struct SpaceMouse {
    #[cfg(test)]
    inactive: bool,
    shared: Arc<Mutex<Reading>>,
    #[cfg(target_os = "linux")]
    drivers: Arc<Drivers>,
    last_frame: Instant,
    driver_mapping: DriverMapping,
    mapping_checked_at: Instant,
    /// Drops 3DxWare's emulated wheel while the cap moves (#1380).
    wheel: WheelGuard,
    started: Instant,
    /// The calibration as of the last frame and the device it is for, and navigation's settle as
    /// that frame left it, for the wheel filter, which runs before the app sees the frame.
    calibration: Option<(Source, Calibration)>,
    settle: Settle,
}

impl SpaceMouse {
    /// Headless lifecycle tests neither start a reader nor load the user's driver profile.
    #[cfg(test)]
    pub fn inactive() -> Self {
        let now = Instant::now();
        Self {
            inactive: true,
            shared: Arc::new(Mutex::new(Reading::new(now))),
            #[cfg(target_os = "linux")]
            drivers: Arc::new(Drivers::default()),
            last_frame: now,
            driver_mapping: without_profile(),
            mapping_checked_at: now,
            wheel: WheelGuard::default(),
            started: now,
            calibration: None,
            settle: Settle::default(),
        }
    }

    /// Starts the reader. A device that `bridge` says its own app reads is left to that app.
    pub fn start(ctx: &Context, bridge: crate::nav_bridge::Claim) -> Self {
        let now = Instant::now();
        let shared = Arc::new(Mutex::new(Reading::new(now)));
        let worker_state = Arc::clone(&shared);
        let worker_ctx = ctx.clone();
        #[cfg(target_os = "linux")]
        let drivers = Arc::new(Drivers::default());
        #[cfg(target_os = "linux")]
        let worker_drivers = Arc::clone(&drivers);
        // hidraw names no device's strings to compare (`Claim`).
        #[cfg(target_os = "linux")]
        let _ = bridge;
        let spawned = std::thread::Builder::new().name("solidcraft-3d-mouse".into()).spawn(move || {
            #[cfg(target_os = "linux")]
            reader(worker_ctx, worker_state, worker_drivers, Machine);
            #[cfg(target_os = "macos")]
            reader(worker_ctx, worker_state, bridge);
            #[cfg(target_os = "windows")]
            {
                if hid_guard("HID reader (disabled for this session)", || {
                    reader(worker_ctx.clone(), Arc::clone(&worker_state), bridge);
                })
                .is_none()
                {
                    reset(&worker_ctx, &worker_state);
                }
            }
        });
        if let Err(error) = spawned {
            log::warn!("3D mouse: reader could not start: {error}");
        }
        #[cfg(target_os = "macos")]
        start_driver_client(ctx, &shared);
        Self {
            #[cfg(test)]
            inactive: false,
            shared,
            #[cfg(target_os = "linux")]
            drivers,
            last_frame: now,
            driver_mapping: load_driver_mapping().unwrap_or_else(without_profile),
            mapping_checked_at: now,
            wheel: WheelGuard::default(),
            started: now,
            calibration: None,
            settle: Settle::default(),
        }
    }

    /// Before the app's own hook (which adds the control channel's events): with navigation on,
    /// the wheel events 3DxWare makes from the cap's motion are dropped.
    pub fn raw_input_hook(&mut self, enabled: bool, raw: &mut egui::RawInput) {
        self.raw_input_hook_at(enabled, raw, Instant::now());
    }

    fn raw_input_hook_at(&mut self, enabled: bool, raw: &mut egui::RawInput, now: Instant) {
        if !enabled {
            return;
        }
        let moving = self
            .shared
            .lock()
            .map(|reading| {
                // Only the calibration of the device being read: another's would misjudge it.
                let calibration = self.calibration.filter(|(source, _)| Some(*source) == reading.device).map(|(_, calibration)| calibration);
                // Moving as navigation reads it, with its settle and its dead zone (#32226): a lean
                // navigation has settled doesn't hold the user's wheel.
                let axes = reading.current_with(now, at_rest(calibration), settle_band(calibration));
                moving_as_navigated(axes, calibration, self.settle, reading.device.map(Source::key).as_deref())
            })
            .unwrap_or(false);
        self.wheel.filter(moving, now.duration_since(self.started).as_secs_f64(), &mut raw.events);
    }

    /// The device being read, the buttons down on it (bit N for button N + 1) and those that went
    /// down since the last call, all from one look at the reading, so a button never gets a
    /// device it did not come from.
    pub fn buttons(&self) -> solidcraft_ui_egui::space_mouse::Buttons {
        let Ok(mut reading) = self.shared.lock() else { return Default::default() };
        let taps = std::mem::take(&mut reading.taps);
        let long_taps = std::mem::take(&mut reading.long_taps);
        solidcraft_ui_egui::space_mouse::Buttons {
            device: reading.device.map(Source::key),
            down: reading.buttons,
            taps,
            long_down: reading.long_buttons,
            long_taps,
            lock: reading.lock.filter(|_| reading.device.is_some()),
            pending: !reading.buttons_known,
            generation: reading.generation,
        }
    }

    pub fn tick(&mut self, app: &mut SolveApp, ctx: &Context) {
        #[cfg(test)]
        if self.inactive {
            return;
        }
        self.tick_at(app, ctx, Instant::now());
    }

    /// smed's display: the jobs of the device it reads, and whether the window has the focus. Part of
    /// every frame; the app also runs it on its own while a file picker holds the other input, so
    /// the focus the picker takes still reaches smed.
    pub fn show_display(&self, app: &SolveApp, ctx: &Context) {
        #[cfg(target_os = "linux")]
        if let Some(device) = app.space_mouse.device.as_deref().filter(|device| device.starts_with("smed ")) {
            // Paused as the keys are for a window with the focus: without it smed shows another
            // page, and the name stays as it was.
            let paused = !solidcraft_ui_egui::space_mouse::buttons_active(app, ctx, true);
            self.drivers.show(lcd::page(app, device, paused), ctx.input(|input| input.focused));
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (app, ctx);
    }

    /// The frame at `now`. Tests pass their own clock, so a slow runner can't age a reading.
    fn tick_at(&mut self, app: &mut SolveApp, ctx: &Context, now: Instant) {
        let seconds = now.duration_since(self.last_frame).as_secs_f64();
        self.last_frame = now;
        if now.duration_since(self.mapping_checked_at) >= RETRY_AFTER {
            let updated = load_driver_mapping().unwrap_or_else(without_profile);
            if updated != self.driver_mapping {
                log::info!("3D mouse: applying updated 3DxWare axis profile");
                self.driver_mapping = updated;
            }
            self.mapping_checked_at = now;
        }
        #[cfg(target_os = "linux")]
        {
            self.drivers.choice.store(app.preferences.space_mouse_driver.to_u8(), Ordering::Relaxed);
            app.space_mouse.drivers = Some(self.drivers.present());
            self.drivers.calibrate(&app.preferences.space_mouse_calibrations);
            if let Some(on) = app.space_mouse.lock_request.take() {
                self.drivers.request_lock(on);
            }
        }
        // What the reader has published, and whether anything arrived since the last frame (taken, so
        // the next frame sees only what comes after), with the mean of the axes over the frame.
        let (reading, mean) = {
            let Ok(mut shared) = self.shared.lock() else { return };
            let seen = *shared;
            let mean = shared.take_mean(now);
            shared.arrived = false;
            (seen, mean)
        };
        app.space_mouse.device = reading.device.map(Source::key);
        // One line per connect or reconnect: which device, which read path, and what is saved for it.
        if app.space_mouse.logged_device != app.space_mouse.device {
            // Read through smed for the first time: it starts from what was saved for it read directly.
            if let Some(key) = &app.space_mouse.device
                && solidcraft_ui_egui::space_mouse::adopt_direct_settings(&mut app.preferences, key)
            {
                log::info!("3D mouse: {key} starts from the settings saved for it read directly");
            }
            if let (Some(key), Some(source)) = (&app.space_mouse.device, reading.device) {
                log::info!(
                    "3D mouse: {key} read through {} (driver setting {:?}); saved calibration: {}; calibration offered before: {}",
                    source.path(),
                    app.preferences.space_mouse_driver,
                    app.preferences.space_mouse_calibrations.contains_key(key),
                    app.preferences.space_mouse_offered.contains(key),
                );
            } else {
                log::info!("3D mouse: no device");
            }
            app.space_mouse.logged_device = app.space_mouse.device.clone();
        }
        // After the settings carried over from a direct read, so the first page shows those jobs.
        self.show_display(app, ctx);
        let calibration = calibration(app);
        self.calibration = reading.device.zip(calibration);
        // While this device is being calibrated, an axis with nothing fresh reads 0, as a HID
        // device's silence means: the old calibration's rest isn't fed back into the new one. A
        // calibration of another device doesn't count; it ends in `navigate_frame`.
        let calibrating = app.space_mouse.calibrating.as_ref().is_some_and(|(device, _)| app.space_mouse.device.as_ref() == Some(device));
        let rest = if calibrating { Axes::default() } else { at_rest(calibration) };
        app.space_mouse.retained = !reading.arrived;
        // The view moves by the frame's mean (#32226); calibration measures the device's own noise, so
        // it gets the reports as they come.
        let reading = if calibrating { reading } else { Reading { axes: mean, ..reading } };
        navigate_frame(app, ctx, self.driver_mapping, reading.current_with(now, rest, settle_band(calibration)), seconds);
        self.settle = app.space_mouse.settle;
    }
}

/// A stream that answers reads from a script, for the timeout paths.
#[cfg(all(test, target_os = "linux"))]
mod fake {
    use std::collections::VecDeque;
    use std::io::{Error, ErrorKind, Read, Result};

    enum Step {
        Data(Vec<u8>),
        Fail(ErrorKind),
        End,
    }

    #[derive(Default)]
    pub struct Script(VecDeque<Step>);

    impl Script {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn data(&mut self, bytes: &[u8]) -> &mut Self {
            self.0.push_back(Step::Data(bytes.to_vec()));
            self
        }

        pub fn timeout(&mut self, kind: ErrorKind) -> &mut Self {
            self.fail(kind)
        }

        pub fn fail(&mut self, kind: ErrorKind) -> &mut Self {
            self.0.push_back(Step::Fail(kind));
            self
        }

        pub fn end(&mut self) -> &mut Self {
            self.0.push_back(Step::End);
            self
        }
    }

    /// Past the script's last step the stream has ended.
    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            match self.0.pop_front() {
                Some(Step::Data(bytes)) => {
                    let size = bytes.len().min(buf.len());
                    buf[..size].copy_from_slice(&bytes[..size]);
                    Ok(size)
                }
                Some(Step::Fail(kind)) => Err(Error::from(kind)),
                Some(Step::End) | None => Ok(0),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ui_egui::space_mouse::{DeviceMotion, Motion};

    #[test]
    fn hid_guard_skips_a_panicking_probe_and_keeps_other_devices() {
        let devices: Vec<_> = (0..3)
            .filter_map(|id| {
                hid_guard("test device probe", || {
                    if id == 1 {
                        panic!("Slice is not null terminated");
                    }
                    Some(id)
                })
                .flatten()
            })
            .collect();
        assert_eq!(devices, [0, 2]);
        assert_eq!(hid_guard("unreadable device", || None::<u8>).flatten(), None);
    }

    #[test]
    fn hid_guard_contains_initialization_and_reader_panics() {
        let worker = std::thread::spawn(|| {
            assert!(hid_guard::<()>("test initialization", || panic!("enumeration failed")).is_none());
            assert!(hid_guard::<()>("test reader", || panic!("read failed")).is_none());
            assert_eq!(hid_guard("working reader", || 42), Some(42));
        });
        assert!(worker.join().is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_reader_asked_for_is_used_when_it_is_there_and_the_other_when_it_is_not() {
        use Pick::{Direct, Spacenavd};
        use SpaceMouseDriver::{Automatic, Direct as AskDirect, Spacenavd as AskSpacenavd};
        // (asked, spacenavd there, device there) and what is read.
        let cases = [
            (Automatic, true, true, Some(Direct)),
            (Automatic, true, false, Some(Spacenavd)),
            (Automatic, false, true, Some(Direct)),
            (Automatic, false, false, None),
            (AskSpacenavd, true, true, Some(Spacenavd)),
            (AskSpacenavd, true, false, Some(Spacenavd)),
            (AskSpacenavd, false, true, Some(Direct)),
            (AskSpacenavd, false, false, None),
            (AskDirect, true, true, Some(Direct)),
            (AskDirect, true, false, Some(Spacenavd)),
            (AskDirect, false, true, Some(Direct)),
            (AskDirect, false, false, None),
        ];
        for (asked, spacenavd, direct, expected) in cases {
            assert_eq!(choose(asked, spacenavd, direct), expected, "{asked:?}, spacenavd {spacenavd}, device {direct}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn what_the_reader_found_and_the_choice_pass_between_threads() {
        let drivers = Drivers::default();
        assert_eq!(drivers.present(), DriversPresent::default());
        for (spacenavd, direct) in [(true, false), (false, true), (true, true), (false, false)] {
            drivers.publish(DriversPresent { smed: false, spacenavd, direct, denied: false });
            assert_eq!(drivers.present(), DriversPresent { smed: false, spacenavd, direct, denied: false });
        }
        assert_eq!(drivers.choice(), SpaceMouseDriver::Automatic);
        for choice in SpaceMouseDriver::ALL {
            drivers.choice.store(choice.to_u8(), Ordering::Relaxed);
            assert_eq!(drivers.choice(), choice);
        }
    }

    /// The logical axes a reading reaches. Logical Rz rolls the view and logical Ry turns it about
    /// its vertical (`navigation::device_camera` in solidcraft-ui-egui, tested there).
    fn rotation(mapping: DriverMapping, rotation: [i16; 3]) -> [f64; 3] {
        mapping.apply(Axes { translation: [0; 3], rotation }).rotation
    }

    #[test]
    fn each_axis_keeps_its_own_age_so_stale_motion_stops() {
        // Report layouts are tested in solidcraft-space-mouse; here, what the reader keeps.
        let now = Instant::now();
        let mut reading = Reading::new(now);
        let layout = Layout::default();
        assert!(!decode_report(&[1, 1, 2], layout, &mut reading, now));
        assert_eq!(reading.current(now, Axes::default()), Axes::default());
        assert!(decode_report(&[1, 0x9c, 0xff, 0x2c, 0x01, 0, 0], layout, &mut reading, now));
        assert!(decode_report(&[2, 0, 0, 1, 0, 0xff, 0xff], layout, &mut reading, now));
        assert_eq!(reading.current(now, Axes::default()), Axes { translation: [-100, 300, 0], rotation: [0, 1, -1] });
        // Only rotation arrives again: translation goes stale, rotation stays current.
        let later = now + STALE_AFTER + Duration::from_millis(1);
        assert!(decode_report(&[2, 4, 0, 5, 0, 6, 0], layout, &mut reading, later));
        assert_eq!(reading.current(later, Axes::default()), Axes { translation: [0; 3], rotation: [4, 5, 6] });
        // A device sending all six in one report updates both at once.
        let combined = solidcraft_space_mouse::Descriptor::parse(&[
            0x05, 0x01, 0x09, 0x08, 0xA1, 0x01, 0x85, 0x01, 0x16, 0xA2, 0xFE, 0x26, 0x5E, 0x01, 0x75, 0x10, 0x95, 0x06, 0x19, 0x30, 0x29, 0x35, 0x81,
            0x02, 0xC0,
        ])
        .layout()
        .expect("six axes declared");
        let mut both = Reading::new(now);
        assert!(decode_report(&[1, 1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0], combined, &mut both, now));
        assert_eq!(both.current(now, Axes::default()), Axes { translation: [1, 2, 3], rotation: [4, 5, 6] });
    }

    #[test]
    fn a_group_spread_over_reports_keeps_the_axes_it_already_has() {
        // X in report 1, Y in report 2 (16-bit, -350..350): X arriving mustn't zero Y, and Y
        // arriving mustn't zero X.
        let split_x_y = solidcraft_space_mouse::Descriptor::parse(&[
            0x05, 0x01, 0x09, 0x08, 0xA1, 0x01, 0x16, 0xA2, 0xFE, 0x26, 0x5E, 0x01, 0x75, 0x10, 0x95, 0x01, // 1 x 16 bit, -350..350
            0x85, 0x01, 0x09, 0x30, 0x81, 0x02, // report 1: X
            0x85, 0x02, 0x09, 0x31, 0x81, 0x02, // report 2: Y
            0xC0,
        ])
        .layout()
        .expect("X and Y declared");
        let now = Instant::now();
        let mut reading = Reading::new(now);
        assert!(decode_report(&[1, 100, 0], split_x_y, &mut reading, now));
        assert!(decode_report(&[2, 200, 0], split_x_y, &mut reading, now));
        assert_eq!(reading.current(now, Axes::default()).translation, [100, 200, 0]);
        // Then only X keeps coming: Y goes stale on its own.
        let later = now + STALE_AFTER + Duration::from_millis(1);
        assert!(decode_report(&[1, 50, 0], split_x_y, &mut reading, later));
        assert_eq!(reading.current(later, Axes::default()).translation, [50, 0, 0]);
    }

    #[test]
    fn only_the_axis_itself_keeps_it_alive() {
        // 3Dconnexion's split layout, plus buttons in report 3 (one byte of bits).
        let mut layout = Layout::default();
        layout.buttons[0] =
            Some(solidcraft_space_mouse::Field { report_id: 3, bit_offset: 0, bits: 1, logical_min: 0, logical_max: 1, relative: false });
        let now = Instant::now();
        let mut reading = Reading::new(now);
        assert!(decode_report(&[1, 100, 0, 0, 0, 0, 0], layout, &mut reading, now));
        // Just before the timeout X is still there; at exactly the timeout it's stale.
        assert_eq!(reading.current(now + STALE_AFTER - Duration::from_millis(1), Axes::default()).translation, [100, 0, 0]);
        assert_eq!(reading.current(now + STALE_AFTER, Axes::default()).translation, [0; 3]);
        // Button reports and reports with an id the layout doesn't know keep coming, but neither
        // refreshes X: it goes stale on time all the same.
        for step in 1..=10 {
            let at = now + STALE_AFTER * step / 10;
            assert!(decode_report(&[3, 1], layout, &mut reading, at));
            assert!(!decode_report(&[0x17, 80], layout, &mut reading, at));
        }
        assert_eq!(reading.current(now + STALE_AFTER, Axes::default()).translation, [0; 3]);
    }

    /// A device that repeats its reading at rest asks for no frame; a reading that changes does.
    #[test]
    fn a_repeated_report_at_rest_asks_for_no_frame() {
        let ctx = Context::default();
        let shared = Mutex::new(Reading::new(Instant::now()));
        let layout = Layout::default();
        let frame = || {
            let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
            out.textures_delta.clear();
        };
        let asked = || {
            frame();
            ctx.repaint_causes().iter().any(|c| c.file.ends_with("space_mouse.rs"))
        };
        frame();
        // Report 1 carries translation (see the split-layout test).
        let report = [1, 0x9c, 0xff, 0x2c, 0x01, 0, 0];
        publish(&ctx, &shared, layout, &report);
        assert!(asked(), "a report that moves the cap asks for a frame");
        publish(&ctx, &shared, layout, &report);
        assert!(!asked(), "the same reading at rest is no news");
        publish(&ctx, &shared, layout, &[1, 0x9d, 0xff, 0x2c, 0x01, 0, 0]);
        assert!(asked(), "a changed reading asks for a frame");
    }

    /// A button press asks for a frame even though no axis moved, and a repeated report still counts
    /// as arrived (the calibration window needs that) without asking for one.
    #[test]
    fn a_button_report_asks_for_a_frame_and_a_repeat_only_marks_arrival() {
        let mut layout = Layout::default();
        layout.buttons[0] =
            Some(solidcraft_space_mouse::Field { report_id: 3, bit_offset: 0, bits: 1, logical_min: 0, logical_max: 1, relative: false });
        let ctx = Context::default();
        let shared = Mutex::new(Reading::new(Instant::now()));
        let asked = || {
            let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
            out.textures_delta.clear();
            ctx.repaint_causes().iter().any(|c| c.file.ends_with("space_mouse.rs"))
        };
        asked();
        publish(&ctx, &shared, layout, &[3, 1]);
        assert!(asked(), "a button going down asks for a frame");
        shared.lock().unwrap().arrived = false;
        publish(&ctx, &shared, layout, &[3, 1]);
        assert!(!asked(), "the same buttons again are no news");
        assert!(shared.lock().unwrap().arrived, "but the report did arrive");
    }

    /// A simulated 3D-mouse interface. Each read takes the next scripted step, a report or a
    /// timeout (empty), and sets the shared clock to the step's time. Once the script runs out,
    /// the device is unplugged.
    struct Simulated<'a> {
        clock: &'a std::cell::Cell<Instant>,
        start: Instant,
        steps: std::cell::RefCell<std::collections::VecDeque<(u64, Vec<u8>)>>,
    }

    impl ReportSource for Simulated<'_> {
        fn read_report(&self, report: &mut [u8], _timeout_ms: i32) -> Result<usize, String> {
            let (ms, bytes) = self.steps.borrow_mut().pop_front().ok_or_else(|| "unplugged".to_string())?;
            self.clock.set(self.start + Duration::from_millis(ms));
            report.get_mut(..bytes.len()).ok_or_else(|| "report too long".to_string())?.copy_from_slice(&bytes);
            Ok(bytes.len())
        }
    }

    #[derive(Debug, PartialEq)]
    enum Seen {
        /// The product id now read.
        Device(u16),
        /// The buttons it had reported down before it was read, its baseline.
        Baseline(u32),
        /// A report published, the product id read when it was, and whether it showed use.
        Report(u16, Vec<u8>, bool),
        Gone,
    }

    /// Follows simulated devices, given as (product id, scripted steps in ms), and returns what
    /// the reader was told.
    fn follow_simulated(devices: &[(u16, &[(u64, &[u8])])]) -> Vec<Seen> {
        follow_simulated_with(Layout::default(), devices)
    }

    /// As `follow_simulated`, with every device's reports laid out as `layout`.
    fn follow_simulated_with(layout: Layout, devices: &[(u16, &[(u64, &[u8])])]) -> Vec<Seen> {
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let candidates = devices
            .iter()
            .map(|(product, steps)| Candidate {
                device: Simulated {
                    clock: &clock,
                    start,
                    steps: std::cell::RefCell::new(steps.iter().map(|(ms, bytes)| (*ms, bytes.to_vec())).collect()),
                },
                layout,
                ids: Some((0x256f, *product)),
                strings: Vec::new(),
            })
            .collect();
        let (mut seen, mut read) = (Vec::new(), 0);
        follow(
            candidates,
            || clock.get(),
            |event| match event {
                Followed::Device(ids, buttons) => {
                    let (_, product) = ids.unwrap_or_default();
                    read = product;
                    seen.push(Seen::Device(product));
                    seen.extend(buttons.map(Seen::Baseline));
                }
                Followed::Report(layout, bytes) => seen.push(Seen::Report(read, bytes.to_vec(), shows_use(*layout, bytes, None))),
                Followed::Gone => seen.push(Seen::Gone),
            },
        );
        seen
    }

    const RECEIVER: u16 = 0xc652;
    const SPACEMOUSE: u16 = 0xc63a;
    const PUSH_X: &[u8] = &[1, 100, 0, 0, 0, 0, 0];
    const AT_REST: &[u8] = &[1, 0, 0, 0, 0, 0, 0];
    const TILT: &[u8] = &[2, 0, 0, 50, 0, 0, 0];

    /// #3988: a Universal Receiver with nothing paired is found first and never fails, and a wired
    /// SpaceMouse next to it was never read. The receiver is followed only until the SpaceMouse
    /// moves; the SpaceMouse's reports, its zeros included, are read from then on.
    #[test]
    fn an_idle_receiver_does_not_keep_a_spacemouse_from_being_read() {
        let receiver: &[(u64, &[u8])] = &[(0, &[]), (10, &[]), (20, &[]), (30, &[])];
        let spacemouse: &[(u64, &[u8])] = &[(5, &[]), (15, PUSH_X), (25, AT_REST), (35, TILT)];
        assert_eq!(
            follow_simulated(&[(RECEIVER, receiver), (SPACEMOUSE, spacemouse)]),
            [
                Seen::Device(RECEIVER),
                Seen::Device(SPACEMOUSE),
                Seen::Report(SPACEMOUSE, PUSH_X.to_vec(), true),
                Seen::Report(SPACEMOUSE, AT_REST.to_vec(), false),
                Seen::Report(SPACEMOUSE, TILT.to_vec(), true),
                // The receiver is unplugged first, then the SpaceMouse, the one being read.
                Seen::Gone,
            ]
        );
    }

    /// Two devices in use at once don't trade the reading: the other takes over only after the
    /// followed one has shown no use for `STALE_AFTER`. A report at rest or with an id the layout
    /// doesn't know shows no use, and only the followed device's reports are published.
    #[test]
    fn another_device_takes_over_only_once_the_followed_one_is_still() {
        let unknown_id: &[u8] = &[0x17, 80];
        let first: &[(u64, &[u8])] = &[(0, PUSH_X), (100, AT_REST), (200, &[])];
        let second: &[(u64, &[u8])] = &[(50, PUSH_X), (150, unknown_id), (250, TILT)];
        assert_eq!(
            follow_simulated(&[(0xc635, first), (SPACEMOUSE, second)]),
            [
                Seen::Device(0xc635),
                Seen::Report(0xc635, PUSH_X.to_vec(), true),
                // The second moves 50 ms after the first did: not yet. The first's own rest
                // report is read, and the second's unknown report is not.
                Seen::Report(0xc635, AT_REST.to_vec(), false),
                // 250 ms after the first last moved, the second takes over.
                Seen::Device(SPACEMOUSE),
                Seen::Report(SPACEMOUSE, TILT.to_vec(), true),
                Seen::Gone,
            ]
        );
    }

    /// One device is read as before: every report, until it fails. When the followed one of
    /// several fails, the reading is reset and the next one is read.
    #[test]
    fn a_device_that_fails_hands_the_reading_to_the_next() {
        let only: &[(u64, &[u8])] = &[(0, &[]), (1, AT_REST), (2, &[0x17, 80])];
        assert_eq!(
            follow_simulated(&[(SPACEMOUSE, only)]),
            [
                Seen::Device(SPACEMOUSE),
                Seen::Report(SPACEMOUSE, AT_REST.to_vec(), false),
                Seen::Report(SPACEMOUSE, vec![0x17, 80], false),
                Seen::Gone
            ]
        );
        let unplugged: &[(u64, &[u8])] = &[];
        let next: &[(u64, &[u8])] = &[(1, PUSH_X)];
        assert_eq!(
            follow_simulated(&[(SPACEMOUSE, unplugged), (RECEIVER, next)]),
            [Seen::Device(SPACEMOUSE), Seen::Gone, Seen::Device(RECEIVER), Seen::Report(RECEIVER, PUSH_X.to_vec(), true), Seen::Gone]
        );
        assert_eq!(follow_simulated(&[]), []);
    }

    /// A button press that makes a device the one in use is a press. The buttons it reported while
    /// another was read are its baseline; the reader keeps them, so the press isn't taken for a
    /// button already held, as a device's first button report is.
    #[test]
    fn a_press_that_takes_over_counts_as_a_press() {
        let mut layout = Layout::default();
        layout.buttons[0] =
            Some(solidcraft_space_mouse::Field { report_id: 3, bit_offset: 0, bits: 1, logical_min: 0, logical_max: 1, relative: false });
        let (none_down, first_down): (&[u8], &[u8]) = (&[3, 0], &[3, 1]);
        let receiver: &[(u64, &[u8])] = &[(0, &[]), (10, &[]), (20, &[])];
        let spacemouse: &[(u64, &[u8])] = &[(5, none_down), (15, first_down), (25, &[])];
        assert_eq!(
            follow_simulated_with(layout, &[(RECEIVER, receiver), (SPACEMOUSE, spacemouse)]),
            [Seen::Device(RECEIVER), Seen::Device(SPACEMOUSE), Seen::Baseline(0), Seen::Report(SPACEMOUSE, first_down.to_vec(), true), Seen::Gone,]
        );
        // What the reader does with that: the press after the baseline is a tap.
        let mut reading = Reading { buttons_known: false, ..Reading::new(Instant::now()) };
        reading.set_buttons(ButtonSet::EMPTY);
        assert!(decode_report(first_down, layout, &mut reading, Instant::now()));
        assert_eq!((reading.buttons, reading.taps), (ButtonSet::of(1), ButtonSet::of(1)));
        // Without one, the same report is the baseline: held, not pressed.
        let mut unseen = Reading { buttons_known: false, ..Reading::new(Instant::now()) };
        assert!(decode_report(first_down, layout, &mut unseen, Instant::now()));
        assert_eq!((unseen.buttons, unseen.taps), (ButtonSet::of(1), ButtonSet::EMPTY));
    }

    #[test]
    fn a_held_reading_stays_until_the_next_one_and_a_hid_reading_goes_stale() {
        let now = Instant::now();
        let axes = Axes { translation: [0, 200, 0], rotation: [0; 3] };
        let later = now + STALE_AFTER * 20;
        // spacenavd sends nothing while the values stay the same: the push lasts.
        let held = Reading { axes, held: true, ..Reading::new(now) };
        assert_eq!(held.current(later, Axes::default()), axes);
        // A HID device repeats its report: silence means the cap, or the device, is gone.
        let hid = Reading { axes, ..Reading::new(now) };
        assert_eq!(hid.current(later, Axes::default()), Axes::default());
    }

    #[test]
    fn a_held_reading_near_rest_settles_after_the_timeout() {
        // The last records of seven releases from tangency-labs/solidcraft#3523: spacenavd sends
        // nothing after them.
        let leftovers = [
            [15, -60, 13, 59, 34, 129],
            [-12, -69, 4, -26, 7, -6],
            [0, -45, -3, 16, 8, -60],
            [-31, 27, 22, -5, 6, -10],
            [0, -30, -3, 3, -6, 0],
            [5, 32, -2, 43, -8, 12],
            [3, 2, -22, 3, 6, 5],
        ];
        let now = Instant::now();
        for [x, y, z, rx, ry, rz] in leftovers {
            let axes = Axes { translation: [x, y, z], rotation: [rx, ry, rz] };
            let held = Reading { axes, held: true, ..Reading::new(now) };
            assert_eq!(held.current(now + HELD_SETTLE_AFTER - Duration::from_millis(1), Axes::default()), axes);
            assert_eq!(held.current(now + HELD_SETTLE_AFTER, Axes::default()), Axes::default());
        }
    }

    /// Unplug and replug under a driver choice of Direct: the daemon is read while the device is
    /// away, and the read ends when the device is back, so the device's own key, and with it the saved
    /// calibration, applies again (it stayed on the daemon, whose key has no calibration, before).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_replugged_device_takes_the_reading_back_from_the_daemon_it_fell_back_to() {
        use SpaceMouseDriver::{Direct, Spacenavd};
        let both = DriversPresent { smed: false, spacenavd: true, direct: true, denied: false };
        let only_daemon = DriversPresent { smed: false, spacenavd: true, direct: false, denied: false };
        // Direct asked for, unplugged: the daemon is read. It comes back: switch.
        let pick = choose(Direct, true, false);
        assert_eq!(pick, Some(Pick::Spacenavd));
        assert!(switch_back(Direct, pick, both, None, UNREADABLE_RETRY, || panic!("no failed open to retry")));
        assert!(!switch_back(Direct, pick, only_daemon, None, UNREADABLE_RETRY, || false), "still away");
        // A device that was there at the start (but could not be opened) does not make the read flap.
        assert!(!switch_back(Direct, pick, both, Some(Duration::ZERO), UNREADABLE_RETRY, || true));
        // Within the backoff after a failed open, not yet.
        assert!(!switch_back(Direct, pick, both, Some(Duration::from_secs(1)), UNREADABLE_RETRY, || true));
        // Spacenavd, asked for, keeps the daemon whatever else appears.
        assert!(!switch_back(Spacenavd, Some(Pick::Spacenavd), both, None, UNREADABLE_RETRY, || true));
        // The key a replugged device gets is its ids, whatever hidraw node it comes up on.
        assert_eq!(Source::Hid(Some((0x046d, 0xc62b))).key(), "hid 046d:c62b");
    }

    /// Automatic reads the device whenever it opens, calibrated or not, and the daemon only when no device
    /// does; Direct and Spacenavd keep meaning what they say.
    #[cfg(target_os = "linux")]
    #[test]
    fn automatic_reads_the_device_when_it_opens_and_otherwise_the_daemon() {
        use SpaceMouseDriver::{Automatic, Direct, Spacenavd};
        // Both live: the device.
        assert_eq!(choose(Automatic, true, true), Some(Pick::Direct));
        // The device does not open (no permission, backing off): the daemon, under its own key.
        let unopenable = direct_usable(true, Some(Duration::from_secs(1)), UNREADABLE_RETRY);
        assert_eq!(choose(Automatic, true, unopenable), Some(Pick::Spacenavd));
        // Only one source is there: that one. Neither: nothing.
        assert_eq!(choose(Automatic, false, true), Some(Pick::Direct));
        assert_eq!(choose(Automatic, true, false), Some(Pick::Spacenavd));
        assert_eq!(choose(Automatic, false, false), None);
        // Asked for explicitly, they mean what they say.
        assert_eq!(choose(Spacenavd, true, true), Some(Pick::Spacenavd));
        assert_eq!(choose(Direct, true, true), Some(Pick::Direct));
        // The replug path: unplugged -> daemon, replugged -> the read ends and the device is taken.
        let (both, only_daemon) = (
            DriversPresent { smed: false, spacenavd: true, direct: true, denied: false },
            DriversPresent { smed: false, spacenavd: true, direct: false, denied: false },
        );
        let pick = choose(Automatic, true, false);
        assert_eq!(pick, Some(Pick::Spacenavd));
        assert!(!switch_back(Automatic, pick, only_daemon, None, UNREADABLE_RETRY, || false), "still away");
        assert!(switch_back(Automatic, pick, both, None, UNREADABLE_RETRY, || false), "back");
        assert!(!switch_back(Automatic, pick, both, Some(Duration::from_secs(1)), UNREADABLE_RETRY, || true), "backing off after a failed open");
        // Already reading the device: nothing to switch.
        assert!(!switch_back(Automatic, Some(Pick::Direct), both, None, UNREADABLE_RETRY, || true));
        // Spacenavd, asked for, is never left for the device.
        assert!(!switch_back(Spacenavd, Some(Pick::Spacenavd), both, None, UNREADABLE_RETRY, || true));
    }

    /// A failed device takes over from the daemon only after its backoff expires and a probe succeeds.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_device_that_failed_to_open_ends_the_daemon_read_only_after_a_successful_probe() {
        use SpaceMouseDriver::{Automatic, Direct, Spacenavd};
        let both = DriversPresent { smed: false, spacenavd: true, direct: true, denied: false };
        let wait = UNREADABLE_RETRY;
        let daemon = Some(Pick::Spacenavd);
        let no_probe = || panic!("the reader must not probe the device");
        for wanted in [Direct, Automatic] {
            assert!(!switch_back(wanted, daemon, both, Some(wait - Duration::from_nanos(1)), wait, no_probe), "{wanted:?}: inside the wait");
            assert!(!switch_back(wanted, daemon, both, Some(wait), wait, || false), "{wanted:?}: the device still cannot be opened");
            assert!(switch_back(wanted, daemon, both, Some(wait), wait, || true), "{wanted:?}: the device can be opened");
            assert!(!switch_back(wanted, Some(Pick::Direct), both, Some(wait), wait, no_probe), "{wanted:?}: already reading the device");
        }
        // Spacenavd, asked for, stays on the daemon whatever the wait.
        assert!(!switch_back(Spacenavd, daemon, both, Some(wait), wait, no_probe));
        // A device read directly because there was no daemon is not given up when one appears.
        assert!(!switch_back(Automatic, Some(Pick::Direct), both, None, wait, no_probe));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_direct_device_that_cannot_be_opened_gives_way_to_a_working_daemon_for_a_while() {
        use SpaceMouseDriver::{Automatic, Direct, Spacenavd};
        for wanted in [Automatic, Spacenavd, Direct] {
            // Found, but the open just failed: the daemon is used, whichever was asked for.
            let ok = direct_usable(true, Some(Duration::from_secs(1)), UNREADABLE_RETRY);
            assert!(!ok);
            assert_eq!(choose(wanted, true, ok), Some(Pick::Spacenavd), "{wanted:?}");
        }
        // Found and never failed: Direct wins when asked for. After the wait it is tried again.
        assert_eq!(choose(Direct, true, direct_usable(true, None, UNREADABLE_RETRY)), Some(Pick::Direct));
        assert_eq!(choose(Direct, true, direct_usable(true, Some(UNREADABLE_RETRY), UNREADABLE_RETRY)), Some(Pick::Direct));
        // Not found is not usable however long ago.
        assert!(!direct_usable(false, None, UNREADABLE_RETRY));
        // With no daemon either, nothing is read rather than a loop on the device that fails.
        assert_eq!(choose(Direct, false, false), None);
    }

    #[test]
    fn the_held_settle_band_follows_the_calibrated_travel() {
        let axis = |source, full: [u16; 2]| solidcraft_space_mouse::AxisCalibration { source, reversed: false, rest: 0, dead_zone: 0, full };
        let calibration =
            |full| Calibration { dead_zone_share: 0.0, kind: Default::default(), axes: std::array::from_fn(|source| axis(source, [full; 2])) };
        assert_eq!(settle_band(None), Some(HELD_SETTLE_BAND));
        assert_eq!(settle_band(Some(calibration(350))), Some(HELD_SETTLE_BAND));
        assert_eq!(settle_band(Some(calibration(3500))), Some(HELD_SETTLE_BAND));
        assert_eq!(settle_band(Some(calibration(50))), Some(21));
        // A sustained full push on a cap whose full travel is 50 stays a full push.
        let now = Instant::now();
        let push = Axes { translation: [50, 0, 0], rotation: [0; 3] };
        let held = Reading { axes: push, held: true, ..Reading::new(now) };
        let later = now + HELD_SETTLE_AFTER * 4;
        assert_eq!(held.current_with(later, Axes::default(), settle_band(Some(calibration(50)))), push);
        // While the same reading on an ordinary cap (full 350) is a leftover and settles.
        assert_eq!(held.current_with(later, Axes::default(), settle_band(Some(calibration(350)))), Axes::default());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_reachable_daemon_is_not_a_device_until_it_sends_a_record() {
        let ctx = Context::default();
        let shared = Mutex::new(Reading::new(Instant::now()));
        connected(&ctx, &shared, Source::Spacenavd);
        assert_eq!(shared.lock().unwrap().device, None, "a socket that answers is no evidence");
        publish_held(&ctx, &shared, Axes::default());
        assert_eq!(shared.lock().unwrap().device, Some(Source::Spacenavd), "the first record is");
        // A button record is evidence too.
        connected(&ctx, &shared, Source::Spacenavd);
        assert_eq!(shared.lock().unwrap().device, None);
        publish_button(&ctx, &shared, 2, true);
        assert_eq!(shared.lock().unwrap().device, Some(Source::Spacenavd));
        // An opened device is evidence at once.
        connected(&ctx, &shared, Source::Hid(Some((0x046d, 0xc62b))));
        assert_eq!(shared.lock().unwrap().device, Some(Source::Hid(Some((0x046d, 0xc62b)))));
        // Gone, and nothing again.
        reset(&ctx, &shared);
        assert_eq!(shared.lock().unwrap().device, None);
    }

    #[test]
    fn a_tap_between_two_frames_is_still_a_press_and_ends_with_nothing_held() {
        let mut reading = Reading::new(Instant::now());
        // Down and up before the UI looks: the mask is back to zero, the press is not lost.
        reading.set_buttons(ButtonSet::of(3));
        reading.set_buttons(ButtonSet::EMPTY);
        assert_eq!((reading.buttons, reading.taps), (ButtonSet::EMPTY, ButtonSet::of(3)));
        // Holding, then more taps, accumulate until taken; held buttons are not new taps.
        reading.set_buttons(ButtonSet::of(1));
        reading.set_buttons(ButtonSet::of(1));
        assert_eq!(reading.taps, ButtonSet::of(1) | ButtonSet::of(3));
    }

    #[test]
    fn a_trackballs_held_reading_never_settles_but_a_caps_and_an_uncalibrated_devices_do() {
        let now = Instant::now();
        let axes = Axes { translation: [40, 0, 0], rotation: [0; 3] };
        let held = Reading { axes, held: true, ..Reading::new(now) };
        let later = now + HELD_SETTLE_AFTER * 4;
        let calibration = |kind| {
            let axis = |source| solidcraft_space_mouse::AxisCalibration { source, reversed: false, rest: 0, dead_zone: 0, full: [350; 2] };
            Calibration { dead_zone_share: 0.0, kind, axes: std::array::from_fn(axis) }
        };
        for (calibration, settles_to_rest) in [
            (None, true),
            (Some(calibration(solidcraft_space_mouse::Kind::ReturnToCenter)), true),
            (Some(calibration(solidcraft_space_mouse::Kind::Trackball)), false),
        ] {
            let read = held.current_with(later, Axes::default(), settle_band(calibration));
            assert_eq!(read == Axes::default(), settles_to_rest, "{calibration:?}");
        }
    }

    #[test]
    fn a_settled_held_reading_reads_as_the_devices_own_rest() {
        let now = Instant::now();
        let rest = Axes { translation: [10, -8, 0], rotation: [0, 5, 0] };
        // 40 from zero on X, but only 30 from this device's rest.
        let held = Reading { axes: Axes { translation: [40, -8, 0], rotation: [0, 5, 0] }, held: true, ..Reading::new(now) };
        assert_eq!(held.current(now + HELD_SETTLE_AFTER, rest), rest);
    }

    #[test]
    fn a_firm_held_push_stays_however_long_it_lasts() {
        let now = Instant::now();
        let later = now + Duration::from_secs(10);
        let push = Axes { translation: [0, 350, 0], rotation: [0; 3] };
        let held = Reading { axes: push, held: true, ..Reading::new(now) };
        assert_eq!(held.current(later, Axes::default()), push);
        // One firm axis keeps the small ones with it.
        let mixed = Axes { translation: [5, 300, -10], rotation: [3, 0, 20] };
        let held = Reading { axes: mixed, held: true, ..Reading::new(now) };
        assert_eq!(held.current(later, Axes::default()), mixed);
        // The band is per reading, edge included: at it is a leftover, one past it is a hold.
        let band = HELD_SETTLE_BAND as i16;
        let twist = |value| Reading { axes: Axes { translation: [0; 3], rotation: [0, 0, value] }, held: true, ..Reading::new(now) };
        assert_eq!(twist(band).current(later, Axes::default()), Axes::default());
        assert_eq!(twist(band + 1).current(later, Axes::default()).rotation, [0, 0, band + 1]);
    }

    /// spacenavd sends no record once the cap is back, only the last leftover. A release (the cap
    /// springing back, the records falling fast) settles at once; a steady hold, sending nothing new
    /// because nothing changes, isn't cut for a full second: it was cut after half a second, which
    /// stopped slow, steady moves (#32226).
    #[cfg(target_os = "linux")]
    #[test]
    fn spacenavd_a_release_settles_at_once_and_a_steady_hold_is_kept() {
        let ctx = Context::default();
        let ms = |n| Duration::from_millis(n);
        let read = |shared: &Mutex<Reading>, at: Instant| shared.lock().unwrap().current(at, Axes::default());
        let twist = |value| Axes { translation: [0; 3], rotation: [0, 0, value] };
        // Held at 300 for 100 ms, then let go: the cap springs back, the last record 129.
        let shared = Mutex::new(Reading::new(Instant::now()));
        let t0 = Instant::now();
        for step in 0..12 {
            publish_held_at(&ctx, &shared, twist(300), t0 + ms(8 * step));
        }
        let mut last = t0 + ms(88);
        for value in [250, 180, 129] {
            last += ms(8);
            publish_held_at(&ctx, &shared, twist(value), last);
        }
        assert!(shared.lock().unwrap().released, "the fall is a release");
        assert_eq!(read(&shared, last + ms(50)), twist(129), "a moment of leftover");
        assert_eq!(read(&shared, last + RELEASED_SETTLE_AFTER), Axes::default(), "then rest, quickly");
        // A steady, gentle hold: 120 with a wobble of 2, then nothing new (nothing changed).
        let shared = Mutex::new(Reading::new(Instant::now()));
        let mut last = t0;
        for step in 0..40 {
            last = t0 + ms(8 * step);
            publish_held_at(&ctx, &shared, twist(if step % 2 == 0 { 120 } else { 118 }), last);
        }
        assert!(!shared.lock().unwrap().released);
        assert_eq!(read(&shared, last + ms(500)), twist(118), "half a second of steady hold is still a hold");
        assert_eq!(read(&shared, last + HELD_SETTLE_AFTER), Axes::default(), "a leftover whose fall wasn't seen still settles");
        // Easing off slowly, from 140 to 100 over a second, is not a release at any record.
        let shared = Mutex::new(Reading::new(Instant::now()));
        for step in 0..=125_u16 {
            let value = 140 - i16::try_from(step * 40 / 125).unwrap();
            publish_held_at(&ctx, &shared, twist(value), t0 + ms(8 * u64::from(step)));
            assert!(!shared.lock().unwrap().released, "step {step}: {value}");
        }
    }

    #[test]
    fn applies_3dxware_axis_swaps_and_reversals() {
        let profile = br#"
            <AppCfg><Devices><Device><AxisBank>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_X</ActionID></Input><Output><ActionID>HIDMultiAxis_X</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Y</ActionID></Input><Output><ActionID>HIDMultiAxis_Z</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Z</ActionID></Input><Output><ActionID>HIDMultiAxis_Y</ActionID><Reversed>true</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Rx</ActionID></Input><Output><ActionID>HIDMultiAxis_Rx</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Ry</ActionID></Input><Output><ActionID>HIDMultiAxis_Rz</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Rz</ActionID></Input><Output><ActionID>HIDMultiAxis_Ry</ActionID><Reversed>true</Reversed></Output></Axis>
            </AxisBank></Device></Devices></AppCfg>
        "#;
        let mapping = parse_driver_mapping(profile).expect("valid 3DxWare profile");
        let motion = mapping.apply(Axes { translation: [350, 0, 350], rotation: [350, 0, 350] });
        assert_eq!(motion.translation, [1.0, -1.0, 0.0]);
        assert_eq!(motion.rotation, [1.0, -1.0, 0.0]);
    }

    #[test]
    fn without_a_profile_the_drivers_object_mode_axes_are_used() {
        // 3DxWare's object-mode mapping, as a profile (#1172: confirmed on a SpaceMouse Compact).
        let object_mode = br#"
            <AppCfg><Devices><Device><AxisBank>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_X</ActionID></Input><Output><ActionID>HIDMultiAxis_X</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Y</ActionID></Input><Output><ActionID>HIDMultiAxis_Y</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Z</ActionID></Input><Output><ActionID>HIDMultiAxis_Z</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Rx</ActionID></Input><Output><ActionID>HIDMultiAxis_Rx</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Ry</ActionID></Input><Output><ActionID>HIDMultiAxis_Rz</ActionID><Reversed>true</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Rz</ActionID></Input><Output><ActionID>HIDMultiAxis_Ry</ActionID><Reversed>true</Reversed></Output></Axis>
            </AxisBank></Device></Devices></AppCfg>
        "#;
        let profile = parse_driver_mapping(object_mode).expect("valid 3DxWare profile");
        // On every platform (#1172 on Linux, #1380 on Windows).
        assert_eq!(without_profile(), profile);
        // Tilting the cap rolls the view and twisting it spins it, as with the driver.
        assert_eq!(rotation(without_profile(), [0, 350, 0]), [0.0, 0.0, -1.0]);
        assert_eq!(rotation(without_profile(), [0, 0, 350]), [0.0, -1.0, 0.0]);
    }

    #[test]
    fn mapped_roll_and_spin_reach_the_roll_and_turn_axes() {
        let profile = br#"
            <AppCfg><Devices><Device><AxisBank>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Ry</ActionID></Input><Output><ActionID>HIDMultiAxis_Rz</ActionID><Reversed>false</Reversed></Output></Axis>
              <Axis><Enabled>true</Enabled><Input><ActionID>HIDMultiAxis_Rz</ActionID></Input><Output><ActionID>HIDMultiAxis_Ry</ActionID><Reversed>true</Reversed></Output></Axis>
            </AxisBank></Device></Devices></AppCfg>
        "#;
        let mapping = parse_driver_mapping(profile).expect("valid 3DxWare profile");
        // The physical roll reaches the roll axis only, and the physical spin the turn only.
        assert_eq!(rotation(mapping, [0, 350, 0]), [0.0, 0.0, 1.0]);
        assert_eq!(rotation(mapping, [0, 0, 350]), [0.0, -1.0, 0.0]);
    }

    #[test]
    fn each_frame_hands_the_view_its_motion_through_the_drivers_mapping() {
        // The reader's latest tilt, and a profile that makes tilt roll: the frame's motion rolls.
        // The frame runs at the reading's own time, so a slow runner can't let the reading go stale.
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let now = Instant::now();
        let mut reading = Reading::new(now);
        reading.axes.rotation = [0, 350, 0];
        let mut mouse = SpaceMouse {
            inactive: false,
            shared: Arc::new(Mutex::new(reading)),
            #[cfg(target_os = "linux")]
            drivers: Arc::default(),
            last_frame: now - Duration::from_millis(20),
            driver_mapping: DriverMapping::object_mode(),
            mapping_checked_at: now,
            wheel: WheelGuard::default(),
            started: now,
            calibration: None,
            settle: Settle::default(),
        };
        // A window that has run a frame with focus, as the app's always has by now.
        let ctx = Context::default();
        // Clear the frame's texture changes, or dropping them panics in debug builds (as in #60).
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        mouse.tick_at(&mut app, &ctx, now);
        let DeviceMotion { motion, seconds } = app.viewport.device_motion.expect("the frame hands the page its motion");
        assert_eq!(motion, Motion { translation: [0.0; 3], rotation: [0.0, 0.0, -1.0] });
        assert!(seconds > 0.0);
    }

    /// A frame moves by the mean of what the device reported over it, every report weighted by how
    /// long it stood, not by whichever report came last (#32226).
    #[test]
    fn a_frame_takes_the_mean_of_the_reports_in_it() {
        let t0 = Instant::now();
        let ms = |n| Duration::from_millis(n);
        let mut reading = Reading::new(t0);
        reading.record(0, 100, t0);
        reading.record(3, 0, t0);
        reading.record(0, 200, t0 + ms(8));
        assert_eq!(reading.take_mean(t0 + ms(16)).translation[0], 150, "half the frame at 100, half at 200");
        // The next frame starts where that one ended: the 200 stood through all of it.
        assert_eq!(reading.take_mean(t0 + ms(32)).translation[0], 200);
        // Rotation in its own report counts from when it came: 0 for 4 ms, then -80 for 12.
        reading.record(3, -80, t0 + ms(36));
        let mean = reading.take_mean(t0 + ms(48));
        assert_eq!((mean.translation[0], mean.rotation[0]), (200, -60));
        // After an idle spell (nothing took the reading for longer than the window), the first frame
        // of a push isn't diluted by the rest before it.
        reading.record(0, 0, t0 + ms(50));
        reading.record(0, 300, t0 + ms(1000));
        assert_eq!(reading.take_mean(t0 + ms(1010)).translation[0], 300);
        // No time at all: the latest values.
        assert_eq!(reading.take_mean(t0 + ms(1010)).translation[0], 300);
    }

    /// The 0 an axis starts at is no reading of the device's: a device resting at 100 whose first
    /// report comes partway through the frame reads 100 for that frame, not 50, and an axis that
    /// hasn't reported reads as it stands (#32226).
    #[test]
    fn a_frames_mean_starts_at_each_axis_first_report() {
        let t0 = Instant::now();
        let ms = |n| Duration::from_millis(n);
        let mut reading = Reading::new(t0);
        reading.record(0, 100, t0 + ms(8));
        let mean = reading.take_mean(t0 + ms(16));
        assert_eq!(mean.translation, [100, 0, 0]);
        // Reported values still average: 100 for 8 ms, then 200 for 8.
        reading.record(0, 200, t0 + ms(24));
        assert_eq!(reading.take_mean(t0 + ms(32)).translation[0], 150);
        // An axis set without a report (a source that publishes whole readings): as it stands.
        reading.axes.rotation = [0, 350, 0];
        assert_eq!(reading.take_mean(t0 + ms(48)).rotation, [0, 350, 0]);
    }

    /// The frame reads its clock before it takes the reading, so a report can come after the
    /// frame's time: the mean runs to that report, so a steady reading stays itself, and the next
    /// frame's mean starts there rather than before a report already counted (#32226).
    #[test]
    fn a_report_later_than_the_frames_clock_does_not_inflate_the_mean() {
        let t0 = Instant::now();
        let ms = |n| Duration::from_millis(n);
        let mut reading = Reading::new(t0);
        reading.record(0, 100, t0);
        // The frame read its clock at 20 ms; the reader recorded at 25 ms before the frame took the lock.
        reading.record(0, 100, t0 + ms(25));
        assert_eq!(reading.take_mean(t0 + ms(20)).translation[0], 100);
        assert_eq!(reading.since, t0 + ms(25), "the next mean starts at the report, not behind it");
        reading.record(0, 200, t0 + ms(33));
        assert_eq!(reading.take_mean(t0 + ms(41)).translation[0], 150);
    }

    /// The view gets the frame's mean; the calibration window, which measures the device's own
    /// noise, gets the reports as they come.
    #[test]
    fn the_view_gets_the_frames_mean_and_calibration_the_latest_report() {
        use solidcraft_space_mouse::{Kind, Wizard};
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        for calibrating in [false, true] {
            let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
            app.home.open = false;
            let t0 = Instant::now();
            let mut reading = Reading { device: Some(DEVICE), ..Reading::new(t0) };
            reading.record(1, 100, t0);
            reading.record(1, 300, t0 + Duration::from_millis(10));
            if calibrating {
                app.space_mouse.calibrating = Some((DEVICE.key(), Wizard::new(Kind::ReturnToCenter)));
            }
            let mut mouse = mouse(reading, t0);
            mouse.tick_at(&mut app, &ctx, t0 + Duration::from_millis(20));
            let want = if calibrating { 300 } else { 200 };
            assert_eq!(app.space_mouse.raw.translation[1], want, "calibrating {calibrating}");
        }
    }

    fn wheel() -> egui::Event {
        egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -1.0),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
        }
    }

    fn mouse(reading: Reading, now: Instant) -> SpaceMouse {
        SpaceMouse {
            inactive: false,
            shared: Arc::new(Mutex::new(reading)),
            #[cfg(target_os = "linux")]
            drivers: Arc::default(),
            last_frame: now,
            driver_mapping: DriverMapping::object_mode(),
            mapping_checked_at: now,
            wheel: WheelGuard::default(),
            started: now,
            calibration: None,
            settle: Settle::default(),
        }
    }

    const DEVICE: Source = Source::Hid(Some((0x1234, 0x5678)));

    /// A device whose raw axes all rest at 100, calibrated as such.
    fn resting_at_100() -> Calibration {
        Calibration {
            dead_zone_share: 0.0,
            kind: Default::default(),
            axes: std::array::from_fn(|source| solidcraft_space_mouse::AxisCalibration {
                source,
                reversed: false,
                rest: 100,
                dead_zone: 0,
                full: [350; 2],
            }),
        }
    }

    #[test]
    fn a_calibrated_device_resting_off_zero_leaves_the_wheel_alone() {
        // Read raw, X at 100 is the cap pushed past the dead zone: the wheel is dropped.
        let now = Instant::now();
        let mut resting = Reading::new(now);
        resting.device = Some(DEVICE);
        resting.axes = Axes { translation: [100; 3], rotation: [100; 3] };
        let wheel_kept = |calibration| {
            let mut mouse = mouse(resting, now);
            mouse.calibration = calibration;
            let mut raw = egui::RawInput { events: vec![wheel()], ..Default::default() };
            mouse.raw_input_hook_at(true, &mut raw, now);
            raw.events.len() == 1
        };
        assert!(!wheel_kept(None));
        // Calibrated, it's at rest, so the wheel is the user's.
        assert!(wheel_kept(Some((DEVICE, resting_at_100()))));
        // Another device's calibration, kept from the last frame, isn't used for this one.
        assert!(!wheel_kept(Some((Source::Hid(Some((0x256f, 0xc63a))), resting_at_100()))));
    }

    /// A hand leaning on a calibrated cap, held still, that navigation has settled leaves the wheel
    /// the user's: the filter judges the cap with navigation's settle as the last frame left it, not
    /// only its dead zone, which a calibrated device doesn't add (#32226). A new push still drops it.
    #[test]
    fn a_lean_navigation_has_settled_leaves_the_wheel_alone() {
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        // Raw 14 past a measured dead zone of 12: calibrated to 1, under every dead zone but none.
        let calibration = Calibration {
            dead_zone_share: 0.0,
            kind: solidcraft_space_mouse::Kind::ReturnToCenter,
            axes: std::array::from_fn(|source| solidcraft_space_mouse::AxisCalibration {
                source,
                reversed: false,
                rest: 0,
                dead_zone: 12,
                full: [350; 2],
            }),
        };
        app.preferences.space_mouse_calibrations.insert(DEVICE.key(), calibration);
        let t0 = Instant::now();
        let mut reading = Reading::new(t0);
        reading.device = Some(DEVICE);
        let mut mouse = mouse(reading, t0);
        let report = |mouse: &SpaceMouse, x, at| mouse.shared.lock().unwrap().record(0, x, at);
        let wheel_kept = |mouse: &mut SpaceMouse, at| {
            let mut raw = egui::RawInput { events: vec![wheel()], ..Default::default() };
            mouse.raw_input_hook_at(true, &mut raw, at);
            raw.events.len() == 1
        };
        let ms = |n| Duration::from_millis(n);
        // A frame before the lean, as the app runs them from the moment a device connects: the
        // frame is where the filter learns the device's calibration.
        mouse.tick_at(&mut app, &ctx, t0);
        // The device repeats the lean, so it never goes stale, frame after frame. Fresh, it is a
        // push: a calibrated device adds no dead zone, so its 1 is motion until it has held still.
        let mut at = t0 + ms(16);
        report(&mouse, 14, at);
        assert!(!wheel_kept(&mut mouse, at), "a fresh lean");
        for _ in 0..40 {
            at += ms(16);
            report(&mouse, 14, at);
            mouse.tick_at(&mut app, &ctx, at);
        }
        // Wheel turns, frame after frame, with the lean still reported: each one is the user's.
        for _ in 0..3 {
            at += ms(16);
            report(&mouse, 14, at);
            assert!(wheel_kept(&mut mouse, at), "the settled lean doesn't hold the wheel");
            mouse.tick_at(&mut app, &ctx, at);
        }
        // A gentle new push is motion again, before any frame has seen it.
        at += ms(16);
        report(&mouse, 40, at);
        assert!(!wheel_kept(&mut mouse, at));
    }

    #[test]
    fn a_calibrated_device_resting_off_zero_doesnt_drift_when_nothing_fresh_arrives() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        app.preferences.space_mouse_calibrations.insert(DEVICE.key(), resting_at_100());
        // A window that has run a frame with focus, as the app's always has by now.
        let ctx = Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |_| {});
        frame.textures_delta.clear();
        let motion = |app: &mut SolveApp, reading: Reading, now: Instant| {
            let mut mouse = mouse(reading, now);
            mouse.last_frame = now - Duration::from_millis(20);
            app.viewport.device_motion = None;
            mouse.tick_at(app, &ctx, now);
            app.viewport.device_motion.is_some()
        };
        // Connected, and nothing reported yet.
        let shared = Mutex::new(Reading::new(Instant::now()));
        connected(&Context::default(), &shared, DEVICE);
        let fresh = *shared.lock().unwrap();
        let now = Instant::now();
        assert!(!motion(&mut app, fresh, now), "connected, nothing reported yet");
        // The same, while another device's calibration window was open: it ends, and this one
        // doesn't move on the first frame either.
        app.space_mouse.calibrating = Some(("hid 256f:c63a".into(), solidcraft_space_mouse::Wizard::default()));
        assert!(!motion(&mut app, fresh, now), "connected mid-calibration of another device");
        assert!(app.space_mouse.calibrating.is_none());
        // Translation reported at rest, rotation not for a while.
        let old = now - STALE_AFTER - Duration::from_millis(1);
        let partly = Reading { axes: Axes { translation: [100; 3], rotation: [0; 3] }, at: [now, now, now, old, old, old], ..fresh };
        assert!(!motion(&mut app, partly, now), "translation at rest, rotation stale");
        // Pushed, then the reports stopped.
        let pushed = Reading { axes: Axes { translation: [450, 100, 100], rotation: [100; 3] }, at: [old; 6], ..fresh };
        assert!(!motion(&mut app, pushed, now), "the push timed out");
        assert!(motion(&mut app, Reading { at: [now; 6], ..pushed }, now), "a fresh push moves the view");
    }

    #[test]
    fn the_wheel_3dxware_makes_from_the_cap_is_dropped() {
        // The cap tilted forward: 3DxWare also sends wheel turns (#1380). They are dropped.
        let now = Instant::now();
        let mut tilted = Reading::new(now);
        tilted.axes.rotation = [-200, 0, 0];
        let mut moving = mouse(tilted, now);
        let mut raw = egui::RawInput { events: vec![wheel(), egui::Event::Zoom(1.1), egui::Event::Text("a".into())], ..Default::default() };
        moving.raw_input_hook_at(true, &mut raw, now);
        assert_eq!(raw.events, [egui::Event::Text("a".into())]);
        // With navigation off, the wheel is the cap's only way to move the view: kept.
        let mut raw = egui::RawInput { events: vec![wheel()], ..Default::default() };
        moving.raw_input_hook_at(false, &mut raw, now);
        assert_eq!(raw.events.len(), 1);
        // The cap at rest: the wheel is the user's.
        let mut resting = mouse(Reading::new(now), now);
        let mut raw = egui::RawInput { events: vec![wheel()], ..Default::default() };
        resting.raw_input_hook_at(true, &mut raw, now);
        assert_eq!(raw.events.len(), 1);
    }

    #[test]
    fn the_wheel_is_the_users_again_once_the_cap_has_been_still_a_moment() {
        let now = Instant::now();
        let mut tilted = Reading::new(now);
        tilted.axes.rotation = [-200, 0, 0];
        let mut cap = mouse(tilted, now);
        let mut raw = egui::RawInput { events: vec![wheel()], ..Default::default() };
        cap.raw_input_hook_at(true, &mut raw, now);
        assert!(raw.events.is_empty(), "dropped while the cap moves");
        // Let go, then wait out the quiet time.
        let later = now + Duration::from_secs_f64(solidcraft_ui_egui::space_mouse::WHEEL_QUIET_S) + Duration::from_millis(60);
        if let Ok(mut reading) = cap.shared.lock() {
            *reading = Reading::new(later);
        }
        let mut raw = egui::RawInput { events: vec![wheel()], ..Default::default() };
        cap.raw_input_hook_at(true, &mut raw, later);
        assert_eq!(raw.events.len(), 1, "kept once the cap has been still");
    }

    /// A stand-in for the machine: a device that can be plugged, unplugged and made unreadable, and a
    /// daemon that can be there or not. Every read is a socket pair, so what the reader reads is
    /// whatever the test writes, and a device is unplugged by closing its end.
    #[cfg(target_os = "linux")]
    mod machine {
        use super::super::*;
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        use std::path::{Path, PathBuf};

        pub const IDS: (u16, u16) = (0x046d, 0xc62b);
        /// A second 3D mouse, listed before the first as a Universal Receiver was.
        pub const RECEIVER_IDS: (u16, u16) = (0x256f, 0xc652);
        const DEVICE: &str = "/dev/hidraw-fake";
        const RECEIVER: &str = "/dev/hidraw-receiver";

        #[derive(Default)]
        pub struct World {
            pub device: bool,
            pub daemon: bool,
            pub openable: bool,
            pub device_end: Option<UnixStream>,
            pub daemon_end: Option<UnixStream>,
            pub opens: u32,
            /// The receiver: plugged in, whether it may be opened, and its end of the reader's node.
            pub receiver: bool,
            pub receiver_openable: bool,
            pub receiver_end: Option<UnixStream>,
            pub connects: u32,
            /// smed's socket is there, and its end of the connection the reader made to it.
            pub smed: bool,
            /// smed's socket is there but nothing answers on it (smed crashed).
            pub smed_dead: bool,
            /// What smed answers when asked whether it has a device (`smed_has_device`).
            pub smed_device: bool,
            pub smed_end: Option<UnixStream>,
        }

        #[derive(Clone, Default)]
        pub struct Fake(pub Arc<Mutex<World>>);

        impl Fake {
            pub fn world(&self) -> std::sync::MutexGuard<'_, World> {
                self.0.lock().unwrap()
            }

            pub fn unplug(&self) {
                let mut world = self.world();
                world.device = false;
                world.device_end = None;
            }

            /// The daemon sends a record of its own (kind, then seven numbers).
            pub fn daemon_sends(&self, data: [i32; 8]) {
                let mut bytes = [0_u8; 32];
                for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(data) {
                    *chunk = value.to_ne_bytes();
                }
                if let Some(end) = self.world().daemon_end.as_mut() {
                    end.write_all(&bytes).ok();
                }
            }

            /// The daemon sends a motion record (all zeros: the daemon's rest), which is what shows
            /// a device behind it.
            pub fn daemon_sends_a_record(&self) {
                if let Some(end) = self.world().daemon_end.as_mut() {
                    end.write_all(&[0_u8; 32]).ok();
                }
            }
        }

        impl Fake {
            /// smed sends one line of its API (the reader's hello is never read: it waits in the socket).
            pub fn smed_says(&self, line: &str) {
                if let Some(end) = self.world().smed_end.as_mut() {
                    end.write_all(format!("{line}\n").as_bytes()).ok();
                }
            }

            /// smed stops: its socket goes and the connection closes.
            pub fn smed_stops(&self) {
                let mut world = self.world();
                world.smed = false;
                world.smed_end = None;
            }
        }

        impl System for Fake {
            fn smed_exists(&self) -> bool {
                self.world().smed
            }

            fn smed_has_device(&self) -> Option<bool> {
                let world = self.world();
                (world.smed && !world.smed_dead).then_some(world.smed_device)
            }

            fn smed_connect(&self) -> Option<UnixStream> {
                let mut world = self.world();
                if !world.smed || world.smed_dead {
                    return None;
                }
                let (ours, theirs) = UnixStream::pair().unwrap();
                world.smed_end = Some(theirs);
                Some(ours)
            }

            fn find(&self) -> Vec<hidraw::Device> {
                let world = self.world();
                [(world.receiver, RECEIVER, RECEIVER_IDS), (world.device, DEVICE, IDS)]
                    .into_iter()
                    .filter(|(there, ..)| *there)
                    .map(|(_, path, ids)| hidraw::Device { path: PathBuf::from(path), layout: Layout::default(), ids: Some(ids) })
                    .collect()
            }

            fn daemon_exists(&self) -> bool {
                self.world().daemon
            }

            fn daemon_connect(&self) -> Option<UnixStream> {
                let mut world = self.world();
                if !world.daemon {
                    return None;
                }
                let (ours, theirs) = UnixStream::pair().unwrap();
                world.daemon_end = Some(theirs);
                world.connects += 1;
                Some(ours)
            }

            fn open(&self, path: &Path) -> std::io::Result<Box<dyn std::io::Read>> {
                let mut world = self.world();
                world.opens += 1;
                let receiver = path == Path::new(RECEIVER);
                if !(if receiver { world.receiver_openable } else { world.openable }) {
                    return Err(std::io::ErrorKind::PermissionDenied.into());
                }
                let (ours, theirs) = UnixStream::pair().unwrap();
                ours.set_nonblocking(true).unwrap();
                if receiver {
                    world.receiver_end = Some(theirs);
                } else {
                    world.device_end = Some(theirs);
                }
                Ok(Box::new(ours))
            }

            fn times(&self) -> Times {
                Times {
                    look_every: Duration::from_millis(10),
                    retry_after: Duration::from_millis(10),
                    unreadable_retry: Duration::from_millis(300),
                    wake: Duration::from_millis(5),
                    smed_answer: Duration::from_millis(200),
                }
            }
        }

        pub struct Running {
            pub fake: Fake,
            pub shared: Arc<Mutex<Reading>>,
            pub drivers: Arc<Drivers>,
            thread: Option<std::thread::JoinHandle<()>>,
        }

        impl Running {
            pub fn start(driver: SpaceMouseDriver, fake: Fake) -> Self {
                let shared = Arc::new(Mutex::new(Reading::new(Instant::now())));
                let drivers = Arc::new(Drivers::default());
                drivers.choice.store(driver.to_u8(), Ordering::Relaxed);
                let (ctx, state, quit, system) = (Context::default(), Arc::clone(&shared), Arc::clone(&drivers), fake.clone());
                let thread = Some(std::thread::spawn(move || reader(ctx, state, quit, system)));
                Self { fake, shared, drivers, thread }
            }

            /// The key of the device being read, if any.
            pub fn key(&self) -> Option<String> {
                self.shared.lock().unwrap().device.map(Source::key)
            }

            /// Waits (up to three seconds) until the device being read has this key.
            pub fn reads(&self, key: &str) {
                let until = Instant::now() + Duration::from_secs(3);
                while self.key().as_deref() != Some(key) {
                    assert!(Instant::now() < until, "still reading {:?}, not {key}", self.key());
                    // Only while the daemon is what is wanted: a daemon that streams without a pause is not
                    // left for the device until it pauses (a read looks for a change when it goes idle), so
                    // sending to it while the device is awaited would keep the test from ever seeing the switch.
                    if key == "spacenavd" {
                        self.fake.daemon_sends_a_record();
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }

        impl Drop for Running {
            fn drop(&mut self) {
                self.drivers.quit.store(true, Ordering::Relaxed);
                if let Some(thread) = self.thread.take() {
                    thread.join().ok();
                }
            }
        }
    }

    /// The reader itself, on a stand-in machine: Automatic reads the device; unplugged, the daemon;
    /// replugged, the device again (so its own key, and the calibration saved under it, applies), and
    /// the saved driver setting is never touched.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_reader_follows_a_device_through_an_unplug_and_a_replug() {
        use machine::{Fake, IDS, Running};
        let device_key = Source::Hid(Some(IDS)).key();
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, daemon: true, openable: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads(&device_key);
        fake.unplug();
        reader.reads("spacenavd");
        fake.world().device = true;
        reader.reads(&device_key);
        assert_eq!(reader.drivers.choice(), SpaceMouseDriver::Automatic, "the saved choice is not changed by any of it");
    }

    /// smed, where it runs, is read first by Automatic: the device it reports gets a key of its own,
    /// its keys arrive by 3Dconnexion id short and long, and its lock reaches the buttons. When smed
    /// stops, the device itself is read again.
    #[cfg(target_os = "linux")]
    #[test]
    fn automatic_reads_smed_first_with_long_presses_and_its_lock() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, daemon: true, openable: true, smed: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        let until = Instant::now() + Duration::from_secs(3);
        while fake.world().smed_end.is_none() {
            assert!(Instant::now() < until, "smed was never connected");
            std::thread::sleep(Duration::from_millis(5));
        }
        fake.smed_says(r#"{"type":"hello","api":1,"server":"smed test"}"#);
        fake.smed_says(r#"{"type":"state","device":{"vid":9583,"pid":50739,"name":"SpaceMouse Enterprise","firmware":null},"lock":true}"#);
        reader.reads("smed 256f:c633");
        fake.smed_says(r#"{"type":"key","key":"space","id":176,"press":"short","down":true}"#);
        fake.smed_says(r#"{"type":"key","key":"t","id":3,"press":"long","down":true}"#);
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let reading = *reader.shared.lock().unwrap();
            if reading.taps.contains(176) && reading.long_buttons.contains(3) {
                assert_eq!(reading.lock, Some(true));
                assert!(!reading.buttons.contains(3), "a long press is not a short one");
                break;
            }
            assert!(Instant::now() < until, "the keys never arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Its motion reaches the reading navigation takes, as fresh.
        fake.smed_says(r#"{"type":"motion","t":[1,-2,3],"r":[4,5,-6]}"#);
        let moved = solidcraft_ui_egui::space_mouse::Axes { translation: [1, -2, 3], rotation: [4, 5, -6] };
        let until = Instant::now() + Duration::from_secs(3);
        while !{
            let reading = reader.shared.lock().unwrap();
            reading.axes == moved && reading.arrived
        } {
            assert!(Instant::now() < until, "the motion never arrived");
            std::thread::sleep(Duration::from_millis(5));
        }
        // The device's Lock key switches the lock in smed; the app learns it with the buttons.
        fake.smed_says(r#"{"type":"lock","on":false}"#);
        let mouse = SpaceMouse {
            inactive: false,
            shared: Arc::clone(&reader.shared),
            drivers: Arc::clone(&reader.drivers),
            last_frame: Instant::now(),
            driver_mapping: DriverMapping::default(),
            mapping_checked_at: Instant::now(),
            wheel: WheelGuard::default(),
            started: Instant::now(),
            calibration: None,
            settle: Settle::default(),
        };
        while mouse.buttons().lock != Some(false) {
            assert!(Instant::now() < until, "the lock never changed");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let mut raw = egui::RawInput { focused: true, ..Default::default() };
        solidcraft_ui_egui::space_mouse::buttons_hook(&mut app, &ctx, mouse.buttons(), &mut raw);
        ctx.run_ui(raw, |_| {}).textures_delta.clear();
        assert_eq!(app.space_mouse.lock, Some(false), "Preferences shows the device's lock");
        assert_eq!(fake.world().opens, 0, "the device was left to smed");
        fake.smed_stops();
        reader.reads(&Source::Hid(Some(machine::IDS)).key());
        assert_eq!(mouse.buttons().lock, None, "no lock without smed");
    }

    /// Waits (up to three seconds) until the reader has connected to smed, then says its hello.
    #[cfg(target_os = "linux")]
    fn smed_connected(fake: &machine::Fake) {
        let until = Instant::now() + Duration::from_secs(3);
        while fake.world().smed_end.is_none() {
            assert!(Instant::now() < until, "smed was never connected");
            std::thread::sleep(Duration::from_millis(5));
        }
        fake.smed_says(r#"{"type":"hello","api":1,"server":"smed test"}"#);
    }

    /// Automatic leaves a smed that has no device for the others: another 3D mouse, or the
    /// Enterprise unplugged, is read as without smed. A restarted smed is read again at once.
    #[cfg(target_os = "linux")]
    #[test]
    fn automatic_reads_another_mouse_while_smed_has_no_device_and_smed_again_when_it_restarts() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, openable: true, smed: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        smed_connected(&fake);
        fake.smed_says(r#"{"type":"state","device":null,"lock":false}"#);
        reader.reads(&Source::Hid(Some(machine::IDS)).key());
        // Read on well past smed's wait: the device is not left to ask smed again.
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(reader.key(), Some(Source::Hid(Some(machine::IDS)).key()), "the device stays read");
        assert_eq!(fake.world().opens, 1, "the device was opened once");
        // Gone for many of the reader's looks (every 10 ms here), so it sees the restart.
        fake.smed_stops();
        std::thread::sleep(Duration::from_millis(300));
        fake.world().smed = true;
        smed_connected(&fake);
        fake.smed_says(r#"{"type":"state","device":{"vid":9583,"pid":50739,"name":"SpaceMouse Enterprise","firmware":null},"lock":false}"#);
        reader.reads("smed 256f:c633");
    }

    /// A stale smed socket (smed crashed) does not interrupt the read of the device: Automatic reads
    /// it once and keeps it, instead of leaving it to try smed again after every wait.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_stale_smed_socket_does_not_interrupt_the_device() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, openable: true, smed: true, smed_dead: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads(&Source::Hid(Some(machine::IDS)).key());
        // Several of smed's waits (300 ms here) go by.
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(fake.world().opens, 1, "the device was opened once and kept");
        // smed comes back for real: its socket goes and returns, and it is read.
        fake.smed_stops();
        std::thread::sleep(Duration::from_millis(300));
        {
            let mut world = fake.world();
            world.smed = true;
            world.smed_dead = false;
        }
        smed_connected(&fake);
        fake.smed_says(r#"{"type":"state","device":{"vid":9583,"pid":50739,"name":"SpaceMouse Enterprise","firmware":null},"lock":false}"#);
        reader.reads("smed 256f:c633");
    }

    /// A smed that refuses the handshake (another API version) is left for the others, and not
    /// asked again while the device is read.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_smed_that_refuses_the_handshake_is_left_for_the_device() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, openable: true, smed: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        let until = Instant::now() + Duration::from_secs(3);
        while fake.world().smed_end.is_none() {
            assert!(Instant::now() < until, "smed was never connected");
            std::thread::sleep(Duration::from_millis(5));
        }
        fake.smed_says(r#"{"type":"error","message":"unsupported API version 1"}"#);
        reader.reads(&Source::Hid(Some(machine::IDS)).key());
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(fake.world().opens, 1, "the device is kept");
    }

    /// A smed socket that accepts and stays silent, or answers the hello and sends no state, is left
    /// after the wait as a refusal is: Automatic reads the device meanwhile instead of hanging on it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_smed_that_does_not_answer_is_left_for_the_device() {
        use machine::{Fake, Running};
        for hello in [false, true] {
            let fake = Fake::default();
            *fake.world() = machine::World { device: true, openable: true, smed: true, ..Default::default() };
            let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
            let until = Instant::now() + Duration::from_secs(3);
            while fake.world().smed_end.is_none() {
                assert!(Instant::now() < until, "smed was never connected");
                std::thread::sleep(Duration::from_millis(5));
            }
            if hello {
                fake.smed_says(r#"{"type":"hello","api":1,"server":"smed test"}"#);
            }
            reader.reads(&Source::Hid(Some(machine::IDS)).key());
        }
    }

    /// The Enterprise plugged into a smed that had none, while Automatic reads another 3D mouse:
    /// smed is asked again after the wait and read once it has the device, without a restart.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_device_plugged_into_a_running_smed_is_read_through_it() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, openable: true, smed: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        smed_connected(&fake);
        fake.smed_says(r#"{"type":"state","device":null,"lock":false}"#);
        reader.reads(&Source::Hid(Some(machine::IDS)).key());
        // Asked again (every 300 ms here) while it has none: the device stays read.
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(reader.key(), Some(Source::Hid(Some(machine::IDS)).key()));
        {
            let mut world = fake.world();
            world.smed_end = None;
            world.smed_device = true;
        }
        smed_connected(&fake);
        fake.smed_says(r#"{"type":"state","device":{"vid":9583,"pid":50739,"name":"SpaceMouse Enterprise","firmware":null},"lock":false}"#);
        reader.reads("smed 256f:c633");
    }

    /// Smed, asked for, stays with smed while it has no device: the device itself is not opened.
    #[cfg(target_os = "linux")]
    #[test]
    fn smed_asked_for_stays_with_smed_without_a_device() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, openable: true, smed: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Smed, fake.clone());
        smed_connected(&fake);
        fake.smed_says(r#"{"type":"state","device":null,"lock":false}"#);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!((reader.key(), fake.world().opens), (None, 0), "nothing but smed is read");
    }

    /// The reader sends smed what the frame put on the display: a smed that speaks API 2 gets the
    /// page and the focus on its connection, a changed focus after it.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_reader_sends_the_display_to_a_smed_that_speaks_api_2() {
        use machine::{Fake, Running};
        use std::io::{BufRead, BufReader};
        let fake = Fake::default();
        *fake.world() = machine::World { smed: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Smed, fake.clone());
        let until = Instant::now() + Duration::from_secs(3);
        while fake.world().smed_end.is_none() {
            assert!(Instant::now() < until, "smed was never connected");
            std::thread::sleep(Duration::from_millis(5));
        }
        let end = fake.world().smed_end.as_ref().unwrap().try_clone().unwrap();
        end.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut lines = BufReader::new(end).lines();
        let mut next =
            || lines.next().unwrap_or_else(|| panic!("smed got nothing more")).unwrap_or_else(|error| panic!("smed got nothing more: {error}"));
        assert!(next().contains(r#""type":"hello""#));
        fake.smed_says(r#"{"type":"hello","api":2,"server":"smed test"}"#);
        fake.smed_says(
            r#"{"type":"state","device":{"vid":9583,"pid":50739,"name":"SpaceMouse Enterprise","firmware":null},"lock":false,"lcd":true}"#,
        );
        reader.reads("smed 256f:c633");
        let page = lcd::Page {
            name: "Buttons".into(),
            tiles: vec![lcd::Tile { key: 1, command: "settings".into(), label: "Settings".into(), icon: None }],
            ..Default::default()
        };
        reader.drivers.show(page, true);
        let sent: Vec<String> = (0..5).map(|_| next()).collect();
        assert!(sent[0].contains(r#""type":"set_icon""#) && sent[0].contains(r#""id":"solidcraft""#), "{sent:?}");
        assert_eq!(
            sent[1..],
            [
                r#"{"type":"set_commands","app":{"name":"SolidCraft","icon":"solidcraft"},"commands":[{"id":"settings","label":"Settings"}]}"#,
                r#"{"type":"set_environments","environments":[{"id":"buttons","name":"Buttons","keys":{"1":"settings"}}]}"#,
                r#"{"type":"set_environment","id":"buttons"}"#,
                r#"{"type":"focus","on":true}"#,
            ]
        );
        let page = reader.drivers.display.lock().unwrap().page.clone().unwrap();
        reader.drivers.show(page.clone(), false);
        assert_eq!(next(), r#"{"type":"focus","on":false}"#, "only the focus changed");
        reader.drivers.show(lcd::Page { name: "Buttons · paused".into(), ..page.clone() }, false);
        assert_eq!(
            next(),
            r#"{"type":"set_environments","environments":[{"id":"buttons","name":"Buttons · paused","keys":{"1":"settings"}}]}"#,
            "only the name changed"
        );
        reader.drivers.show(lcd::Page { name: "Buttons · paused".into(), unavailable: vec!["settings".into()], ..page.clone() }, false);
        assert_eq!(next(), r#"{"type":"set_unavailable","commands":["settings"]}"#, "only what is unavailable changed");
        reader.drivers.show(lcd::Page { name: "Buttons · paused".into(), ..page }, false);
        assert_eq!(next(), r#"{"type":"set_unavailable","commands":[]}"#, "an empty list stops the greying");
    }

    /// A device read through smed for the first time starts from what was saved for it read directly
    /// (its calibration, button jobs and the calibration offer's mark), and the direct entries stay.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_device_first_read_through_smed_keeps_what_was_saved_for_it_read_directly() {
        use solidcraft_ui_egui::space_mouse::{ButtonJob, ButtonKey};
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let (direct, smed) = ("hid 256f:c633", "smed 256f:c633");
        let calibration = solidcraft_space_mouse::Calibration {
            dead_zone_share: 0.07,
            kind: solidcraft_space_mouse::Kind::ReturnToCenter,
            axes: std::array::from_fn(|source| solidcraft_space_mouse::AxisCalibration {
                source,
                reversed: false,
                rest: 3,
                dead_zone: 9,
                full: [340; 2],
            }),
        };
        app.preferences.space_mouse_calibrations.insert(direct.into(), calibration);
        app.preferences.space_mouse_buttons.insert(direct.into(), [(23, ButtonJob::Key(ButtonKey::Tab))].into());
        app.preferences.space_mouse_offered.insert(direct.into());
        let now = Instant::now();
        let mut reading = Reading::new(now);
        reading.device = Some(Source::Smed(Some((0x256f, 0xc633))));
        let mut mouse = SpaceMouse {
            inactive: false,
            shared: Arc::new(Mutex::new(reading)),
            drivers: Arc::default(),
            last_frame: now - Duration::from_millis(20),
            driver_mapping: DriverMapping::default(),
            mapping_checked_at: now,
            wheel: WheelGuard::default(),
            started: now,
            calibration: None,
            settle: Settle::default(),
        };
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        mouse.tick_at(&mut app, &ctx, now);
        let prefs = &app.preferences;
        assert_eq!(prefs.space_mouse_calibrations.get(smed), Some(&calibration));
        assert_eq!(prefs.space_mouse_buttons.get(smed), prefs.space_mouse_buttons.get(direct));
        assert!(prefs.space_mouse_offered.contains(smed), "the calibration offer is not shown again");
        assert!(prefs.space_mouse_calibrations.contains_key(direct) && prefs.space_mouse_buttons.contains_key(direct), "the direct entries stay");
        assert!(!prefs.space_mouse_long_buttons.contains_key(smed), "long jobs start from the measured defaults");
    }

    /// A device read through smed gets its jobs for keys 1–12 on the display: the whole page and the
    /// focus on a fresh connection, then only what changed, and nothing for a device read otherwise.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_display_follows_the_jobs_and_the_focus() {
        use smed_client::ClientMessage;
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let (mut mouse, shared, drivers) = display_mouse(Source::Hid(Some((0x256f, 0xc633))));
        let ctx = Context::default();
        let frame = |mouse: &mut SpaceMouse, app: &mut SolveApp, focused: bool| {
            ctx.run_ui(egui::RawInput { focused, ..Default::default() }, |_| {}).textures_delta.clear();
            mouse.tick_at(app, &ctx, Instant::now());
        };
        let kinds = |messages: Vec<ClientMessage>| -> Vec<String> {
            messages.iter().map(|message| smed_client::to_line(message).split('"').nth(3).unwrap_or_default().to_owned()).collect()
        };
        frame(&mut mouse, &mut app, true);
        assert!(drivers.take_display(true).is_empty(), "a device read directly has no display through smed");

        shared.lock().unwrap().device = Some(Source::Smed(Some((0x256f, 0xc633))));
        frame(&mut mouse, &mut app, true);
        let fresh = drivers.take_display(true);
        assert_eq!(fresh.last(), Some(&ClientMessage::Focus { on: true }));
        let fresh = kinds(fresh);
        assert_eq!(fresh.first().map(String::as_str), Some("set_icon"), "{fresh:?}");
        // The Enterprise's default sketch tools would not run without a sketch: greyed, so the list comes too.
        assert!(fresh.ends_with(&["set_commands", "set_environments", "set_environment", "set_unavailable", "focus"].map(String::from)), "{fresh:?}");
        frame(&mut mouse, &mut app, true);
        assert!(drivers.take_display(false).is_empty(), "nothing changed");

        frame(&mut mouse, &mut app, false);
        assert_eq!(drivers.take_display(false), vec![ClientMessage::Focus { on: false }]);

        let device = app.space_mouse.device.clone().unwrap();
        let mut jobs = solidcraft_ui_egui::space_mouse::button_jobs(&app, &device);
        jobs.insert(smed_client::key_id("1").unwrap(), solidcraft_ui_egui::space_mouse::ButtonJob::View("front".into()));
        app.preferences.space_mouse_buttons.insert(device, jobs);
        frame(&mut mouse, &mut app, false);
        let changed = kinds(drivers.take_display(false));
        assert!(changed.ends_with(&["set_commands", "set_environments", "set_environment"].map(String::from)), "{changed:?}");
        assert!(drivers.take_display(false).is_empty(), "nothing changed since");
        let again = kinds(drivers.take_display(true));
        assert!(
            again.ends_with(&["set_commands", "set_environments", "set_environment", "set_unavailable", "focus"].map(String::from)),
            "a new connection gets the whole page again, though nothing changed: {again:?}"
        );
    }

    /// While the keys do nothing (here: Preferences is open) the display's header says "paused",
    /// and the change there and back is the environment and what is greyed (nothing while paused,
    /// the default sketch tools without a sketch otherwise), not the whole page again.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_display_says_paused_while_the_keys_do_nothing() {
        use smed_client::ClientMessage;
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let (mut mouse, _shared, drivers) = display_mouse(Source::Smed(Some((0x256f, 0xc633))));
        let ctx = Context::default();
        let frame = |mouse: &mut SpaceMouse, app: &mut SolveApp, focused: bool| {
            ctx.run_ui(egui::RawInput { focused, ..Default::default() }, |_| {}).textures_delta.clear();
            mouse.tick_at(app, &ctx, Instant::now());
        };
        let names = |messages: &[ClientMessage]| -> Vec<String> {
            messages
                .iter()
                .filter_map(|message| match message {
                    ClientMessage::SetEnvironments { environments } => Some(environments[0].name.clone()),
                    _ => None,
                })
                .collect()
        };
        frame(&mut mouse, &mut app, true);
        assert_eq!(names(&drivers.take_display(true)), ["Buttons"]);

        app.prefs_window.shell.open = true;
        frame(&mut mouse, &mut app, true);
        let paused = drivers.take_display(false);
        assert_eq!(names(&paused), ["Buttons · paused"]);
        assert_eq!(paused.len(), 2, "the environment and the list: {paused:?}");
        assert_eq!(paused[1], ClientMessage::SetUnavailable { commands: vec![] }, "nothing is greyed while paused");
        frame(&mut mouse, &mut app, false);
        assert_eq!(drivers.take_display(false), vec![ClientMessage::Focus { on: false }], "the name stays without the focus");

        app.prefs_window.shell.open = false;
        frame(&mut mouse, &mut app, true);
        let running = drivers.take_display(false);
        assert_eq!(names(&running), ["Buttons"]);
        assert_eq!(running.len(), 3, "the environment, the list and the focus: {running:?}");
        assert!(
            matches!(&running[1], ClientMessage::SetUnavailable { commands } if commands.contains(&"sketch.line".to_owned())),
            "the sketch tools are greyed again: {running:?}"
        );
    }

    /// A key whose command would not run now is greyed on the display, and a key with a long job of
    /// its own carries it: the long job's command is in the catalogue and the environment's
    /// `long_keys`, also when the first page goes out on a connection that is already there (as
    /// smed's reader sends it) and when only a held job changes. Nothing is greyed while the keys are
    /// paused; a change of what is unavailable alone sends only the list.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_display_greys_what_the_keys_would_not_run_and_marks_long_jobs() {
        use smed_client::ClientMessage;
        use solidcraft_ui_egui::space_mouse::ButtonJob;
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let device = "smed 256f:c633";
        let key = |printed: &str| smed_client::key_id(printed).expect("a printed key");
        // No sketch is open in a new session: Line would not run.
        app.preferences.space_mouse_buttons.insert(device.into(), [(key("1"), ButtonJob::Command("sketch.line".into()))].into());
        app.preferences.space_mouse_long_buttons.insert(device.into(), [(key("2"), ButtonJob::View("top".into()))].into());
        let (mut mouse, _shared, drivers) = display_mouse(Source::Smed(Some((0x256f, 0xc633))));
        let ctx = Context::default();
        let frame = |mouse: &mut SpaceMouse, app: &mut SolveApp| {
            ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |_| {}).textures_delta.clear();
            mouse.tick_at(app, &ctx, Instant::now());
        };
        let line = |messages: &[ClientMessage], kind: &str| {
            let lines: Vec<String> = messages.iter().map(smed_client::to_line).collect();
            lines.iter().find(|line| line.contains(&format!(r#""type":"{kind}""#))).cloned().unwrap_or_else(|| panic!("no {kind}: {lines:?}"))
        };
        assert!(drivers.take_display(true).is_empty(), "smed's reader connects before there is a page");
        frame(&mut mouse, &mut app);
        // The first page goes out on the connection that is already there, and fresh again on a new one.
        for first in [drivers.take_display(false), drivers.take_display(true)] {
            assert!(
                line(&first, "set_commands").contains(r#"{"id":"view.top","label":"Top","icon":"view_top"}"#),
                "the long job is in the catalogue: {first:?}"
            );
            assert!(line(&first, "set_environments").contains(r#""keys":{"1":"sketch.line"},"long_keys":{"2":"view.top"}"#), "{first:?}");
            assert_eq!(line(&first, "set_unavailable").trim_end(), r#"{"type":"set_unavailable","commands":["sketch.line"]}"#);
        }
        assert!(drivers.take_display(false).is_empty(), "nothing changed");

        app.prefs_window.shell.open = true;
        frame(&mut mouse, &mut app);
        let paused = drivers.take_display(false);
        assert!(
            matches!(&paused[..], [ClientMessage::SetEnvironments { .. }, ClientMessage::SetUnavailable { commands }] if commands.is_empty()),
            "{paused:?}"
        );
        // Only a held job changes, while the header stays "paused".
        app.preferences.space_mouse_long_buttons.insert(device.into(), [(key("2"), ButtonJob::View("front".into()))].into());
        frame(&mut mouse, &mut app);
        let held = drivers.take_display(false);
        assert!(line(&held, "set_environments").contains(r#""long_keys":{"2":"view.front"}"#), "{held:?}");

        app.prefs_window.shell.open = false;
        frame(&mut mouse, &mut app);
        let running = drivers.take_display(false);
        assert!(
            matches!(&running[..], [ClientMessage::SetEnvironments { .. }, ClientMessage::SetUnavailable { commands }] if commands == &["sketch.line"]),
            "{running:?}"
        );
    }

    /// A SpaceMouse whose reader has published `device`, with the display's state to look at.
    #[cfg(target_os = "linux")]
    fn display_mouse(device: Source) -> (SpaceMouse, Arc<Mutex<Reading>>, Arc<Drivers>) {
        let now = Instant::now();
        let drivers: Arc<Drivers> = Arc::default();
        let mut reading = Reading::new(now);
        reading.device = Some(device);
        let shared = Arc::new(Mutex::new(reading));
        let mouse = SpaceMouse {
            inactive: false,
            shared: Arc::clone(&shared),
            drivers: Arc::clone(&drivers),
            last_frame: now - Duration::from_millis(20),
            driver_mapping: DriverMapping::default(),
            mapping_checked_at: now,
            wheel: WheelGuard::default(),
            started: now,
            calibration: None,
            settle: Settle::default(),
        };
        (mouse, shared, drivers)
    }

    /// The first time a device is read through smed, its first page already shows the jobs it
    /// takes over from the same device read directly, not the defaults for one frame.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_first_smed_page_shows_the_jobs_carried_over_from_a_direct_read() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let mut jobs = solidcraft_ui_egui::space_mouse::button_jobs(&app, "hid 256f:c633");
        jobs.insert(smed_client::key_id("1").unwrap(), solidcraft_ui_egui::space_mouse::ButtonJob::View("front".into()));
        app.preferences.space_mouse_buttons.insert("hid 256f:c633".into(), jobs);
        let (mut mouse, _shared, drivers) = display_mouse(Source::Smed(Some((0x256f, 0xc633))));
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |_| {}).textures_delta.clear();
        mouse.tick_at(&mut app, &ctx, Instant::now());
        let commands =
            drivers.take_display(true).iter().map(smed_client::to_line).find(|line| line.contains("\"set_commands\"")).expect("the page's commands");
        assert!(commands.contains("\"Front\""), "key 1's job read directly is on the first page: {commands}");
    }

    /// While a file picker holds the app, the frame's 3D mouse work is skipped, but the display
    /// still learns that the window lost the focus, and smed shows its own page again.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_display_loses_the_focus_to_a_file_picker() {
        use smed_client::ClientMessage;
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let (mut mouse, _shared, drivers) = display_mouse(Source::Smed(Some((0x256f, 0xc633))));
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |_| {}).textures_delta.clear();
        mouse.tick_at(&mut app, &ctx, Instant::now());
        assert_eq!(drivers.take_display(true).last(), Some(&ClientMessage::Focus { on: true }));
        // The picker's frame: only the display runs, as in the app's update.
        ctx.run_ui(egui::RawInput { focused: false, ..Default::default() }, |_| {}).textures_delta.clear();
        mouse.show_display(&app, &ctx);
        assert_eq!(drivers.take_display(false), vec![ClientMessage::Focus { on: false }]);
    }

    /// The rotation lock switched in Preferences reaches the reader at the next frame, once.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_lock_switched_in_preferences_reaches_the_reader() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        let now = Instant::now();
        let drivers: Arc<Drivers> = Arc::default();
        let mut mouse = SpaceMouse {
            inactive: false,
            shared: Arc::new(Mutex::new(Reading::new(now))),
            drivers: Arc::clone(&drivers),
            last_frame: now - Duration::from_millis(20),
            driver_mapping: DriverMapping::default(),
            mapping_checked_at: now,
            wheel: WheelGuard::default(),
            started: now,
            calibration: None,
            settle: Settle::default(),
        };
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        for on in [true, false] {
            app.space_mouse.lock_request = Some(on);
            mouse.tick_at(&mut app, &ctx, Instant::now());
            assert_eq!(app.space_mouse.lock_request, None, "taken by the frame");
            assert_eq!(drivers.take_lock_request(), Some(on));
            assert_eq!(drivers.take_lock_request(), None, "and passed on once");
        }
    }

    /// Direct, asked for, reads the device even while smed runs.
    #[cfg(target_os = "linux")]
    #[test]
    fn direct_asked_for_is_read_with_smed_running() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, openable: true, smed: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Direct, fake.clone());
        reader.reads(&Source::Hid(Some(machine::IDS)).key());
        assert!(fake.world().smed_end.is_none(), "smed was not connected");
    }

    /// Spacenavd, asked for, is read while smed runs: smed is not connected.
    #[cfg(target_os = "linux")]
    #[test]
    fn spacenavd_asked_for_is_read_with_smed_running() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { daemon: true, smed: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Spacenavd, fake.clone());
        reader.reads("spacenavd");
        assert!(fake.world().smed_end.is_none(), "smed was not connected");
    }

    /// Spacenavd, asked for, is read even with the device there and openable, and the device is not opened.
    #[cfg(target_os = "linux")]
    #[test]
    fn spacenavd_asked_for_is_read_with_the_device_there() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, daemon: true, openable: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Spacenavd, fake.clone());
        reader.reads("spacenavd");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(reader.key().as_deref(), Some("spacenavd"));
        assert_eq!(fake.world().opens, 0, "the device was never opened");
    }

    /// The SpaceMouse pushes along X until the reader is reading it and has the push.
    #[cfg(target_os = "linux")]
    fn push_until_read(reader: &machine::Running) {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(end) = reader.fake.world().device_end.as_mut() {
                std::io::Write::write_all(end, PUSH_X).ok();
            }
            std::thread::sleep(Duration::from_millis(5));
            let reading = *reader.shared.lock().unwrap();
            if reading.device == Some(Source::Hid(Some(machine::IDS))) && reading.axes.translation[0] == 100 {
                return;
            }
            assert!(Instant::now() < until, "the SpaceMouse is not read: {:?}", reading.device.map(Source::key));
        }
    }

    /// A receiver with nothing paired is listed first, opens and sends nothing: the SpaceMouse after
    /// it is read as soon as it moves, and the receiver again once the SpaceMouse is unplugged.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_idle_first_node_does_not_keep_a_later_spacemouse_from_being_read() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        {
            let mut world = fake.world();
            (world.receiver, world.receiver_openable, world.device, world.openable) = (true, true, true, true);
        }
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads("hid 256f:c652");
        push_until_read(&reader);
        fake.unplug();
        reader.reads("hid 256f:c652");
        assert_eq!(fake.world().opens, 2, "each node was opened once");
    }

    /// A node the user may not open doesn't keep the others from being read, nor send the choice to
    /// spacenavd.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_node_without_permission_does_not_block_a_later_one() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        {
            let mut world = fake.world();
            (world.receiver, world.device, world.openable, world.daemon) = (true, true, true, true);
        }
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads("hid 046d:c62b");
        push_until_read(&reader);
        let present = reader.drivers.present();
        assert!(present.direct && !present.denied, "{present:?}");
        assert_eq!(fake.world().connects, 0, "spacenavd was not needed");
    }

    /// A second mouse that rests off zero, and keeps saying so, is not in use: by its calibration
    /// the SpaceMouse takes the reading back from it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_calibrated_device_resting_off_zero_does_not_hold_the_reading() {
        use machine::{Fake, Running};
        // The receiver's place is taken by a mouse whose X rests at 100.
        const RESTING: &[u8] = &[1, 100, 0, 0, 0, 0, 0];
        const PUSH_Y: &[u8] = &[1, 0, 0, 100, 0, 0, 0];
        let fake = Fake::default();
        {
            let mut world = fake.world();
            (world.receiver, world.receiver_openable, world.device, world.openable) = (true, true, true, true);
        }
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        let axes = std::array::from_fn(|source| solidcraft_space_mouse::AxisCalibration {
            source,
            reversed: false,
            rest: if source == 0 { 100 } else { 0 },
            dead_zone: 2,
            full: [350; 2],
        });
        let calibration = Calibration { axes, dead_zone_share: 0.0, kind: solidcraft_space_mouse::Kind::default() };
        let key = Source::Hid(Some(machine::RECEIVER_IDS)).key();
        reader.drivers.calibrate(&[(key, calibration)].into_iter().collect());
        reader.reads("hid 256f:c652");
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            {
                let mut world = reader.fake.world();
                if let Some(end) = world.receiver_end.as_mut() {
                    std::io::Write::write_all(end, RESTING).ok();
                }
                if let Some(end) = world.device_end.as_mut() {
                    std::io::Write::write_all(end, PUSH_Y).ok();
                }
            }
            std::thread::sleep(Duration::from_millis(5));
            let reading = *reader.shared.lock().unwrap();
            if reading.device == Some(Source::Hid(Some(machine::IDS))) && reading.axes.translation[1] == 100 {
                return;
            }
            assert!(Instant::now() < until, "the SpaceMouse is not read: {:?}", reading.device.map(Source::key));
        }
    }

    /// A SpaceMouse plugged in while another node is being read is picked up without a restart.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_spacemouse_plugged_in_later_is_read() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        {
            let mut world = fake.world();
            (world.receiver, world.receiver_openable, world.openable) = (true, true, true);
        }
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads("hid 256f:c652");
        fake.world().device = true;
        push_until_read(&reader);
    }

    /// The failure of a device to open is said once per node, and forgotten when one opens.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failed_open_is_said_once_per_node_and_forgotten_after_a_success() {
        let (zero, one) = (std::path::Path::new("/dev/hidraw0"), std::path::Path::new("/dev/hidraw1"));
        let mut unreadable = Unreadable::default();
        assert!(unreadable.failed(zero), "the first failure is said");
        assert!(!unreadable.failed(zero), "not again for the same node");
        assert!(unreadable.failed(one), "another node is news");
        assert!(unreadable.at.is_some());
        // The permission was fixed: it opens. A later failure of any node is said again.
        unreadable.opened();
        assert!(unreadable.at.is_none());
        assert!(unreadable.failed(one), "after a success the next failure is said, though this node was before");
        assert!(unreadable.at.is_some(), "and the wait starts again from it");
        assert!(unreadable.failed(zero));
    }

    /// The daemon read keeps what it learned of the device: a restart of the daemon, a while after the
    /// device was last found unopenable, goes back to the daemon without trying the device again first.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_daemon_restart_does_not_retry_a_device_the_read_just_found_unopenable() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, daemon: true, openable: false, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads("spacenavd");
        // Wait for a probe by the read (the second open), which refreshes the failure.
        let until = Instant::now() + Duration::from_secs(3);
        while fake.world().opens < 2 {
            assert!(Instant::now() < until, "the read never tried the device again");
            std::thread::sleep(Duration::from_millis(2));
        }
        let (opens, connects) = {
            let world = fake.world();
            (world.opens, world.connects)
        };
        fake.world().daemon_end = None;
        while fake.world().connects == connects {
            assert!(Instant::now() < until, "the daemon was never read again");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(fake.world().opens, opens, "the daemon was read again without opening the device first");
    }

    /// The same restart while the daemon is streaming without a pause: the read is ended by the timer's
    /// look, not by silence, and it still goes back to the daemon without trying the device first.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_daemon_restart_during_a_continuous_stream_does_not_retry_the_unopenable_device_either() {
        use machine::{Fake, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, daemon: true, openable: false, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads("spacenavd");
        let until = Instant::now() + Duration::from_secs(3);
        // Records keep coming every 2 ms until the read has probed the device a second time.
        while fake.world().opens < 2 {
            assert!(Instant::now() < until, "the busy read never tried the device again");
            fake.daemon_sends_a_record();
            std::thread::sleep(Duration::from_millis(2));
        }
        let (opens, connects) = {
            let world = fake.world();
            (world.opens, world.connects)
        };
        fake.world().daemon_end = None;
        while fake.world().connects == connects {
            assert!(Instant::now() < until, "the daemon was never read again");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(fake.world().opens, opens, "read again without opening the device first");
    }

    /// With no daemon at all, a device that failed to open is tried again at the usual pace, not after the
    /// 30 s wait that is for a daemon to be read meanwhile.
    #[cfg(target_os = "linux")]
    #[test]
    fn without_a_daemon_a_device_that_becomes_readable_is_taken_at_the_usual_pace() {
        use machine::{Fake, IDS, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, daemon: false, openable: false, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        let until = Instant::now() + Duration::from_secs(3);
        while fake.world().opens < 1 {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
        // Found but not allowed, and nothing else to read: the reader says so.
        let denied = Instant::now() + Duration::from_secs(1);
        while !reader.drivers.present().denied {
            assert!(Instant::now() < denied, "denied is never published");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(reader.drivers.present().direct && !reader.drivers.present().spacenavd);
        fake.world().openable = true;
        let key = Source::Hid(Some(IDS)).key();
        // The wait would be 300 ms here; the usual pace is 10 ms.
        let soon = Instant::now() + Duration::from_millis(200);
        while reader.key().as_deref() != Some(key.as_str()) {
            assert!(Instant::now() < soon, "still not reading the device 200 ms after it became readable");
            std::thread::sleep(Duration::from_millis(2));
        }
        let cleared = Instant::now() + Duration::from_secs(1);
        while reader.drivers.present().denied {
            assert!(Instant::now() < cleared, "denied stays published after the device opened");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A button held down on one reader is not a press, nor held, on the other when the reader swaps.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_button_held_while_the_reader_swaps_from_the_daemon_to_the_device_is_not_a_press() {
        use machine::{Fake, IDS, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: false, daemon: true, openable: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads("spacenavd");
        let now = Instant::now();
        let mouse = SpaceMouse {
            inactive: false,
            shared: Arc::clone(&reader.shared),
            drivers: Arc::clone(&reader.drivers),
            last_frame: now,
            driver_mapping: DriverMapping::object_mode(),
            mapping_checked_at: now,
            wheel: WheelGuard::default(),
            started: now,
            calibration: None,
            settle: Settle::default(),
        };
        // Button 1 goes down on the daemon and stays down.
        fake.daemon_sends([1, 0, 0, 0, 0, 0, 0, 0]);
        let until = Instant::now() + Duration::from_secs(3);
        let on_daemon = loop {
            let seen = mouse.buttons();
            if !seen.down.is_empty() {
                break seen;
            }
            assert!(Instant::now() < until, "the daemon's button never showed");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert_eq!((on_daemon.device.as_deref(), on_daemon.down), (Some("spacenavd"), ButtonSet::of(1)));
        // The device comes up and the reader moves to it.
        fake.world().device = true;
        let key = Source::Hid(Some(IDS)).key();
        while reader.key().as_deref() != Some(key.as_str()) {
            assert!(Instant::now() < until, "never moved to the device");
            std::thread::sleep(Duration::from_millis(2));
        }
        // A record that arrived on the daemon does not become fresh again on the device.
        assert!(!reader.shared.lock().unwrap().arrived, "nothing has arrived on the device yet");
        let on_device = mouse.buttons();
        assert_eq!(
            (on_device.device.as_deref(), on_device.down, on_device.taps),
            (Some(key.as_str()), ButtonSet::EMPTY, ButtonSet::EMPTY),
            "nothing held, nothing pressed"
        );
    }

    /// The same ball on the daemon's path, through the reader and the tick: newly arriving records are
    /// fresh even when they decode to the same value (spacenavd truncates 16 and 17 alike), and a last value
    /// kept with nothing arriving is not.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_decelerating_ball_on_the_daemon_is_rolling_while_records_arrive_and_stopped_when_they_do_not() {
        use machine::{Fake, Running};
        use solidcraft_space_mouse::{Kind, Stage, Wizard};
        // (what arrives after the ball slows, whether the step ends): different values that decode alike,
        // the same value over and over, or one record and then silence.
        for (mode, step_done) in [("alternating", false), ("identical", false), ("silence", true)] {
            let fake = Fake::default();
            *fake.world() = machine::World { device: false, daemon: true, openable: true, ..Default::default() };
            let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
            reader.reads("spacenavd");
            let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
            app.home.open = false;
            let start = Instant::now();
            let mut mouse = SpaceMouse {
                inactive: false,
                shared: Arc::clone(&reader.shared),
                drivers: Arc::clone(&reader.drivers),
                last_frame: start,
                driver_mapping: DriverMapping::default(),
                mapping_checked_at: start,
                wheel: WheelGuard::default(),
                started: start,
                calibration: None,
                settle: Settle::default(),
            };
            let ctx = Context::default();
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            // One frame of 20 ms of real time (readings are stamped with the real clock): the daemon sends
            // `record` (or nothing), the reader publishes it, the tick feeds the wizard.
            let mut next = start;
            let mut tick = |app: &mut SolveApp, record: Option<i32>| {
                if let Some(x) = record {
                    reader.shared.lock().unwrap().arrived = false;
                    fake.daemon_sends([0, x, 0, 0, 0, 0, 0, 8]);
                    let until = Instant::now() + Duration::from_secs(3);
                    while !reader.shared.lock().unwrap().arrived {
                        assert!(Instant::now() < until, "the record never arrived");
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                next += Duration::from_millis(20);
                std::thread::sleep(next.saturating_duration_since(Instant::now()));
                mouse.tick_at(app, &ctx, Instant::now());
            };
            // The first record shows the daemon's device; calibrate it as a trackball.
            tick(&mut app, Some(0));
            app.space_mouse.calibrating = Some((app.space_mouse.device.clone().expect("the daemon is a device now"), Wizard::new(Kind::Trackball)));
            let stage = |app: &SolveApp| app.space_mouse.calibrating.as_ref().map(|(_, wizard)| wizard.stage());
            for _ in 0..400 {
                if stage(&app) == Some(Stage::Step(0)) {
                    break;
                }
                tick(&mut app, Some(0));
            }
            assert_eq!(stage(&app), Some(Stage::Step(0)), "the rest stage is over");
            // The ball at X = 58 on the wire (40 after the daemon's scaling) for 0.6 s.
            for _ in 0..30 {
                tick(&mut app, Some(58));
            }
            // Then 16 and 17, which both decode to 11, for 0.7 s: arriving, or one last record and silence.
            for i in 0..35 {
                let record = match mode {
                    "alternating" => Some(if i % 2 == 0 { 16 } else { 17 }),
                    "identical" => Some(16),
                    _ => (i == 0).then_some(16),
                };
                tick(&mut app, record);
            }
            assert_eq!(stage(&app) == Some(Stage::Step(1)), step_done, "{mode}: {:?}", stage(&app));
        }
    }

    /// A button held while the reader moves from the daemon to the device: the device's first report still
    /// shows it down, and that is a baseline, not a press. Mapped to Esc, nothing is sent at the switch;
    /// let go and pressed again, exactly one Esc; and a quick tap between two looks is still a press.
    /// In each order the UI can meet it in: a frame between connecting and the first report, the first
    /// report before any frame, and a whole disconnect and reconnect that no frame saw.
    #[test]
    fn a_button_held_across_a_switch_to_the_device_does_not_fire_until_pressed_again() {
        for order in ["a frame first", "the report first", "a reconnect no frame saw"] {
            held_across_a_switch(order);
        }
    }

    fn held_across_a_switch(order: &str) {
        use solidcraft_space_mouse::{Field, Layout};
        let ids = Some((0x046d, 0xc62b));
        let device = Source::Hid(ids).key();
        let mut layout = Layout::default();
        layout.buttons[0] = Some(Field { report_id: 3, bit_offset: 0, bits: 1, logical_min: 0, logical_max: 1, relative: false });
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
        app.home.open = false;
        app.space_mouse.device = Some(device.clone());
        app.preferences
            .space_mouse_buttons
            .insert(device.clone(), [(1, solidcraft_ui_egui::space_mouse::ButtonJob::Key(solidcraft_ui_egui::space_mouse::ButtonKey::Esc))].into());
        let ctx = Context::default();
        ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |_| {}).textures_delta.clear();
        let shared = Arc::new(Mutex::new(Reading::new(Instant::now())));
        let mouse = SpaceMouse {
            inactive: false,
            shared: Arc::clone(&shared),
            #[cfg(target_os = "linux")]
            drivers: Arc::default(),
            last_frame: Instant::now(),
            driver_mapping: DriverMapping::object_mode(),
            mapping_checked_at: Instant::now(),
            wheel: WheelGuard::default(),
            started: Instant::now(),
            calibration: None,
            settle: Settle::default(),
        };
        let escapes = |app: &mut SolveApp, mouse: &SpaceMouse| {
            let mut raw = egui::RawInput { focused: true, ..Default::default() };
            solidcraft_ui_egui::space_mouse::buttons_hook(app, &ctx, mouse.buttons(), &mut raw);
            ctx.run_ui(raw.clone(), |_| {}).textures_delta.clear();
            raw.events.iter().filter(|e| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, .. })).count()
        };
        let report = |down: bool| publish(&ctx, &shared, layout, &[3, u8::from(down)]);
        // The reader has just connected to the device, with the button still held.
        connected(&ctx, &shared, Source::Hid(ids));
        match order {
            // A frame is drawn before the device has reported anything (the repaint connecting asks for)...
            "a frame first" => assert_eq!(escapes(&mut app, &mouse), 0),
            // ...or the first report comes first...
            "the report first" => {}
            // ...or the UI has seen this device with nothing down, then the reader disconnects and connects
            // again and the first report shows the button held, all between two frames.
            _ => {
                report(false);
                assert_eq!(escapes(&mut app, &mouse), 0, "a look with nothing down");
                reset(&ctx, &shared);
                connected(&ctx, &shared, Source::Hid(ids));
            }
        }
        // ...and then the first report shows the button still down.
        report(true);
        assert_eq!(escapes(&mut app, &mouse), 0, "{order}: the switch sends no Esc");
        report(true);
        assert_eq!(escapes(&mut app, &mouse), 0, "{order}: and holding is not pressing");
        report(false);
        assert_eq!(escapes(&mut app, &mouse), 0, "{order}: letting go is not a press");
        report(true);
        assert_eq!(escapes(&mut app, &mouse), 1, "{order}: a fresh press sends one");
        report(true);
        assert_eq!(escapes(&mut app, &mouse), 0);
        // A tap that is down and up again before the UI looks is still a press.
        report(false);
        report(true);
        report(false);
        assert_eq!(escapes(&mut app, &mouse), 1, "{order}: a quick tap between two looks");
    }

    /// A daemon that sends a record every couple of milliseconds, never going quiet, is still left for
    /// the device when it returns (Automatic prefers the device).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_busy_daemon_is_left_for_the_device_that_returns() {
        use machine::{Fake, IDS, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: false, daemon: true, openable: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        let until = Instant::now() + Duration::from_secs(3);
        // The daemon streams without a pause from the start.
        while reader.key().as_deref() != Some("spacenavd") {
            assert!(Instant::now() < until, "the daemon is never read");
            fake.daemon_sends_a_record();
            std::thread::sleep(Duration::from_millis(2));
        }
        fake.world().device = true;
        let key = Source::Hid(Some(IDS)).key();
        while reader.key().as_deref() != Some(key.as_str()) {
            assert!(Instant::now() < until, "still reading {:?} with the device back", reader.key());
            fake.daemon_sends_a_record();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// With the device and the daemon both there and Automatic, the device is read from the start, with no
    /// calibration saved for it.
    #[cfg(target_os = "linux")]
    #[test]
    fn automatic_reads_a_device_with_nothing_saved_for_it() {
        use machine::{Fake, IDS, Running};
        let fake = Fake::default();
        *fake.world() = machine::World { device: true, daemon: true, openable: true, ..Default::default() };
        let reader = Running::start(SpaceMouseDriver::Automatic, fake.clone());
        reader.reads(&Source::Hid(Some(IDS)).key());
        assert_eq!(fake.world().connects, 0, "the daemon was never connected");
    }

    /// A device that cannot be opened (no permission) gives way to the daemon; once the permission is
    /// fixed it is taken within the wait, without the read of the daemon flapping before that, and the
    /// saved driver choice is untouched.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_device_that_becomes_readable_is_taken_from_the_daemon_within_the_retry_wait() {
        use machine::{Fake, IDS, Running};
        for driver in [SpaceMouseDriver::Direct, SpaceMouseDriver::Automatic] {
            let fake = Fake::default();
            *fake.world() = machine::World { device: true, daemon: true, openable: false, ..Default::default() };
            let reader = Running::start(driver, fake.clone());
            reader.reads("spacenavd");
            // Still not readable, over two waits: the daemon read goes on, one connection, a few probes.
            let slept = std::time::Instant::now();
            std::thread::sleep(Duration::from_millis(700));
            let waited = slept.elapsed();
            assert_eq!(reader.key().as_deref(), Some("spacenavd"), "{driver:?}");
            assert_eq!(fake.world().connects, 1, "{driver:?}: the daemon read was not restarted for a device that still cannot be read");
            let opens = fake.world().opens;
            // A loaded machine can sleep far past 700 ms: bound the tries by the time that really passed.
            let allowed = 4 + (waited.as_millis().saturating_sub(700) / 300) as u32;
            assert!(opens <= allowed, "{driver:?}: {opens} tries in {waited:?} with a 300 ms wait");
            // The permission is fixed.
            fake.world().openable = true;
            reader.reads(&Source::Hid(Some(IDS)).key());
            assert_eq!(reader.drivers.choice(), driver, "the saved choice is not changed");
        }
    }

    /// After the section's Restore (which puts the driver back to Automatic) the calibration that applies is
    /// the one for the reader that is read now: the device's own when Automatic reads the device (it does
    /// whenever it opens, so from Direct or from Spacenavd the device's calibration applies), and none when
    /// the device cannot be opened and the daemon is read under its own key. Real reader, stand-in machine,
    /// the app's own tick.
    #[cfg(target_os = "linux")]
    #[test]
    fn after_a_restore_the_calibration_that_applies_is_the_one_of_the_reader_being_read() {
        use machine::{Fake, IDS, Running};
        let key = Source::Hid(Some(IDS)).key();
        // (driver before, device opens, calibrated, key read after the restore, calibration applies after)
        let cases = [
            (SpaceMouseDriver::Direct, true, true, key.as_str(), true),
            (SpaceMouseDriver::Direct, true, false, key.as_str(), false),
            (SpaceMouseDriver::Spacenavd, true, true, key.as_str(), true),
            (SpaceMouseDriver::Spacenavd, true, false, key.as_str(), false),
            (SpaceMouseDriver::Direct, false, true, "spacenavd", false),
        ];
        for (before, openable, calibrated, expected, applies) in cases {
            let fake = Fake::default();
            *fake.world() = machine::World { device: true, daemon: true, openable, ..Default::default() };
            let reader = Running::start(before, fake.clone());
            let mut app = SolveApp::new(solidcraft_engine::Session::default(), solidcraft_ui_egui::Services::default());
            app.home.open = false;
            app.preferences.space_mouse_driver = before;
            if calibrated {
                app.preferences.space_mouse_calibrations.insert(key.clone(), resting_at_100());
            }
            let now = Instant::now();
            let mut mouse = SpaceMouse {
                inactive: false,
                shared: Arc::clone(&reader.shared),
                drivers: Arc::clone(&reader.drivers),
                last_frame: now,
                driver_mapping: DriverMapping::object_mode(),
                mapping_checked_at: now,
                wheel: WheelGuard::default(),
                started: now,
                calibration: None,
                settle: Settle::default(),
            };
            let ctx = Context::default();
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
            let settle = |mouse: &mut SpaceMouse, app: &mut SolveApp, want: &str| {
                let until = Instant::now() + Duration::from_secs(3);
                loop {
                    // A daemon that streams without a pause is not left until it pauses, so it is only fed
                    // while it is the reader that is awaited.
                    if want == "spacenavd" {
                        fake.daemon_sends_a_record();
                    }
                    mouse.tick_at(app, &ctx, Instant::now());
                    if app.space_mouse.device.as_deref() == Some(want) {
                        return;
                    }
                    assert!(Instant::now() < until, "{before:?}/{openable}: reading {:?}, not {want}", app.space_mouse.device);
                    std::thread::sleep(Duration::from_millis(5));
                }
            };
            // The reader as the setting has it before the restore.
            let first = if before == SpaceMouseDriver::Direct && openable { key.as_str() } else { "spacenavd" };
            settle(&mut mouse, &mut app, first);
            solidcraft_ui_egui::prefs::restore_space_mouse_defaults(&mut app);
            assert_eq!(app.preferences.space_mouse_driver, SpaceMouseDriver::Automatic);
            settle(&mut mouse, &mut app, expected);
            assert_eq!(calibration(&app).is_some(), applies, "{before:?}/{openable}/{calibrated}: the calibration that applies");
            if applies {
                assert_eq!(app.preferences.space_mouse_calibrations.len(), 1, "nothing was copied between keys");
            }
        }
    }
}
