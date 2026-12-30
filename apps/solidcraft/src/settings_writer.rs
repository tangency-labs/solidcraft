//! The settings file (`app.ron`) written beside the window. A save syncs the file to its disk
//! (`settings_file::save`), so it lasts as long as the disk is busy: on the window thread, every
//! 30 s, a large copy to the same disk held the window until the copy was written.
//!
//! One thread does all the writes, so two never run at once and each leaves one whole save. A save
//! asked for while one is written waits; a later one takes its place, so the last one wins. The
//! same settings again are not written, once a write of them succeeded. Closing waits for the last
//! save, up to [`CLOSING_WAIT`].

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// How long closing waits for the last save. Past it the file keeps the save before, whole.
pub const CLOSING_WAIT: Duration = Duration::from_secs(20);

/// A write that took this long is said in the log.
const SLOW: Duration = Duration::from_secs(3);

type Entries = HashMap<String, String>;
/// Writes a save to the file; whether it is there now.
type Write = Box<dyn Fn(&Path, &Entries) -> bool + Send>;

/// The settings file's writer. Its thread starts with the first save.
pub struct Writer {
    path: PathBuf,
    /// What writes a save, until the thread takes it.
    write: Option<Write>,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// The save to write next.
    next: Option<Entries>,
    /// A save is being written.
    writing: bool,
    /// No save comes after `next`: the thread ends once it is written.
    closing: bool,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Writer {
    pub fn new(path: PathBuf) -> Self {
        Self::with(path, Box::new(crate::settings_file::save))
    }

    /// A writer whose saves are written by `write`.
    fn with(path: PathBuf, write: Write) -> Self {
        Self { path, write: Some(write), shared: Arc::default(), thread: None }
    }

    /// Write `entries` to the file, in place of a save still waiting. Returns at once; where the
    /// system gives no thread, the save is written here.
    pub fn save(&mut self, entries: &Entries) {
        if self.thread.is_none() && !self.start() {
            crate::settings_file::save(&self.path, entries);
            return;
        }
        self.shared.state().next = Some(entries.clone());
        self.shared.changed.notify_all();
    }

    /// Start the thread; whether there is one.
    fn start(&mut self) -> bool {
        let Some(write) = self.write.take() else { return false };
        let (path, shared) = (self.path.clone(), Arc::clone(&self.shared));
        match std::thread::Builder::new().name("settings file".into()).spawn(move || run(&path, &shared, &write)) {
            Ok(thread) => self.thread = Some(thread),
            Err(err) => log::warn!("settings: no thread to write them on ({err}); the window writes them"),
        }
        self.thread.is_some()
    }

    /// Wait for the saves asked for, up to `limit`, then stop. Whether they ended in time (a write
    /// that failed ended too, and said so); when not, the log says so. The file always holds the
    /// last save that succeeded.
    pub fn finish(&mut self, limit: Duration) -> bool {
        let Some(thread) = self.thread.take() else { return true };
        let mut state = self.shared.state();
        state.closing = true;
        self.shared.changed.notify_all();
        let (state, waited) =
            self.shared.changed.wait_timeout_while(state, limit, |s| s.writing || s.next.is_some()).unwrap_or_else(PoisonError::into_inner);
        drop(state);
        if waited.timed_out() {
            log::warn!("settings: the last save was not written after {} s; the file keeps the one before", limit.as_secs());
            return false;
        }
        let _ = thread.join();
        true
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish(CLOSING_WAIT);
    }
}

/// The thread: write the save that waits, until closing and none does.
fn run(path: &Path, shared: &Shared, write: &Write) {
    let mut written: Option<Entries> = None;
    loop {
        let entries = {
            let mut state = shared.changed.wait_while(shared.state(), |s| s.next.is_none() && !s.closing).unwrap_or_else(PoisonError::into_inner);
            let Some(entries) = state.next.take() else { return };
            state.writing = true;
            entries
        };
        // The same settings as the last write need no other, unless the file is gone.
        if written.as_ref() != Some(&entries) || !path.exists() {
            let began = Instant::now();
            // A panic (the crash report has it) is a write that failed: the thread goes on, so the
            // next save is written and closing does not wait for this one.
            let saved = std::panic::catch_unwind(AssertUnwindSafe(|| write(path, &entries))).unwrap_or(false);
            let took = began.elapsed();
            if took >= SLOW {
                log::warn!("settings: writing them took {} ms; their disk is busy or slow", took.as_millis());
            }
            // Only what the file holds counts as written: a save that failed is tried again.
            if saved {
                written = Some(entries);
            }
        }
        shared.state().writing = false;
        shared.changed.notify_all();
    }
}

#[cfg(test)]
#[path = "settings_writer_tests.rs"]
mod tests;
