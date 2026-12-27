//! What a blend may spend on building a refused round again with a finer skin at a point end
//! ([`super::with_point_skins`]). Such a build costs as much as the one that was refused, a
//! blend asks for it at every step it tries again, and most are refused as well: without a limit
//! a refusal took over a minute longer.
//!
//! So a blend gets them once, after a refusal they help with ([`helps`]), and all together on
//! one tank of work ([`WORK`]). The tank is counted in work and not in time: the same blend
//! gives the same result on every machine. A build that runs dry is refused like any other; a
//! caller's own stop still ends the blend at once. A build that gives a round is not counted.
//!
//! An application that builds a refused blend again by other routes holds one allowance over all
//! of them ([`refused_rounds_scope`]).

use std::cell::RefCell;
use std::marker::PhantomData;

use solidcore::error::ErrorKind;

use crate::cancel::{self, CancelToken};
use crate::{Error, Result};

/// The work all extra builds of a blend may do, in the kernel's work units ([`crate::fuel`]).
/// Of 1,920 rounds of crossing vaults and lofts, those that only an extra build makes took up to
/// 203,042, and the longest refused one 1,685,677 (39 s). This many take 2 to 5 s.
const WORK: u64 = 225_000;

/// What is left of a blend's extra builds.
#[derive(Clone)]
struct Left {
    /// The work they may still do.
    tank: CancelToken,
    /// Whether they were refused already.
    refused: bool,
}

impl Left {
    fn new(work: u64) -> Self {
        Left {
            tank: CancelToken::with_fuel(work),
            refused: false,
        }
    }
}

thread_local! {
    /// The extra builds left to the blend running on this thread.
    static LEFT: RefCell<Option<Left>> = const { RefCell::new(None) };
}

/// What [`refused_rounds_scope`] holds: this thread's blends share one allowance of extra builds
/// until it is dropped.
#[derive(Debug)]
#[must_use = "the allowance is shared only while the scope is kept"]
pub struct RefusedRoundsScope {
    /// Whether this scope gave the allowance, and so takes it away again.
    outermost: bool,
    /// The allowance is this thread's.
    _thread: PhantomData<*const ()>,
}

impl Drop for RefusedRoundsScope {
    fn drop(&mut self) {
        if self.outermost {
            LEFT.with(|l| *l.borrow_mut() = None);
        }
    }
}

/// Until the returned scope is dropped, every blend this thread makes shares one allowance for
/// building refused rounds again with a finer skin where they narrow to a point: for an
/// application that makes one round by several routes, each after the one before was refused. A
/// scope within another shares its. With none held each blend has its own.
pub fn refused_rounds_scope() -> RefusedRoundsScope {
    scope_of(WORK)
}

fn scope_of(work: u64) -> RefusedRoundsScope {
    let outermost = LEFT.with(|l| {
        let mut left = l.borrow_mut();
        let none = left.is_none();
        if none {
            *left = Some(Left::new(work));
        }
        none
    });
    RefusedRoundsScope {
        outermost,
        _thread: PhantomData,
    }
}

/// Whether a round refused as `refused` can build with a finer skin at its point end: its trims
/// left its faces, or the body it made did not hold.
pub(super) fn helps(refused: &Error) -> bool {
    matches!(
        refused,
        Error::BlendFailed {
            class: ErrorKind::TrimLeaks | ErrorKind::Unsupported,
            ..
        } | Error::NotSolidBecause(..)
    )
}

/// Whether the blend running on this thread has extra builds left.
pub(super) fn left() -> bool {
    LEFT.with(|l| {
        l.borrow()
            .as_ref()
            .is_none_or(|l| !l.refused && l.tank.out_of_fuel().is_none())
    })
}

/// The extra builds of the blend running on this thread were refused: it gets no more.
pub(super) fn refused() {
    LEFT.with(|l| {
        if let Some(left) = l.borrow_mut().as_mut() {
            left.refused = true;
        }
    });
}

/// What the extra `build` makes with the work left, which is then all there again: `None` where
/// it is refused or runs out of it.
///
/// # Errors
/// The caller's own stop: a cancellation, or its fuel run out.
pub(super) fn extra<T>(build: impl FnOnce() -> Result<T>) -> Result<Option<T>> {
    let tank = LEFT
        .with(|l| l.borrow().as_ref().map(|l| l.tank.clone()))
        .unwrap_or_else(|| CancelToken::with_fuel(WORK));
    if tank.out_of_fuel().is_some() {
        return Ok(None);
    }
    match cancel::within(&tank, build) {
        Ok(made) => {
            tank.reset();
            Ok(Some(made))
        }
        // a call stopped by a dry tank answers as a cancelled one does ([`crate::session`]): it is
        // the caller's stop only where the caller's own token says so
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => {
            if tank.out_of_fuel().is_some() && !cancel::is_cancelled() {
                Ok(None)
            } else {
                Err(e)
            }
        }
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sharing<T>(work: u64, blend: impl FnOnce() -> T) -> T {
        let _scope = scope_of(work);
        blend()
    }

    /// A build that asks `polls` times whether to stop, as the kernel does.
    fn work(polls: u64) -> Result<u64> {
        for _ in 0..polls {
            if let Some(token) = cancel::current() {
                token.check("work").map_err(crate::error::status)?;
            }
        }
        Ok(polls)
    }

    /// A build refused after `polls` of work.
    fn refused_after(polls: u64) -> Result<u64> {
        work(polls).and(Err(Error::NoRoom))
    }

    #[test]
    fn the_extra_builds_of_a_blend_share_one_tank() {
        sharing(100, || {
            assert_eq!(extra(|| refused_after(60)), Ok(None));
            // a blend within the blend does not fill it again
            assert_eq!(
                sharing(100, || extra(|| work(60))),
                Ok(None),
                "40 were left"
            );
            assert!(!left());
            // dry: not even started
            assert_eq!(extra(|| -> Result<u64> { panic!("started") }), Ok(None));
        });
        // the next blend has its own
        sharing(100, || assert_eq!(extra(|| work(100)), Ok(Some(100))));
        assert!(cancel::current().is_none());
        assert!(LEFT.with(|l| l.borrow().is_none()));
    }

    /// A pattern of a round that only an extra build makes: each copy builds.
    #[test]
    fn an_extra_build_that_gives_a_round_is_not_counted() {
        sharing(100, || {
            for _ in 0..5 {
                assert_eq!(extra(|| refused_after(30)), Ok(None));
                assert_eq!(extra(|| work(60)), Ok(Some(60)));
            }
        });
    }

    /// Of the kernel's own calls: a round of a box stopped by the tank is refused, and
    /// the box is left as it was; stopped by the caller, it is the caller's stop.
    #[test]
    fn a_round_out_of_work_is_refused_and_not_cancelled() {
        use crate::{blend, make_box, Blend, Corners};
        let part = make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
        let before = part.volume(1e-9).unwrap();
        let round = || blend(&part, Blend::Round, &[0], &[2.0], &[], Corners::Filled);
        sharing(3, || {
            assert!(matches!(extra(round), Ok(None)));
            assert!(!left());
        });
        assert_eq!(part.volume(1e-9).unwrap(), before);
        let token = CancelToken::new();
        token.cancel();
        cancel::within(&token, || {
            sharing(3, || assert!(matches!(extra(round), Err(Error::Cancelled))));
        });
        assert!(round().is_ok());
    }

    #[test]
    fn extra_builds_refused_once_are_not_asked_for_again() {
        sharing(100, || {
            assert!(left());
            assert_eq!(extra(|| Err::<u64, _>(Error::NoRoom)), Ok(None));
            assert!(left(), "the other finer skin is still to be tried");
            refused();
            assert!(!left());
        });
        assert!(left(), "the next blend's");
    }

    /// The caller's stop is never taken for the tank run dry, whichever comes first.
    #[test]
    fn a_callers_stop_ends_an_extra_build() {
        let token = CancelToken::new();
        cancel::within(&token, || {
            sharing(100, || {
                let stopped = extra(|| {
                    work(50)?;
                    token.cancel();
                    work(1)
                });
                assert_eq!(stopped, Err(Error::Cancelled));
            });
        });
        for (own, given) in [(1000, 30), (100, 100)] {
            cancel::within(&CancelToken::with_fuel(given), || {
                sharing(own, || {
                    let stopped = extra(|| work(500));
                    assert!(
                        matches!(stopped, Err(Error::OutOfFuel { .. })),
                        "{own} {given}: {stopped:?}"
                    );
                });
            });
        }
    }

    #[test]
    fn only_the_refusals_a_finer_skin_mends_ask_for_one() {
        let failed = |class| Error::BlendFailed {
            class,
            status: 1001,
            phrase: String::new(),
        };
        assert!(helps(&failed(ErrorKind::TrimLeaks)));
        assert!(helps(&failed(ErrorKind::Unsupported)));
        assert!(!helps(&failed(ErrorKind::Failed)));
        assert!(!helps(&Error::NoRoom));
    }
}
