//! Progress and cooperative cancellation for long kernel work (reading a large STEP file) run
//! off the window thread, in every build: the application installs the watch and any kernel's
//! work checks it. The caller installs a [`Watch`] around the work with [`watching`];
//! the work reports how far it is and stops at its next check once the watch says so. Work
//! that nobody watches runs as before.

use std::cell::RefCell;
use std::sync::Arc;

/// Someone waiting for long work: told how far it is, and able to stop it.
pub trait Watch: Send + Sync {
    /// Stop at the next check.
    fn cancelled(&self) -> bool;
    /// Runs `hook` once when the work is asked to stop, at once if it already was: for a kernel
    /// that stops by a flag of its own and never asks [`cancelled`](Watch::cancelled) while it
    /// works. The watch holds the hook weakly, so it ends with the call that set it. A watch that
    /// keeps the default never runs it, and such a kernel's work then ends with its call.
    fn on_cancel(&self, _hook: &Arc<dyn Fn() + Send + Sync>) {}
    /// Begin an irreversible write, or return false if cancellation was already requested.
    /// A watch shared with the caller must arbitrate this transition against cancellation.
    fn begin_commit(&self) -> bool {
        !self.cancelled()
    }
    /// `done` of `total` units of the current step (`stage`, such as "reading" or "converting").
    fn progress(&self, stage: &'static str, done: usize, total: usize);
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<dyn Watch>>> = const { RefCell::new(None) };
}

/// Run `f` with `watch` seeing the kernel work it does on this thread.
pub fn watching<R>(watch: Arc<dyn Watch>, f: impl FnOnce() -> R) -> R {
    scoped(Some(watch), f)
}

/// Run `f` with `watch` installed (or cleared when `None`), restoring the previous watch on exit: a
/// kernel's worker threads run their share of the work under the watch of the thread that started
/// them ([`current`]).
pub fn scoped<R>(watch: Option<Arc<dyn Watch>>, f: impl FnOnce() -> R) -> R {
    let previous = CURRENT.with(|c| c.replace(watch));
    struct Restore(Option<Option<Arc<dyn Watch>>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                CURRENT.with(|c| *c.borrow_mut() = previous);
            }
        }
    }
    let _restore = Restore(Some(previous));
    f()
}

/// The watch over this thread's work, to hand to the worker threads it starts.
pub fn current() -> Option<Arc<dyn Watch>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Whether the watch over this thread's work asked it to stop.
pub fn cancelled() -> bool {
    CURRENT.with(|c| c.borrow().as_ref().is_some_and(|w| w.cancelled()))
}
