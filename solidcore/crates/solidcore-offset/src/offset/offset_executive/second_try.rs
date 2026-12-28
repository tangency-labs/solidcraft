//! Not upstream: a second try at a refused shell, held to a count of work (solidcraft#38871).
//!
//! Upstream: none (solidcore-native).
//!
//! Most shells that are refused stay refused, and each try is a whole shell. So a second try
//! - comes only after what it is made for, which its caller checks;
//! - starts no other second try inside itself, which its caller sees to;
//! - ends after a count of the kernel's checks for a cancellation, its caller's, and at once on one.
//!
//! Where the caller makes the same shell several times, all its second tries share that count, and
//! where it asks for none, none is made ([`crate::kernel::SecondTries`]).
//!
//! The checks are counted, not timed, so a shell builds or is refused alike on every machine
//! ([`CancelToken::with_fuel`]).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::error::Result;
use crate::kernel::{CancelToken, Kernel};

const OP: &str = "offset::offset_executive::second_try";

/// `run`'s result, a second try at a shell that was refused, within what the second tries before it
/// left of `polls` checks of the kernel; `None` where it fails, its work is spent or it is not to be
/// made ([`crate::kernel::SecondTries`]), and then the caller's first refusal stands.
///
/// # Errors
///
/// A cancellation of the caller's, or the caller's own work budget spent.
pub(super) fn within_its_work<T>(
    kernel: &mut Kernel,
    polls: u64,
    run: impl FnOnce(&mut Kernel) -> Result<T>,
) -> Result<Option<T>> {
    let Some(polls) = kernel.second_tries.left_of(polls) else {
        return Ok(None);
    };
    let caller = kernel.cancel_token().cloned();
    let work = CancelToken::with_fuel(polls);
    kernel.set_cancel_token(match &caller {
        Some(caller) => work.either(caller),
        None => work.clone(),
    });
    let made = run(kernel);
    kernel
        .second_tries
        .spend(work.polls().unwrap_or(polls).min(polls));
    match caller {
        Some(caller) => kernel.set_cancel_token(caller),
        None => kernel.clear_cancel_token(),
    }
    match made {
        Ok(made) => Ok(Some(made)),
        // (the try's own work spent is no stop of the caller's: that one is asked for beside it)
        Err(e) if e.is_cancelled() && work.out_of_fuel().is_none() => Err(e),
        Err(e) if e.is_cancelled() => kernel.check_cancelled(OP).map(|()| None),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SolidError;

    /// The checks the tries here may run for.
    const POLLS: u64 = 1000;

    /// Checks until one stops it, counting them.
    fn until_stopped(kernel: &Kernel, checks: &mut u64) -> Result<()> {
        loop {
            kernel.check_cancelled(OP)?;
            *checks += 1;
        }
    }

    /// It spends its work and no more, and the first refusal stands. Twice the same.
    #[test]
    fn a_second_try_ends_with_its_work() {
        let mut k = Kernel::default();
        for _ in 0..2 {
            let mut checks = 0;
            let made = within_its_work(&mut k, POLLS, |k| until_stopped(k, &mut checks));
            assert!(matches!(made, Ok(None)), "{made:?}");
            assert_eq!(checks, POLLS);
            assert!(k.cancel_token().is_none());
        }
    }

    /// A try that takes just the limit is made; with one check more the first refusal stands.
    #[test]
    fn a_second_try_is_made_up_to_its_limit() {
        let mut k = Kernel::default();
        for (checks, made) in [(POLLS, true), (POLLS + 1, false)] {
            let got = within_its_work(&mut k, POLLS, |k| {
                for _ in 0..checks {
                    k.check_cancelled(OP)?;
                }
                Ok(())
            });
            assert_eq!(got.unwrap().is_some(), made, "{checks}");
        }
    }

    /// The second tries at one shell share the limit, also where the caller makes the shell again;
    /// with it spent, or none asked for, none starts.
    #[test]
    fn second_tries_share_one_limit() {
        let mut k = Kernel::default();
        k.second_tries.start(Some(0), false);
        let some = |k: &Kernel| (0..400).try_for_each(|_| k.check_cancelled(OP));
        assert!(matches!(
            within_its_work(&mut k, POLLS, |k| some(k)),
            Ok(Some(()))
        ));
        assert_eq!(k.second_tries.spent(), Some(400));
        k.second_tries.start(Some(400), false);
        assert!(matches!(
            within_its_work(&mut k, POLLS, |k| some(k)),
            Ok(Some(()))
        ));
        let mut checks = 0;
        let made = within_its_work(&mut k, POLLS, |k| until_stopped(k, &mut checks));
        assert!(matches!(made, Ok(None)), "{made:?}");
        assert_eq!((checks, k.second_tries.spent()), (200, Some(POLLS)));
        let mut started = false;
        let made = within_its_work(&mut k, POLLS, |_| {
            started = true;
            Ok(())
        });
        assert!(matches!(made, Ok(None)) && !started && !k.second_tries.left_out());
        k.second_tries.start(None, true);
        let made = within_its_work(&mut k, POLLS, |_| {
            started = true;
            Ok(())
        });
        assert!(matches!(made, Ok(None)) && !started && k.second_tries.left_out());
    }

    /// A cancellation of the caller's ends it at once and is the answer, also where the try's
    /// work is spent by then; so is the caller's own budget spent.
    #[test]
    fn a_second_try_ends_with_a_cancellation() {
        for spent in [false, true] {
            let mut k = Kernel::default();
            let caller = CancelToken::new();
            k.set_cancel_token(caller.clone());
            let mut checks = 0;
            let made = within_its_work(&mut k, POLLS, |k| {
                if spent {
                    let _ = until_stopped(k, &mut 0);
                }
                caller.cancel();
                until_stopped(k, &mut checks)
            });
            assert!(
                matches!(made, Err(SolidError::Cancelled { .. })),
                "{made:?}"
            );
            assert_eq!(checks, 0);
        }
        let mut k = Kernel::default();
        k.set_cancel_token(CancelToken::with_fuel(5));
        let mut checks = 0;
        let made = within_its_work(&mut k, POLLS, |k| until_stopped(k, &mut checks));
        assert!(
            matches!(made, Err(SolidError::OutOfFuel { .. })),
            "{made:?}"
        );
        assert_eq!(checks, 5);
    }
}
