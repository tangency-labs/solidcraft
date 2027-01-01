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
//!   [`within_total`] gives a whole attempt one shared tank across calls and worker threads.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use solidcore::kernel::CancelToken;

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
    static CURRENT: RefCell<Context> = const { RefCell::new(Context { fuel: Fuel::Default, totals: Vec::new() }) };
    static SPENT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// A per-call policy together with shared total budgets, captured by [`current`].
/// Cloning it shares the tanks; it never grants another allowance to a worker.
#[derive(Clone, Debug, Default)]
pub struct Context {
    fuel: Fuel,
    totals: Vec<Arc<Total>>,
}

#[derive(Debug)]
struct Total {
    units: u64,
    tank: CancelToken,
    caller_stopped: AtomicBool,
}

impl Total {
    fn remaining(&self) -> u64 {
        self.units.saturating_sub(self.tank.polls().unwrap_or(0))
    }
}

impl Context {
    /// The per-call policy, without its enclosing totals.
    #[must_use]
    pub const fn policy(&self) -> Fuel {
        self.fuel
    }

    /// Whether these settings require deterministic, serial work accounting.
    #[must_use]
    pub fn counts_polls(&self) -> bool {
        !self.totals.is_empty()
    }
}

impl From<Fuel> for Context {
    fn from(fuel: Fuel) -> Self {
        Self {
            fuel,
            totals: Vec::new(),
        }
    }
}

/// Runs `f` with a per-call policy or captured [`Context`], restoring the enclosing state
/// also on a panic. The per-call policy replaces the outer policy; total budgets accumulate,
/// so neither `Fuel::Unlimited` nor a captured worker context can evade an enclosing total.
pub fn within<R>(fuel: impl Into<Context>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Context>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                CURRENT.with(|c| c.replace(previous));
            }
        }
    }
    let mut next = fuel.into();
    CURRENT.with(|c| {
        for total in &c.borrow().totals {
            if !next.totals.iter().any(|t| Arc::ptr_eq(t, total)) {
                next.totals.push(Arc::clone(total));
            }
        }
    });
    let _restore = Restore(Some(CURRENT.with(|c| c.replace(next))));
    f()
}

/// Runs `f` with one deterministic budget across all of its ops calls, including workers
/// running under [`current`]. Every kernel poll spends one unit from each enclosing tank;
/// each call also retains its own per-call limit, so the smallest remaining allowance holds.
/// No clock is read. Ordinary calls outside this scope keep their uncounted parallel path.
///
/// Returns the result and whether **this total alone** ran out. An enclosing total running
/// out, the caller's per-call fuel running out (including a tie), or caller cancellation
/// takes precedence: the boolean is false and the caller's stop must be passed on. A retry
/// may therefore treat `true` as its own refusal without swallowing the caller's stop.
/// A panic restores the outer settings; units already spent stay spent in outer tanks.
pub fn within_total<R>(units: u64, f: impl FnOnce() -> R) -> (R, bool) {
    let mut context = current();
    let outer = context.totals.clone();
    let total = Arc::new(Total {
        units,
        tank: CancelToken::with_fuel(units),
        caller_stopped: AtomicBool::new(false),
    });
    context.totals.push(Arc::clone(&total));
    let result = within(context, f);
    let ran_out = total.tank.out_of_fuel().is_some()
        && !total.caller_stopped.load(Ordering::Relaxed)
        && !outer.iter().any(|t| t.tank.out_of_fuel().is_some())
        && !crate::cancel::current().is_some_and(|t| t.is_explicitly_cancelled());
    (result, ran_out)
}

/// Joins all active totals to the call's tank. The kernel polls every member of a joined
/// token even after one stops, so ties with the caller's tank remain observable.
pub(crate) fn with_totals(mut tank: Option<CancelToken>) -> Option<CancelToken> {
    CURRENT.with(|c| {
        for total in &c.borrow().totals {
            tank = Some(match tank.take() {
                Some(t) => t.either(&total.tank),
                None => total.tank.clone(),
            });
        }
    });
    tank
}

/// A stop belonging to the caller, never to an optional retry's total.
pub(crate) fn caller_stopped() {
    CURRENT.with(|c| {
        for total in &c.borrow().totals {
            total.caller_stopped.store(true, Ordering::Relaxed);
        }
    });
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

/// The policy and shared totals over this thread's calls, to hand to threads its work starts.
#[must_use]
pub fn current() -> Context {
    CURRENT.with(|c| c.borrow().clone())
}

/// The caller's per-call allowance, independent of the optional total tanks.
pub(crate) fn own_limit(call: &str) -> Option<u64> {
    CURRENT.with(|c| c.borrow().fuel.limit(call))
}

/// The smaller of the per-call allowance and every enclosing total's remaining allowance.
pub(crate) fn limit(call: &str) -> Option<u64> {
    CURRENT.with(|c| {
        let context = c.borrow();
        context
            .totals
            .iter()
            .fold(context.fuel.limit(call), |limit, t| {
                let remaining = t.remaining();
                Some(limit.map_or(remaining, |n| n.min(remaining)))
            })
    })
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
        assert_eq!(current().policy(), Fuel::Default);
        within(Fuel::Limit(7), || {
            assert_eq!(limit("any call"), Some(7));
            within(Fuel::Unlimited, || assert_eq!(limit("any call"), None));
            assert_eq!(current().policy(), Fuel::Limit(7));
        });
        assert_eq!(current().policy(), Fuel::Default);
        let r = std::panic::catch_unwind(|| within(Fuel::Limit(1), || panic!("inside")));
        assert!(r.is_err());
        assert_eq!(current().policy(), Fuel::Default);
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

    fn poll_n(n: usize) -> crate::Result<()> {
        crate::session::run("total fuel test", |k| {
            for _ in 0..n {
                k.check_cancelled("fuel::tests::poll_n")?;
            }
            Ok(())
        })
    }

    #[test]
    fn a_total_is_spent_across_calls_and_not_reset_by_unlimited() {
        let (result, ran_out) = within_total(5, || {
            poll_n(3)?;
            assert_eq!(limit("any call"), Some(2));
            within(Fuel::Unlimited, || poll_n(3))
        });
        assert!(matches!(
            result,
            Err(crate::Error::OutOfFuel { limit: 5, .. })
        ));
        assert!(ran_out);
        assert_eq!(limit("any call"), None);
        // Neither counting nor a tank leaks into the first/plain path.
        assert_eq!(
            crate::session::run("after total", |k| Ok(k.cancel.is_none())),
            Ok(true)
        );
    }

    #[test]
    fn nested_totals_obey_the_smaller_remaining_allowance() {
        let ((result, inner_out), outer_out) = within_total(8, || {
            poll_n(2).unwrap();
            let inner = within_total(3, || poll_n(4));
            assert_eq!(limit("any call"), Some(2));
            inner
        });
        assert!(result.is_err());
        assert!(inner_out);
        assert!(!outer_out);

        let ((result, inner_out), outer_out) = within_total(3, || {
            poll_n(2).unwrap();
            within_total(8, || poll_n(2))
        });
        assert!(result.is_err());
        assert!(!inner_out, "the enclosing budget is the caller's stop");
        assert!(outer_out);
    }

    #[test]
    fn a_callers_own_limit_and_a_tie_take_precedence_over_a_total() {
        for own in [2, 3] {
            let (result, ran_out) = within(Fuel::Limit(own), || {
                within_total(3, || {
                    assert_eq!(limit("any call"), Some(own));
                    poll_n(4)
                })
            });
            assert!(matches!(result, Err(crate::Error::OutOfFuel { limit, .. }) if limit == own));
            assert!(!ran_out, "caller fuel must pass through even on a tie");
        }
    }

    #[test]
    fn a_callers_cancel_is_passed_on_even_when_the_total_runs_out() {
        let token = CancelToken::after_polls(3);
        let (result, ran_out) = crate::cancel::within(&token, || within_total(1, || poll_n(5)));
        assert_eq!(result, Err(crate::Error::Cancelled));
        assert!(!ran_out);

        let token = CancelToken::new();
        let (result, ran_out) = crate::cancel::within(&token, || {
            within_total(1, || {
                let result = poll_n(2);
                token.cancel();
                result
            })
        });
        assert!(result.is_err());
        assert!(
            !ran_out,
            "explicit cancellation also wins after the last call"
        );
    }

    #[test]
    fn totals_follow_workers_without_a_new_allowance() {
        let (result, ran_out) = within_total(5, || {
            poll_n(2)?;
            let settings = current();
            std::thread::spawn(move || within(settings, || poll_n(4)))
                .join()
                .unwrap()
        });
        assert!(matches!(
            result,
            Err(crate::Error::OutOfFuel { limit: 5, .. })
        ));
        assert!(ran_out);

        let here = std::thread::current().id();
        let (mapped, ran_out) = within_total(9, || {
            crate::session::map_parallel(vec![2, 3, 4], |n| {
                assert_eq!(std::thread::current().id(), here);
                poll_n(n)
            })
        });
        assert_eq!(mapped, Ok(vec![(), (), ()]));
        assert!(!ran_out);
    }

    #[test]
    fn a_total_panic_restores_the_outer_state_and_keeps_its_spending() {
        let ((), ran_out) = within_total(9, || {
            poll_n(2).unwrap();
            let panicked = std::panic::catch_unwind(|| {
                within_total(4, || {
                    poll_n(3).unwrap();
                    panic!("inside total");
                })
            });
            assert!(panicked.is_err());
            assert_eq!(limit("any call"), Some(4));
            poll_n(4).unwrap();
        });
        assert!(!ran_out);
        assert!(!current().counts_polls());
        assert_eq!(current().policy(), Fuel::Default);
    }
}
