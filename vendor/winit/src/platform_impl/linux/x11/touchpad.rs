//! SolidCraft (#14498): tells a touchpad's two-finger scroll from a mouse wheel.
//!
//! XInput2 reports both as motion of the same scroll valuators, counted in wheel notches, so winit
//! reported both as `LineDelta`. The X server does know the difference, in two ways:
//!
//! - Xorg gives every device a type (XInput 1), which its touchpad drivers (libinput, synaptics,
//!   evdev) set to `TOUCHPAD`.
//! - Xwayland merges all of a seat's pointers into its own devices. A wheel turns it by whole notches, or by
//!   120ths of one when it has a high resolution (`wl_pointer.axis_value120`). Fingers move it by a
//!   tenth of the distance they scroll, which is practically never such a step, and by zero when
//!   they lift.

use std::sync::atomic::{AtomicBool, Ordering};

use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::ConnectionExt as _;

use super::{X11Error, XConnection};

/// Read for each scroll and each new device; off is winit's own behaviour.
static TOUCHPAD_SCROLLS: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_touchpad_scrolls(on: bool) {
    TOUCHPAD_SCROLLS.store(on, Ordering::Relaxed);
}

/// Logical pixels in one wheel notch of a finger's scroll, as for a Windows touchpad.
pub(super) const PIXELS_PER_LINE: f64 = 40.0;

/// A swipe that Xwayland never ended (the pointer left the window first) is over after this pause.
const PAUSE_MS: u32 = 150;

/// Xwayland's pointer devices, a seat's number after the name: which of them scrolls depends on how
/// the pointer last moved.
const XWAYLAND_POINTERS: [&str; 2] = ["xwayland-pointer:", "xwayland-relative-pointer:"];

/// The devices whose XInput type is `TOUCHPAD`. None while the switch is off.
pub(super) fn touchpads(xconn: &XConnection) -> Vec<u16> {
    if !TOUCHPAD_SCROLLS.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let list = || -> Result<Vec<u16>, X11Error> {
        let conn = xconn.xcb_connection();
        let touchpad = conn.intern_atom(true, b"TOUCHPAD")?.reply()?.atom;
        if touchpad == x11rb::NONE {
            return Ok(Vec::new());
        }
        let devices = conn.xinput_list_input_devices()?.reply()?.devices;
        Ok(devices.iter().filter(|d| d.device_type == touchpad).map(|d| d.device_id.into()).collect())
    };
    list().unwrap_or_else(|e| {
        tracing::warn!("touchpads not found, their scroll stays a wheel's: {e}");
        Vec::new()
    })
}

/// What scrolls through one device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scroller {
    Wheel,
    Touchpad,
    /// An Xwayland pointer: a wheel or fingers, told apart by their steps.
    Xwayland {
        /// When the swipe that goes on last moved, in the server's milliseconds.
        swipe: Option<u32>,
    },
}

impl Scroller {
    pub(super) fn new(name: &str, id: u16, touchpads: &[u16]) -> Self {
        if !TOUCHPAD_SCROLLS.load(Ordering::Relaxed) {
            Self::Wheel
        } else if touchpads.contains(&id) {
            Self::Touchpad
        } else if XWAYLAND_POINTERS.iter().any(|p| name.starts_with(p)) {
            Self::Xwayland { swipe: None }
        } else {
            Self::Wheel
        }
    }

    /// Whether fingers made this event's scroll: `lines` has the wheel notches of each axis that
    /// moved, `time` is the event's.
    pub(super) fn fingers(&mut self, lines: &[f64], time: u32) -> bool {
        let swipe = match self {
            Self::Wheel => return false,
            Self::Touchpad => return true,
            Self::Xwayland { swipe } => swipe,
        };
        if lines.iter().all(|&l| l == 0.0) {
            // The fingers lifted: the end belongs to their swipe.
            return swipe.take().is_some();
        }
        let goes_on = swipe.is_some_and(|last| time.wrapping_sub(last) < PAUSE_MS);
        *swipe = (goes_on || !lines.iter().all(|&l| wheel_step(l))).then_some(time);
        swipe.is_some()
    }
}

/// Whether a wheel turns by `lines` notches: a whole number of 120ths. A finger's scroll comes in
/// 2560ths, so the nearest one that isn't a wheel's is 0.047 of a 120th away.
fn wheel_step(lines: f64) -> bool {
    let steps = lines * 120.0;
    (steps - steps.round()).abs() < 0.01
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wheel_never_scrolls_like_fingers() {
        let mut wheel = Scroller::Wheel;
        assert!(!wheel.fingers(&[0.34], 0));
        // Whole notches, several at once, and the parts of a high-resolution wheel.
        let mut xwayland = Scroller::Xwayland { swipe: None };
        for (i, lines) in [1.0, -1.0, 3.0, 0.125, -0.25, 1.0 / 120.0, 37.0 / 120.0, 0.0].into_iter().enumerate() {
            assert!(!xwayland.fingers(&[lines], 10 * i as u32), "{lines}");
        }
    }

    #[test]
    fn a_touchpad_always_scrolls_like_fingers() {
        let mut touchpad = Scroller::Touchpad;
        for lines in [1.0, 0.34, 0.0] {
            assert!(touchpad.fingers(&[lines], 0), "{lines}");
        }
    }

    /// The steps Xwayland 23.2.6 sent for finger scrolls of 3.4, 7.13 and 10 units and the lift.
    #[test]
    fn an_xwayland_swipe_lasts_until_the_fingers_lift() {
        let mut xwayland = Scroller::Xwayland { swipe: None };
        assert!(!xwayland.fingers(&[1.0], 0));
        assert!(xwayland.fingers(&[870.0 / 2560.0], 10));
        assert!(xwayland.fingers(&[0.05, 1825.0 / 2560.0], 20));
        assert!(xwayland.fingers(&[1.0], 30), "a whole notch within a swipe is the fingers'");
        assert!(xwayland.fingers(&[0.0, 0.0], 40), "the lift ends their swipe");
        assert!(!xwayland.fingers(&[0.0, 0.0], 50));
        assert!(!xwayland.fingers(&[1.0], 60), "the wheel turns again");
    }

    /// The lift never came: the wheel is a wheel again after a pause, also when the time wraps.
    #[test]
    fn an_xwayland_swipe_without_a_lift_ends_after_a_pause() {
        for start in [0, u32::MAX - 20] {
            let mut xwayland = Scroller::Xwayland { swipe: None };
            assert!(xwayland.fingers(&[0.34], start));
            assert!(xwayland.fingers(&[1.0], start.wrapping_add(100)));
            assert!(!xwayland.fingers(&[1.0], start.wrapping_add(400)));
            assert!(xwayland.fingers(&[0.34], start.wrapping_add(900)), "resting fingers go on");
        }
    }

    /// Every distance a finger can scroll in one event, but the one in 64 that is a wheel's too.
    #[test]
    fn finger_distances_are_told_from_wheel_steps() {
        let wheels = (1..=2560).filter(|&d| wheel_step(f64::from(d) / 2560.0)).count();
        assert_eq!(wheels, 2560 / 64);
    }
}
