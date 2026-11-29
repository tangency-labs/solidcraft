//! Following and stopping a long import. A file of hundreds of megabytes takes minutes to read,
//! and whoever waits for it needs to see how far it is and to be able to stop it. This crate
//! has no window or worker of its own to ask, so the caller hands it a [`Watch`]; without one
//! ([`Unwatched`]) nothing is reported and nothing stops.

/// Someone waiting for an import: told how far it is, and able to stop it.
pub trait Watch: Sync {
    /// Whether the import is to stop at its next check.
    fn cancelled(&self) -> bool;
    /// `done` of `total` units of the step the import is on (`stage`).
    fn progress(&self, stage: &'static str, done: usize, total: usize);
}

/// Nobody is waiting: nothing is reported, and nothing stops.
pub struct Unwatched;

impl Watch for Unwatched {
    fn cancelled(&self) -> bool {
        false
    }

    fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
}

/// What an import its watch stopped returns as its error.
pub const CANCELLED: &str = "IFC import cancelled";

/// How many items are done between one report of progress and the next: the watch is told to a
/// window, which needs no more than a few reports a second.
pub(crate) const EVERY: usize = 64;

/// Stop the import if its watch asks.
pub(crate) fn stopped(watch: &dyn Watch) -> Result<(), String> {
    if watch.cancelled() { Err(CANCELLED.to_string()) } else { Ok(()) }
}

/// Stop the import if its watch asks; otherwise tell the watch how far the step is, every
/// [`EVERY`] items and at the last.
pub(crate) fn check(watch: &dyn Watch, stage: &'static str, done: usize, total: usize) -> Result<(), String> {
    stopped(watch)?;
    if done.is_multiple_of(EVERY) || done >= total {
        watch.progress(stage, done, total);
    }
    Ok(())
}
