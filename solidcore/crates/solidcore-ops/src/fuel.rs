//! Fuel: a deterministic work budget for ops calls, so a call that is going nowhere stops early
//! with [`crate::Error::OutOfFuel`] instead of running for minutes and failing anyway.
//!
//! - **What it counts.** One unit is one poll of the kernel's checks at its outer loops: the
//!   steps of intersection marching and tracing, the fillet solver and its corners, the
//!   boolean's classification and merge, offset, stitch and heal, integration. These are the
//!   same checks [`crate::cancel`] stops at. A count of work, never of time, so a call spends
//!   the same fuel on every machine, under load, in CI and in a debug build, and a limit
//!   stops it at the same point everywhere.
//! - **Nothing else changes.** A check only counts; no computation reads the count. A call
//!   that finishes within its fuel returns exactly what it returned without fuel.
//! - **Running out** stops the call at the kernel's next check. The call answers
//!   [`crate::Error::OutOfFuel`], never a partial body passed off as a result: like a
//!   cancelled call, a call whose fuel ran out returns no result even if the kernel finished,
//!   and puts back the body it was editing ([`crate::session`]).
//! - **Defaults:** none yet. Every call runs without a limit unless its caller sets one with
//!   [`within`]; [`DEFAULTS`] is empty. A valid STEP part read back as sheet metal spent more
//!   than ten times the most any corpus case had spent in one call, so a fixed per-call
//!   limit would refuse valid work. Limits relative to the size of the input come later, from
//!   measurement (tangency-labs/solidcore#3390).
//! - **Callers** change it for the calls made inside [`within`]: [`Fuel::Times`] for a
//!   "try harder" retry (no effect until calls have defaults), [`Fuel::Limit`] for an exact
//!   budget, [`Fuel::Unlimited`] for none. [`counting`] measures the fuel spent by the calls
//!   made inside it without imposing a limit of its own, keeping ordinary unlimited calls
//!   outside it on their parallel path.
//!   Work that starts threads hands them [`current`] and runs each [`within`] it.

use std::cell::Cell;

/// The fuel the ops calls made [`within`] it run with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fuel {
    /// Each call's default ([`default_limit`]).
    #[default]
    Default,
    /// `n` times each call's default, for a retry that tries harder (a call without a default
    /// still runs without a limit).
    Times(u64),
    /// Exactly this many work units for each call.
    Limit(u64),
    /// No limit.
    Unlimited,
}

impl Fuel {
    /// The work units `call` may spend under this fuel; `None`: no limit.
    #[must_use]
    pub fn limit(self, call: &str) -> Option<u64> {
        match self {
            Fuel::Default => default_limit(call),
            Fuel::Times(n) => default_limit(call).map(|d| d.saturating_mul(n)),
            Fuel::Limit(n) => Some(n),
            Fuel::Unlimited => None,
        }
    }
}

/// Each call's default fuel, by its session call name (the name [`crate::FailureCode::call`]
/// and [`crate::session::current_call`] give), kept sorted by name. A call left out runs
/// without a limit. Empty: no call has a default yet. A fixed limit per call is not enough;
/// a valid STEP part spent 1,746,027 units in one `planar_regions_boolean`, more than ten
/// times the corpus's most (171,864). Defaults relative to the input's size come with their
/// measurements (tangency-labs/solidcore#3390).
const DEFAULTS: &[(&str, u64)] = &[];

/// The default fuel of `call` ([`DEFAULTS`]); `None` for a call with none measured, which runs
/// without a limit.
#[must_use]
pub fn default_limit(call: &str) -> Option<u64> {
    DEFAULTS
        .binary_search_by(|(name, _)| (*name).cmp(call))
        .ok()
        .and_then(|i| DEFAULTS.get(i))
        .map(|&(_, n)| n)
}

thread_local! {
    static CURRENT: Cell<Fuel> = const { Cell::new(Fuel::Default) };
    static SPENT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Runs `f` with `fuel` over the ops calls it makes on this thread, putting back the fuel before
/// after it, also on a panic. An inner scope replaces an outer one.
pub fn within<R>(fuel: Fuel, f: impl FnOnce() -> R) -> R {
    /// The fuel before, put back on drop.
    struct Restore(Fuel);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0;
            CURRENT.with(|c| c.set(previous));
        }
    }
    let _restore = Restore(CURRENT.with(|c| c.replace(fuel)));
    f()
}

/// Runs `f` while counting the fuel units spent by the ops calls made on this thread, returning
/// `f`'s result and the total units spent.
///
/// Outside `counting`, unlimited calls carry no counter and keep their parallel paths. Inside
/// `counting`, each call runs with a counter (serially where deterministic poll counts require
/// it) and adds the units it spent to this scope, whether it finishes, refuses, runs out of
/// fuel, or is cancelled. Any active fuel limit from [`within`] still stops a call with
/// [`crate::Error::OutOfFuel`] as usual. Nested `counting` scopes each report the units spent
/// inside them and credit enclosing scopes too; a panic restores the enclosing state.
pub fn counting<R>(f: impl FnOnce() -> R) -> (R, u64) {
    /// Restores the enclosing counter on drop (normal return or panic), adding this scope's total.
    struct Restore(Option<u64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let outer = self.0;
            SPENT.with(|s| {
                let inner = s.get().unwrap_or(0);
                s.set(outer.map(|prev| prev.saturating_add(inner)));
            });
        }
    }
    let restore = Restore(SPENT.with(|s| s.replace(Some(0))));
    let value = f();
    let spent = SPENT.with(|s| s.get().unwrap_or(0));
    drop(restore);
    (value, spent)
}

/// Whether this thread is inside a [`counting`] scope.
pub(crate) fn is_counting() -> bool {
    SPENT.with(|s| s.get().is_some())
}

/// Adds `units` spent by a kernel call to this thread's active [`counting`] scope, if any.
pub(crate) fn add_spent(units: u64) {
    SPENT.with(|s| {
        if let Some(total) = s.get() {
            s.set(Some(total.saturating_add(units)));
        }
    });
}

/// How many polar boxes of surface patches the kernel computed on this thread so far: a count
/// of work (each a pass over a patch's control net), the same on every machine. A test reads it
/// before and after a call to see that call's work; counting changes nothing the kernel computes.
#[must_use]
pub fn polar_boxes_built() -> u64 {
    solidcore::surface::surface_cache::p1::polar_boxes_built()
}

/// How many times the kernel looked for a closest point near a place where a surface comes
/// together, on this thread so far: a count of work as [`polar_boxes_built`] is (each builds
/// curves of the surface anew), read by tests only.
#[must_use]
pub fn singular_inversions() -> u64 {
    solidcore::surface::surface::p8::singular_inversions()
}

/// The fuel over this thread's ops calls, to hand to the threads its work starts.
#[must_use]
pub fn current() -> Fuel {
    CURRENT.with(Cell::get)
}

/// The work units `call` may spend on this thread now ([`current`]'s [`Fuel::limit`]).
pub(crate) fn limit(call: &str) -> Option<u64> {
    current().limit(call)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sorted_and_positive() {
        assert!(
            DEFAULTS.windows(2).all(|w| w[0].0 < w[1].0),
            "DEFAULTS sorted, no repeats"
        );
        assert!(DEFAULTS.iter().all(|&(_, n)| n > 0));
    }

    #[test]
    fn scopes_set_and_restore() {
        assert_eq!(current(), Fuel::Default);
        within(Fuel::Limit(7), || {
            assert_eq!(limit("any call"), Some(7));
            within(Fuel::Unlimited, || assert_eq!(limit("any call"), None));
            assert_eq!(current(), Fuel::Limit(7));
        });
        assert_eq!(current(), Fuel::Default);
        let r = std::panic::catch_unwind(|| within(Fuel::Limit(1), || panic!("inside")));
        assert!(r.is_err());
        assert_eq!(current(), Fuel::Default);
    }

    #[test]
    fn times_scales_only_a_default() {
        assert_eq!(Fuel::Times(10).limit("no such call"), None);
        assert_eq!(Fuel::Default.limit("no such call"), None);
        // no call has a default yet: the boolean and the planar region boolean run unlimited
        assert_eq!(Fuel::Default.limit("SmApiBoolean"), None);
        assert_eq!(Fuel::Default.limit("planar_regions_boolean"), None);
        if let Some(&(call, n)) = DEFAULTS.first() {
            assert_eq!(Fuel::Times(3).limit(call), Some(n * 3));
        }
    }

    #[test]
    fn counting_scopes_nest_and_restore_on_panic() {
        assert!(!is_counting());
        add_spent(5);
        assert!(!is_counting());

        let (inner, outer_spent) = counting(|| {
            assert!(is_counting());
            add_spent(4);
            let (tag, inner_spent) = counting(|| {
                assert!(is_counting());
                add_spent(7);
                "done"
            });
            assert_eq!(tag, "done");
            assert_eq!(inner_spent, 7);
            add_spent(2);
            inner_spent
        });
        assert_eq!(inner, 7);
        assert_eq!(outer_spent, 13);
        assert!(!is_counting());

        let panicked = std::panic::catch_unwind(|| {
            counting(|| {
                add_spent(9);
                panic!("inside counting");
            })
        });
        assert!(panicked.is_err());
        assert!(!is_counting());
    }
}
