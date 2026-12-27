//! The rigor of a thread's kernel work ([`Rigor`]): whether the work a design runs proves the
//! bounds of the approximations it builds or decides them by sampling, the design's choice
//! ("Certify geometry"). Neutral to any kernel: the application chooses it ([`follow_designs`],
//! [`for_design`]) and installs it around a design's work ([`with_rigor_told`], through the
//! router, which tells each kernel it reaches); a kernel reads it ([`rigor`]) and words a fast
//! run's refusal by it ([`CertifiedRetry`]). Outside an installed rigor every call is
//! [`Rigor::Certified`].
//!
//! Which rigor a design's work runs with is the application's policy ([`follow_designs`]): until
//! the application asks to follow each design's setting, every design certifies, so tests, the
//! kernel rig and any other caller that never asked keep the proofs, whatever the designs they
//! open say.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::Rigor;

static FOLLOW_DESIGNS: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// This thread follows designs inside [`following_designs`].
    static FOLLOW_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// This thread's rigor ([`with_rigor_told`]).
    static RIGOR: std::cell::Cell<Rigor> = const { std::cell::Cell::new(Rigor::Certified) };
}

/// From now on, each design's work runs with the rigor of the design's own "Certify geometry"
/// setting ([`for_design`]). The application calls it once as it starts (the app, the CLI's
/// commands that evaluate designs, the MCP server); without it every design certifies.
pub fn follow_designs() {
    FOLLOW_DESIGNS.store(true, Ordering::Relaxed);
}

/// [`follow_designs`] for the work `f` runs on this thread alone, for tests of the setting: the
/// tests beside them, on other threads, keep certifying.
#[doc(hidden)]
pub fn following_designs<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            FOLLOW_HERE.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(FOLLOW_HERE.with(|c| c.replace(true)));
    f()
}

/// The rigor of the work of a design whose "Certify geometry" setting is `certify`: its setting
/// once the application follows designs ([`follow_designs`], [`following_designs`]), otherwise
/// always [`Rigor::Certified`].
#[must_use]
pub fn for_design(certify: bool) -> Rigor {
    let follow = FOLLOW_DESIGNS.load(Ordering::Relaxed) || FOLLOW_HERE.with(std::cell::Cell::get);
    if certify || !follow { Rigor::Certified } else { Rigor::Fast }
}

/// Runs `f` with this thread's kernel work at `rigor`, restoring the thread's own afterwards, also
/// when `f` panics. `tell` tells the kernels the rigor as it is set and as it is restored (the
/// router's and a kernel's own `with_rigor`).
pub fn with_rigor_told<R>(rigor: Rigor, tell: impl Fn(Rigor), f: impl FnOnce() -> R) -> R {
    struct Restore<T: Fn(Rigor)>(Rigor, T);
    impl<T: Fn(Rigor)> Drop for Restore<T> {
        fn drop(&mut self) {
            (self.1)(self.0);
            RIGOR.with(|c| c.set(self.0));
        }
    }
    tell(rigor);
    let _restore = Restore(RIGOR.with(|c| c.replace(rigor)), tell);
    f()
}

/// How often [`rigor`] was asked in this process ([`rigor_asked`]).
static ASKED: AtomicU64 = AtomicU64::new(0);

/// This thread's rigor ([`with_rigor_told`]; [`Rigor::Certified`] outside it), counted as asked
/// ([`rigor_asked`]).
#[must_use]
pub fn rigor() -> Rigor {
    ASKED.fetch_add(1, Ordering::Relaxed);
    rigor_to_hand_on()
}

/// [`rigor`] not counted as asked: only for handing it to another thread, or where the work is the
/// same either way.
#[must_use]
pub fn rigor_to_hand_on() -> Rigor {
    RIGOR.with(std::cell::Cell::get)
}

/// How often any thread of this process asked for its [`rigor`]: work during which this did not
/// change took no step on this side of the kernel that depends on it.
#[must_use]
pub fn rigor_asked() -> u64 {
    ASKED.load(Ordering::Relaxed)
}

thread_local! {
    /// A failure of this thread's work is run again certified ([`CertifiedRetry`]).
    static RETRY_FOLLOWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Work inside the [`CertifiedRetry`] scope worded its refusal by its rigor
    /// ([`worded_by_rigor`]).
    static WORDING_LEFT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The result this thread's work made last is refused by its check at either rigor
    /// ([`note_refused_either_way`]).
    static REFUSED_EITHER_WAY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, a failure of this thread's work is run again certified: the evaluation runs a
/// feature that fails with "Certify geometry" off once more with the proofs, and reports that
/// run's result. A refusal of the fast run is never shown, so the work that only words a refusal
/// (a shell's search for a thinner wall that builds) is left to the certified run, whose refusal
/// is the one reported. Dropped, the thread's own setting is back, also on a panic.
#[must_use = "the scope ends when the value is dropped"]
pub struct CertifiedRetry(bool);

impl CertifiedRetry {
    /// A failure of this thread's work from now on is run again certified when `retried`.
    pub fn follows(retried: bool) -> Self {
        WORDING_LEFT.with(|c| c.set(false));
        REFUSED_EITHER_WAY.with(|c| c.set(false));
        Self(RETRY_FOLLOWS.with(|c| c.replace(retried)))
    }

    /// Whether work inside this scope worded its refusal by its rigor (a shell's search for a
    /// thinner wall that builds: left to the certified run, or tried fast where none follows):
    /// the fast run's refusal is then not what the certified run would say, whatever its kind,
    /// so it is neither final nor kept, and the certified run must follow.
    #[must_use]
    pub fn worded_by_rigor(&self) -> bool {
        WORDING_LEFT.with(std::cell::Cell::get)
    }

    /// Whether the check of the result the work inside this scope made last is certain to refuse
    /// it, and that of the certified run's result too ([`note_refused_either_way`]).
    #[must_use]
    pub fn refused_either_way(&self) -> bool {
        REFUSED_EITHER_WAY.with(std::cell::Cell::get)
    }
}

impl Drop for CertifiedRetry {
    fn drop(&mut self) {
        RETRY_FOLLOWS.with(|c| c.set(self.0));
    }
}

/// Whether a refusal of this thread's work now is dropped for a certified run of the same work
/// ([`CertifiedRetry`]): fast work inside it. Certified work is never run again, so its
/// refusals are always worded in full.
#[must_use]
pub fn certified_retry_follows() -> bool {
    rigor() == Rigor::Fast && RETRY_FOLLOWS.with(std::cell::Cell::get)
}

/// Whether this thread is inside a [`CertifiedRetry`] scope whose failures are run again
/// certified, for the work it hands to other threads ([`within_retry`]).
#[must_use]
pub fn retry_follows() -> bool {
    RETRY_FOLLOWS.with(std::cell::Cell::get)
}

/// Runs `f` on this thread inside the [`CertifiedRetry`] scope of the thread that handed it the
/// work (`retried`, its [`retry_follows`]), this thread's own scope back afterwards, also on a
/// panic. Whether `f` worded a refusal by its rigor ([`worded_by_rigor`]) comes back with its
/// result, for the handing thread to note in its own scope.
pub fn within_retry<R>(retried: bool, f: impl FnOnce() -> R) -> (R, bool) {
    struct Restore(bool, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            RETRY_FOLLOWS.with(|c| c.set(self.0));
            WORDING_LEFT.with(|c| c.set(self.1));
        }
    }
    let _restore = Restore(RETRY_FOLLOWS.with(|c| c.replace(retried)), WORDING_LEFT.with(|c| c.replace(false)));
    let r = f();
    (r, WORDING_LEFT.with(std::cell::Cell::get))
}

/// Notes that this thread's fast work worded a refusal by its rigor: it left the wording to the
/// certified run that follows it ([`certified_retry_follows`]), or worded it from fast work
/// where none follows ([`CertifiedRetry::worded_by_rigor`]).
pub fn worded_by_rigor() {
    WORDING_LEFT.with(|c| c.set(true));
}

/// Notes of the result this thread's work just made whether its check, still to come, refuses it
/// for something the work left as its input has it, so that the same work certified ends with the
/// same refusal ([`CertifiedRetry::refused_either_way`]). The last result noted counts.
pub fn note_refused_either_way(on: bool) {
    REFUSED_EITHER_WAY.with(|c| c.set(on));
}

/// What proving a body's unchecked faces gave: the certainty of every face looked at after the
/// proof.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Proved {
    /// Each face looked at (its index in the body's face order) and its certainty after the proof.
    pub faces: Vec<(usize, crate::Certainty)>,
}

impl Proved {
    /// How many faces came out with `certainty`.
    #[must_use]
    pub fn count(&self, certainty: crate::Certainty) -> usize {
        self.faces.iter().filter(|(_, c)| *c == certainty).count()
    }

    /// The faces still unchecked after the proof, in order.
    #[must_use]
    pub fn unchecked(&self) -> Vec<usize> {
        self.faces.iter().filter(|(_, c)| *c == crate::Certainty::Unchecked).map(|(f, _)| *f).collect()
    }
}
