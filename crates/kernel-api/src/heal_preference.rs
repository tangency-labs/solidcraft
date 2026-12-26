//! Whether imports and Repair heal a part's tolerance-scale defects: the app's preference
//! `heal_tolerance_defects` ([`set_heals_tolerance_defects`]), on by default, and a test's own
//! hold of it on its thread ([`heal_preference_for_tests`]). Moved unchanged from solidcore's
//! adapter, which heals and re-exports these; the stub build keeps the preference too, so the
//! app's switch reads back the same in every build.

use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether imports and Repair heal tolerance-scale defects ([`heals_tolerance_defects`]).
static HEALS: AtomicBool = AtomicBool::new(true);

thread_local! {
    /// The preference a test holds on this thread ([`heal_preference_for_tests`]), in place of
    /// [`HEALS`]: `None` unless one is held, so always in the app.
    static HELD: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether a STEP read from now on heals the parts SMLib's check fails, and Repair heals a part
/// first (as the app sets the kernel's `RepairOptions::heal_first`): the preference
/// `heal_tolerance_defects`, on unless [`set_heals_tolerance_defects`] turned it off.
pub fn heals_tolerance_defects() -> bool {
    HELD.with(Cell::get).unwrap_or_else(|| HEALS.load(Ordering::Relaxed))
}

/// Heal (`true`, the default) or keep as read the parts of the STEP files read from now on, and
/// have Repair heal first or not ([`heals_tolerance_defects`]). A read already done keeps what it
/// was read with: the cache of recent reads keeps the two apart. On a thread where a test holds
/// the preference ([`heal_preference_for_tests`]) it turns that thread's alone.
pub fn set_heals_tolerance_defects(on: bool) {
    let held = HELD.with(|h| {
        let held = h.get().is_some();
        if held {
            h.set(Some(on));
        }
        held
    });
    if !held {
        HEALS.store(on, Ordering::Relaxed);
    }
}

/// Holds the tolerance heal preference for a test that turns it ([`heal_preference_for_tests`]),
/// on the test's own thread; the thread has the preference it had before when it drops.
#[doc(hidden)]
pub struct HealPreferenceForTests {
    before: Option<bool>,
    /// Held by the thread it turns.
    _thread: PhantomData<*const ()>,
}

impl Drop for HealPreferenceForTests {
    fn drop(&mut self) {
        HELD.with(|h| h.set(self.before));
    }
}

/// For tests that turn the preference: sets it to `on` for the calling thread alone (turn it
/// again with [`set_heals_tolerance_defects`] while held). Under `cargo test` a crate's tests
/// run on threads of one process, and a test turning the process's switch changed the
/// evaluations of the tests running beside it (their cost tests saw work no change asked
/// for). The kernel reads the preference on the thread a read or Repair starts on, and its
/// workers take it from there, so the whole of the test's work sees what it holds.
#[doc(hidden)]
pub fn heal_preference_for_tests(on: bool) -> HealPreferenceForTests {
    let before = HELD.with(|h| h.replace(Some(on)));
    HealPreferenceForTests { before, _thread: PhantomData }
}

/// The calling thread's held heal preference override (`None` outside tests that hold one),
/// so the worker threads a kernel starts inherit the same setting.
pub fn held_current() -> Option<bool> {
    HELD.with(Cell::get)
}

/// Run `f` with this thread's held heal preference set to `held`, restoring it on exit.
pub fn within_held<R>(held: Option<bool>, f: impl FnOnce() -> R) -> R {
    let before = HELD.with(|h| h.replace(held));
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HELD.with(|h| h.set(self.0));
        }
    }
    let _restore = Restore(before);
    f()
}
