//! Stopping a plan nobody waits for any more (an import the user cancelled).
//!
//! An application plans [`stoppable`] by a question of its own (its Cancel); the mesher's long
//! loops ask it. A loop that is told to stop leaves early with what it has, and the plan ends
//! with [`crate::TessError::Stopped`], never with a part of a plan: once the answer was yes it
//! stays yes for the whole scope, so a plan made from a loop left early is always refused.
//! A plan that is not stopped is the same to the last bit, whoever asks and however often.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The application's question, and whether its answer was yes before.
struct Stop {
    ask: Box<dyn Fn() -> bool + Send + Sync>,
    told: AtomicBool,
}

/// The question over a thread's planning, to hand to the workers it starts.
#[derive(Clone, Default)]
pub(crate) struct Current(Option<Arc<Stop>>);

thread_local! {
    static CURRENT: RefCell<Current> = const { RefCell::new(Current(None)) };
}

/// Runs `f` so that the plans it makes on this thread stop once `ask` answers yes, each with
/// [`crate::TessError::Stopped`]; with what `f` returns, whether `ask` did. `ask` is called often,
/// from any of the mesher's threads: it reads a flag. Within another such scope `f` runs under
/// `ask` alone.
pub fn stoppable<R>(
    ask: impl Fn() -> bool + Send + Sync + 'static,
    f: impl FnOnce() -> R,
) -> (R, bool) {
    let stop = Arc::new(Stop {
        ask: Box::new(ask),
        told: AtomicBool::new(false),
    });
    let made = scoped(Current(Some(Arc::clone(&stop))), f);
    (made, stop.told.load(Ordering::Relaxed))
}

/// The question over this thread's planning.
pub(crate) fn current() -> Current {
    CURRENT.with(|c| c.borrow().clone())
}

/// Runs `f` under `stop`, putting back the one before after it, also on a panic.
pub(crate) fn scoped<R>(stop: Current, f: impl FnOnce() -> R) -> R {
    struct Restore(Current);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = std::mem::take(&mut self.0);
            CURRENT.with(|c| *c.borrow_mut() = previous);
        }
    }
    let _restore = Restore(CURRENT.with(|c| c.replace(stop)));
    f()
}

/// Whether this thread's planning is to stop (`false` when nobody can stop it).
pub(crate) fn asked() -> bool {
    let Some(stop) = current().0 else {
        return false;
    };
    if stop.told.load(Ordering::Relaxed) {
        return true;
    }
    // Under no question of its own, so that one that plans something does not ask itself again.
    let yes = scoped(Current::default(), || (stop.ask)());
    if yes {
        stop.told.store(true, Ordering::Relaxed);
    }
    yes
}

/// [`crate::TessError::Stopped`] when this thread's planning is to stop.
pub(crate) fn check() -> crate::Result<()> {
    if asked() {
        Err(crate::TessError::Stopped)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_stays_a_yes_and_ends_with_the_scope() {
        let flag = Arc::new(AtomicBool::new(false));
        let ask = Arc::clone(&flag);
        let ((), told) = stoppable(
            move || ask.load(Ordering::Relaxed),
            || {
                assert!(!asked());
                flag.store(true, Ordering::Relaxed);
                assert!(asked());
                flag.store(false, Ordering::Relaxed);
                assert_eq!(check(), Err(crate::TessError::Stopped));
            },
        );
        assert!(told && !asked() && check().is_ok());
        assert_eq!(stoppable(|| false, asked), (false, false));
    }

    #[test]
    fn the_workers_of_a_parallel_map_ask_too() {
        let items: Vec<u32> = (0..1000).collect();
        let (stopped, _) = stoppable(
            || true,
            || crate::par::map("test", &items, true, |_| check()),
        );
        assert!(stopped.iter().all(|r| *r == Err(crate::TessError::Stopped)));
        let free = crate::par::map("test", &items, true, |_| check());
        assert!(
            free.iter().all(Result::is_ok),
            "the scope left no worker behind"
        );
    }
}
