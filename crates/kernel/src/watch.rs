//! Progress and cooperative cancellation for long kernel work (reading a large STEP file) run
//! off the window thread. The caller installs a [`Watch`] around the work with [`watching`];
//! the work reports how far it is and stops at its next check once the watch says so. Work
//! that nobody watches runs as before.

use std::cell::RefCell;
use std::sync::Arc;

/// Someone waiting for long work: told how far it is, and able to stop it.
pub trait Watch: Send + Sync {
    /// Stop at the next check.
    fn cancelled(&self) -> bool;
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

/// Run `f` with `watch` installed (or cleared when `None`), restoring the previous watch on exit.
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

/// Whether this thread's work was asked to stop, by its watch or by its stop token.
pub(crate) fn stopped() -> bool {
    cancelled() || crate::stop_token().is_some_and(|token| token.is_cancelled())
}

/// The error long work returns when its watch cancelled it.
pub(crate) fn cancelled_error(what: &str) -> crate::KernelError {
    crate::KernelError::Failed(format!("{what} cancelled"))
}

/// Counts the units of one stage of long work done on several threads, telling the watch over
/// the thread that made it (if any) each count in order: a watcher never sees the count go back
/// when two threads finish units at once.
pub(crate) struct Counter {
    watch: Option<Arc<dyn Watch>>,
    stage: &'static str,
    total: usize,
    done: std::sync::Mutex<usize>,
}

impl Counter {
    /// A count of `total` units of `stage`, at 0 (told to the watch).
    pub(crate) fn new(stage: &'static str, total: usize) -> Self {
        let watch = current();
        if let Some(w) = &watch {
            w.progress(stage, 0, total);
        }
        Counter { watch, stage, total, done: std::sync::Mutex::new(0) }
    }

    /// One more unit done.
    pub(crate) fn add(&self) {
        let mut done = self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *done = (*done + 1).min(self.total);
        if let Some(w) = &self.watch {
            w.progress(self.stage, *done, self.total);
        }
    }
}
