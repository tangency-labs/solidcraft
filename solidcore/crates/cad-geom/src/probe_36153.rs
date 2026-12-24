//! Diagnostics for solidcraft#36153 (a shell refused for a trim curve's tight end), not to be
//! merged: switches a test sets to leave one step of the surface intersection out, and the lines
//! the steps write while it does. With no switch set, nothing is kept and nothing changes.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

/// Keep the lines.
pub const ON: u32 = 1;
/// A trace never ends early on a boundary both surfaces share.
pub const NO_SHARED_END: u32 = 2;
/// Such an end takes the previous point's tangent as it is, not reflected across the chord.
pub const SHARED_END_PREV_TANGENT: u32 = 4;
/// Such an end is looked for within the tolerance at tangent points too, not ten times it.
pub const SHARED_END_ONE_TOL: u32 = 8;
/// Every span's end derivatives are as long as its step (as in 0.70.0).
pub const STEP_SPEED: u32 = 16;
/// The curves' ends at nodes stay as traced (as before 0.67.0).
pub const NO_NODE_ENDS: u32 = 32;

static SWITCHES: AtomicU32 = AtomicU32::new(0);
static LINES: Mutex<Vec<(Option<[f64; 3]>, String)>> = Mutex::new(Vec::new());

/// Sets the switches.
pub fn set(switches: u32) {
    SWITCHES.store(switches, Ordering::SeqCst);
}

/// Whether `switch` is set.
#[must_use]
pub fn has(switch: u32) -> bool {
    SWITCHES.load(Ordering::Relaxed) & switch != 0
}

/// Keeps a line about the point `at` (`None`: about no one point) while [`ON`].
pub fn say(at: Option<[f64; 3]>, line: impl FnOnce() -> String) {
    if has(ON) {
        let line = line();
        let mut lines = LINES.lock().unwrap_or_else(PoisonError::into_inner);
        lines.push((at, line));
    }
}

/// The lines kept since the last call.
#[must_use]
pub fn take() -> Vec<(Option<[f64; 3]>, String)> {
    std::mem::take(&mut *LINES.lock().unwrap_or_else(PoisonError::into_inner))
}
