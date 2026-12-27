//! Watching a long reconstruction: the caller's way to stop it and to see how far it has got (std only).
//!
//! A [`Watch`] holds two callbacks the caller owns: `cancelled`, asked often (no step between two asks is meant to
//! take more than about a tenth of a second on a large mesh), and `progress`, told each stage's count of done out of
//! total. Both may be called from the threads of the pool the work runs in, so both are `Sync`. Once `cancelled`
//! has said yes the work stops at its next ask and returns [`Error::Cancelled`], whatever `cancelled` says after.
//! Progress never goes backwards: stages come in order (painting, fitting, joining, building) and within one the
//! count only rises; a report behind the furthest one is dropped, so reports from several threads arrive in order.
//! The work reads no clock: how often to ask, and when to give up, are the caller's.

use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicBool, Ordering};

/// What the work is doing, in the order it does it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Facets painted into groups, of the mesh's facets.
    Painting,
    /// Groups typed and fitted a surface, of the groups painted.
    Fitting,
    /// The passes joining, refining and checking groups (supergroups among them), of all the passes.
    Joining,
    /// The steps building the solid's faces, edges and vertices, of all the steps.
    Building,
}

/// Why watched work returned no result.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The watch's `cancelled` said yes.
    Cancelled,
    /// The input cannot be reconstructed: what is wrong with it.
    Refused(String),
    /// As [`Error::Refused`], with the point (mm) its words name.
    RefusedAt(String, [f64; 3]),
}

impl Error {
    /// This refusal with the point its words name; a cancel names none.
    #[must_use]
    pub fn at(self, point: [f64; 3]) -> Error {
        match self {
            Error::Cancelled => Error::Cancelled,
            Error::Refused(why) | Error::RefusedAt(why, _) => Error::RefusedAt(why, point),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Cancelled => f.write_str("cancelled"),
            Error::Refused(why) | Error::RefusedAt(why, _) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(why: String) -> Self {
        Error::Refused(why)
    }
}

/// The caller's cancel and progress callbacks (see the module).
pub struct Watch<'a> {
    cancelled: &'a (dyn Fn() -> bool + Sync),
    progress: &'a (dyn Fn(Stage, usize, usize) + Sync),
    /// `cancelled` has said yes.
    stopped: AtomicBool,
    /// The furthest progress reported.
    furthest: Mutex<Option<(Stage, usize)>>,
}

/// Never cancelled, told nothing.
fn never() -> bool {
    false
}

/// Told nothing.
fn untold(_: Stage, _: usize, _: usize) {}

impl<'a> Watch<'a> {
    /// A watch asking `cancelled` whether to stop and telling `progress` (stage, done, total).
    pub fn new(cancelled: &'a (dyn Fn() -> bool + Sync), progress: &'a (dyn Fn(Stage, usize, usize) + Sync)) -> Self {
        Watch { cancelled, progress, stopped: AtomicBool::new(false), furthest: Mutex::new(None) }
    }

    /// A watch that never cancels and is told nothing: the work as if unwatched.
    pub fn none() -> Watch<'static> {
        Watch::new(&never, &untold)
    }

    /// Whether to stop: `cancelled` has said yes, now or before.
    pub fn cancelled(&self) -> bool {
        if self.stopped.load(Ordering::Relaxed) {
            return true;
        }
        let stop = (self.cancelled)();
        if stop {
            self.stopped.store(true, Ordering::Relaxed);
        }
        stop
    }

    /// Err(Cancelled) when to stop.
    pub fn check(&self) -> Result<(), Error> {
        if self.cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }

    /// Tells `progress` that `done` of `total` of `stage` are done, unless a report as far or further was made.
    pub fn progress(&self, stage: Stage, done: usize, total: usize) {
        let mut furthest = self.furthest.lock().unwrap_or_else(PoisonError::into_inner);
        if furthest.is_some_and(|f| f >= (stage, done)) {
            return;
        }
        *furthest = Some((stage, done));
        (self.progress)(stage, done, total);
    }
}
