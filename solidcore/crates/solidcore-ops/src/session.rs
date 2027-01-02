//! The session: the kernels ops calls run on, each call on a kernel of its own and under a panic
//! guard.
//!
//! - **Kernels:** a call takes an idle kernel, the one used last first, or makes a fresh one when
//!   none is idle, and gives it back when it ends ([`take`], [`give_back`]). The pool's lock is
//!   held only to take or give back a kernel, never during a call, so calls on different bodies
//!   run at once and a long call holds up only the calls on its own bodies: a call waits for a
//!   body another call holds on that body's own lock. A call that holds two bodies at once
//!   locks them in one order ([`Body::lock_pair`]), so calls on the same bodies in other orders
//!   never wait on each other for good. Every call starts from the state a fresh kernel has
//!   ([`start_clean`]: no blend station remembered and no boolean under way; the kernel holds no
//!   position in a random sequence, each sampling call draws from the start of the seed's),
//!   so its result does not depend on the calls before it or on the kernel it is handed. At most
//!   [`most_idle`] kernels wait between calls, however many once ran side by side. A kernel
//!   holds no global state and a body's identities are valid only in the kernel that issued
//!   them, so any kernel takes any body.
//! - **Configuration:** the kernel runs with the opt-in fixes the application names
//!   ([`set_fixes`], by `UpstreamFixes` flag name); which ones is the application's choice, never
//!   ops'. One that names none runs with none, or in a build with the feature `all-fixes` with
//!   every one from its first call on. Everything else about the kernel (its tolerances,
//!   context, caches) is the kernel's default: ops offers no way to change it, so every kernel
//!   the session makes is configured alike ([`fresh`]). Each call takes them as it starts. A thread may name its own
//!   ([`set_thread_fixes`]), so tests with different fixes run side by side without racing
//!   (#2983).
//! - **Panics:** a panic inside a call is caught; the call's kernel, which it may have left
//!   half-updated, is dropped, and the call fails with [`Error::Internal`]. So is the kernel of a
//!   call cancelled part way. A call that only reads a body never leaves it unusable: it reads it
//!   under its own guard ([`read_body`]) or measures a copy ([`measure_body`]). A call that edits
//!   a body and panics puts it back as it came in ([`with_body`]).
//! - **Failures:** an application may install a callback ([`set_failure_hook`]) that is handed a
//!   failed call's name, why it failed and its input bodies as binary `.smb` bytes, written on
//!   the call's kernel (a fresh one after a panic) from bodies no panic left half-edited. The
//!   callback runs with no lock held and under its own panic guard; calling ops from it is
//!   refused ([`Error::Reentered`]), as is calling ops from inside a kernel call. Ops itself
//!   writes nothing and logs nothing.
//! - **The call running now:** [`current_call`] gives the call running on the calling thread,
//!   without a lock, for crash reports: a panic hook runs on the thread that panicked.
#![cfg_attr(
    feature = "profile",
    doc = "- **Profiles** (feature `profile`): [`profiled`] returns the kernel's profile of each \
           ops call made inside it, one per call, each taken from the call's own kernel so that \
           calls on other threads never mix into it. Without the feature none of this exists."
)]

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use solidcore::blend::fillet_section::definition::StationMemo;
use solidcore::kernel::{
    AddedCrossings, CancelToken, ContactReading, ContactReadings, CornerEnds, DifferencedSpans,
    Dip, FarPlanes, GapClosing, Grazes, HookTurns, KeptShort, Kernel, KernelOptions, Meetings,
    NodeEnds, PoleReading, PoleReadings, SplitRim, UpstreamFixes,
};
pub use solidcore::surface::sphere::BallTurn;
use solidcore::topology::brep::p3::{brep_copy, brep_copy_mapped};
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::topology::BrepEdit;
use solidcore::EntityRef;
use solidcore::{Brep, SolidError};

use crate::body::Body;
use crate::error::{is_no_answer, status};
use crate::{Error, ErrorClass, FailureCode, Result};

/// The kernels waiting between calls, the one given back last at the end.
static IDLE: Mutex<Vec<Kernel>> = Mutex::new(Vec::new());
static FIXES: Mutex<Option<UpstreamFixes>> = Mutex::new(None);

/// The memos the application's kernels share ([`SharedMemos`]: the blends recertified, the
/// loop area signs certified, the neighbourhoods a check found clean), so that what one
/// pool's kernel worked out serves every other kernel too (a hit returns what working it out
/// again returns, so sharing them changes no answer, only the work). A check runs on
/// whichever of the session's kernels is free, after the operation that made its body ran
/// on another, so without them a check meets only what its own kernel happened to see.
/// `None` until the application names them ([`set_shared_memos`]): the session's own
/// kernels then each keep their own, as before.
/// Their type, at the seam: the application's wrapper names it through this crate, not
/// through solidcore's internals (`cargo xtask layers`).
pub use solidcore::kernel::SharedMemos;

static SHARED_MEMOS: Mutex<Option<SharedMemos>> = Mutex::new(None);

/// Names the memos this session's kernels share ([`fresh`] gives them to every kernel the
/// pool makes). The application calls it once, beside [`set_fixes`], with the memos its
/// own kernel pool shares.
pub fn set_shared_memos(m: SharedMemos) {
    *SHARED_MEMOS.lock().unwrap_or_else(PoisonError::into_inner) = Some(m);
}

/// A failed call, as the failure callback sees it. More fields come (the call's arguments,
/// `docs/failure-codes-and-reproduction.md` 3.2): read it by its fields, never build it.
#[derive(Debug)]
#[non_exhaustive]
pub struct Failure<'a> {
    /// The call's name.
    pub call: &'a str,
    /// Why it failed: its error, or the refusal its answer carries.
    pub why: &'a str,
    /// What failed, as stable data ([`FailureCode`]): the same code
    /// [`take_failure_code`] gives after the call.
    pub code: FailureCode,
    /// Its input bodies by the names the call gives them, each as a binary `.smb` (or why it
    /// could not be written), as they are after the call: a refused or failed edit has put its
    /// body back as it came in ([`with_body`]).
    pub inputs: Vec<(&'static str, std::result::Result<Vec<u8>, String>)>,
}

/// The failure callback an application installs.
pub type Hook = Arc<dyn Fn(&Failure<'_>) + Send + Sync>;
static HOOK: Mutex<Option<Hook>> = Mutex::new(None);

/// A call's input bodies, by the names its failure report gives them, in the order it takes them.
pub(crate) type Inputs<'a> = &'a [(&'static str, &'a Body)];

/// Why [`set_fixes`] changed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixesRefused {
    /// A flag name `UpstreamFixes` does not have.
    Unknown(String),
    /// Called from inside a kernel call (an application's provenance rule, say), which holds
    /// the kernel the fixes are set on.
    Reentered,
}

impl std::fmt::Display for FixesRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FixesRefused::Unknown(name) => write!(f, "solidcore has no upstream fix named {name}"),
            FixesRefused::Reentered => write!(f, "the fixes were set from inside a kernel call"),
        }
    }
}

impl std::error::Error for FixesRefused {}

/// The fix set `on` names.
fn named<'a>(
    on: impl IntoIterator<Item = &'a str>,
) -> std::result::Result<UpstreamFixes, FixesRefused> {
    if in_call() {
        return Err(FixesRefused::Reentered);
    }
    let mut fixes = UpstreamFixes::default();
    for name in on {
        *fixes
            .flag_mut(name)
            .ok_or_else(|| FixesRefused::Unknown(name.to_owned()))? = true;
    }
    Ok(fixes)
}

/// The kernel runs with exactly the fixes named in `on` (each an `UpstreamFixes` field name;
/// every other flag off) from the next call on. Nothing changes if a name is unknown.
///
/// # Errors
/// [`FixesRefused::Unknown`] naming the first name `UpstreamFixes` does not have;
/// [`FixesRefused::Reentered`] from inside a kernel call.
pub fn set_fixes<'a>(
    on: impl IntoIterator<Item = &'a str>,
) -> std::result::Result<(), FixesRefused> {
    let fixes = named(on)?;
    *FIXES.lock().unwrap_or_else(PoisonError::into_inner) = Some(fixes);
    Ok(())
}

/// [`set_fixes`] for the calling thread alone: its calls run with exactly these fixes whatever
/// other threads name, so tests on parallel threads with different fixes share the session's
/// kernels without racing. A thread that never calls it runs with the process's ([`set_fixes`]).
///
/// Not part of the API: it is public only so that this crate's integration tests, which are
/// separate crates, can name their fixes per test. An application names its fixes once
/// ([`set_fixes`]); a result that depends on the calling thread is not one an application
/// should rely on.
///
/// # Errors
/// As [`set_fixes`].
#[doc(hidden)]
pub fn set_thread_fixes<'a>(
    on: impl IntoIterator<Item = &'a str>,
) -> std::result::Result<(), FixesRefused> {
    let fixes = named(on)?;
    THREAD_FIXES.with(|f| f.set(Some(fixes)));
    Ok(())
}

/// Runs `f` with this thread's calls on exactly the fixes `fixes` ([`set_thread_fixes`] for a
/// scope; `None`: the process's, whatever this thread named), putting back the thread's own
/// setting after it, also when `f` panics: for a thread that work inside a call starts, whose
/// calls run with that call's fixes.
pub(crate) fn with_thread_fixes<R>(fixes: Option<UpstreamFixes>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<UpstreamFixes>);
    impl Drop for Restore {
        fn drop(&mut self) {
            THREAD_FIXES.with(|f| f.set(self.0));
        }
    }
    let _restore = Restore(THREAD_FIXES.with(|f| f.replace(fixes)));
    f()
}

/// Runs `f` with this thread's calls on "Certify geometry" `on` (solidcore's
/// `Kernel::certify_geometry`), restoring the thread's own setting afterwards, also when `f`
/// panics. A thread outside it certifies (every proof, as before the setting): the application
/// names the setting around the work of a design whose setting is off, nothing else does.
pub fn certifying<R>(on: bool, f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            CERTIFY.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(CERTIFY.with(|c| c.replace(on)));
    f()
}

/// The settings this thread's calls run with (their stop, fuel, fixes and "Certify geometry"),
/// for work a heal's caller runs on another thread beside it ([`crate::heal::Join`]): there its
/// calls run [`ThreadSettings::within`] them, as they would have here.
pub(crate) struct ThreadSettings {
    stop: Option<CancelToken>,
    fuel: crate::fuel::Fuel,
    fixes: Option<UpstreamFixes>,
    certify: bool,
}

impl ThreadSettings {
    /// This thread's.
    pub(crate) fn here() -> Self {
        Self {
            stop: crate::cancel::current(),
            fuel: crate::fuel::current(),
            fixes: THREAD_FIXES.with(Cell::get),
            certify: certifies(),
        }
    }

    /// Whether a poll of the stop is counted or observed: work polled on two threads at once
    /// would count its polls in another order, so it stays on one.
    pub(crate) fn counts_polls(&self) -> bool {
        self.stop.as_ref().is_some_and(CancelToken::counts_polls)
    }

    /// `f`, its calls run with these settings, stopped also by `also`.
    pub(crate) fn within_also<R>(&self, also: &CancelToken, f: impl FnOnce() -> R) -> R {
        let stop = match &self.stop {
            Some(stop) => also.either(stop),
            None => also.clone(),
        };
        Self {
            stop: Some(stop),
            fuel: self.fuel,
            fixes: self.fixes,
            certify: self.certify,
        }
        .within(f)
    }

    /// `f`, its calls run with these settings.
    pub(crate) fn within<R>(&self, f: impl FnOnce() -> R) -> R {
        let run = || {
            crate::fuel::within(self.fuel, || {
                certifying(self.certify, || with_thread_fixes(self.fixes, f))
            })
        };
        match &self.stop {
            Some(token) => crate::cancel::within(token, run),
            None => run(),
        }
    }
}

/// Runs `f` with this thread's calls only trying whether a size builds (solidcore's
/// `Kernel::trying_size`), for a search of sizes that throws away what it builds: a chamfer by
/// distance and angle that is proved otherwise is sampled. The caller builds the size it settles
/// on again, outside this.
pub fn trying_sizes<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            TRYING_SIZES.with(|t| t.set(self.0));
        }
    }
    let _restore = Restore(TRYING_SIZES.with(|t| t.replace(true)));
    f()
}

/// Runs `f` with this thread's calls on memos of their own ([`SharedMemos`]), empty at its start and
/// dropped at its end. What the shared memos hold changes no answer, only the work, but it depends on
/// the calls that ran before, so a limit on the polls of `f` would stop it at another place in a
/// session than in a fresh one. Under this the same calls poll the same number of times.
pub fn with_memos_of_its_own<R>(f: impl FnOnce() -> R) -> R {
    with_own_memos(Some(SharedMemos::default()), f)
}

/// The memos of the work this thread runs on memos of its own ([`with_memos_of_its_own`]), for an
/// application's own pool of kernels to share as this session's do; `None` outside such work.
#[must_use]
pub fn memos_of_its_own() -> Option<SharedMemos> {
    OWN_MEMOS.with(|m| m.borrow().clone())
}

/// [`with_memos_of_its_own`] with the memos of the thread that hands this one its work.
pub(crate) fn with_own_memos<R>(memos: Option<SharedMemos>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<SharedMemos>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OWN_MEMOS.with(|m| m.replace(self.0.take()));
        }
    }
    let _restore = Restore(OWN_MEMOS.with(|m| m.replace(memos)));
    f()
}

/// Whether this thread's calls only try sizes ([`trying_sizes`]).
#[must_use]
pub fn tries_sizes() -> bool {
    TRYING_SIZES.with(Cell::get)
}

/// How many chamfers this thread has held station by station so far
/// (`solidcore::blend::fillet_executive::session::open_chains_held_stationwise`): the only ones
/// [`trying_sizes`] builds otherwise. Compared before and after a call, it says whether that call
/// was one.
#[must_use]
pub fn chamfers_held_stationwise() -> u64 {
    solidcore::blend::fillet_executive::session::open_chains_held_stationwise()
}

/// Sets this thread's "Certify geometry" for its calls from now on ([`certifying`] for a scope),
/// giving the setting before, for the caller to put back.
pub fn set_thread_certify(on: bool) -> bool {
    CERTIFY.with(|c| c.replace(on))
}

/// Whether this thread's calls certify their geometry ([`certifying`]; `true` outside it).
#[must_use]
pub fn certifies() -> bool {
    CERTIFY.with(Cell::get)
}

/// Sets whether this thread's calls from now on are a second try of work whose first result the
/// body check refused, giving the setting before, for the caller to put back. The answer without
/// the crossings a curve's solve left out ([`AddedCrossings`], tangency-labs/solidcraft#36862)
/// leaves out thin gaps, and nobody asked for it when the check refused the first result. So a
/// second try takes it only where it is held against the dips, and as strictly as the answer with
/// the crossings ([`settling_contacts_held`]); elsewhere the refusal stands.
pub fn set_thread_second_try(on: bool) -> bool {
    SECOND_TRY.with(|c| c.replace(on))
}

/// Whether this thread's calls are a second try ([`set_thread_second_try`]).
#[must_use]
pub fn second_try() -> bool {
    SECOND_TRY.with(Cell::get)
}

/// Runs `f` as a later try of an operation whose first answer did not stand: the tries that only
/// the first is given do not start again inside it. Those are the one with the points beside a
/// pole off it ([`settling_poles`], tangency-labs/solidcraft#29854) and the one with a vertex left
/// on its loose edge ([`settling_splits`], tangency-labs/solidcraft#36678): inside every later try
/// they made a refusal of a ball's cut six times as long. Puts the thread's own state back after
/// it, also when `f` panics.
pub(crate) fn trying_again<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            TRYING_AGAIN.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(TRYING_AGAIN.with(|c| c.replace(true)));
    f()
}

/// Runs `f` with this thread's booleans as those of two bodies the user combines: one of a ball or
/// a ring that comes out in doubt is done again with the pieces its seams cut the crossing into
/// joined (tangency-labs/solidcraft#39711). A boolean inside another operation, such as a round, is
/// not: it has its own ways on from a refusal, and an empty answer means something to it. Puts the
/// thread's own state back after it, also when `f` panics.
pub fn combining<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            COMBINING.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(COMBINING.with(|c| c.replace(true)));
    f()
}

/// Whether this thread's booleans are of two bodies the user combines ([`combining`]).
pub(crate) fn combines() -> bool {
    COMBINING.with(Cell::get)
}

/// Whether this thread is in a later try of an operation: one of [`trying_again`], or the second
/// of [`settling_grazes`].
pub(crate) fn later_try() -> bool {
    TRYING_AGAIN.with(Cell::get) || grazes().are_shared()
}

/// Runs `f` with this thread's calls reading contacts by `readings` ([`ContactReadings`]), and
/// points near poles and where two branches meet, and parallel planes of far faces, as before,
/// putting back the thread's own after it, also when `f` panics.
fn reading_contacts<R>(readings: ContactReadings, f: impl FnOnce() -> R) -> R {
    let own = CONTACTS.with(|c| c.borrow().clone());
    let readings = readings
        .with_poles(own.poles().clone())
        .with_kept_short(own.kept_short().clone())
        .with_meetings(own.meetings().clone())
        .with_far_planes(own.far_planes());
    with_readings(readings, f)
}

/// Runs `f` with this thread's calls reading points near a surface's poles by `poles`, and
/// contacts as before, putting back the thread's own after it, also when `f` panics.
fn reading_poles<R>(poles: PoleReadings, f: impl FnOnce() -> R) -> R {
    let readings = CONTACTS.with(|c| c.borrow().clone());
    with_readings(readings.with_poles(poles), f)
}

/// Runs `f` with this thread's calls on `readings`, putting back the thread's own after it, also
/// when `f` panics.
fn with_readings<R>(readings: ContactReadings, f: impl FnOnce() -> R) -> R {
    struct Restore(ContactReadings);
    impl Drop for Restore {
        fn drop(&mut self) {
            CONTACTS.with(|c| c.replace(std::mem::take(&mut self.0)));
        }
    }
    let _restore = Restore(CONTACTS.with(|c| c.replace(readings)));
    f()
}

/// `attempt`, an operation whose booleans may fail because an intersection took a narrow strip
/// where two surfaces coincide for a line along which they touch, or the other way round
/// ([`solidcore::kernel::ContactReading`], tangency-labs/solidcraft#36480). Near the tolerance
/// the two cannot always be told apart, so where the first answer does not stand (`stands`) and
/// some contact was in doubt, the operation runs again with every such contact read the other
/// way. A coil's wall that only touches a cylinder is first given the exact helix they meet along
/// ([`ContactReading::Exact`], tangency-labs/solidcraft#36481); where that answer does not stand,
/// the operation runs again as if that had not been given, and what it answers then is settled as
/// above. Where a point between two crossings of an edge and a face joined the nearer of them, it
/// runs again with that point in the place of both ([`ContactReading::Between`],
/// tangency-labs/solidcraft#38419). The first answer that stands is returned, and the first of all
/// (not the exact helix's) where none does, with its failure's words and code for
/// [`take_failure_detail`] and [`take_failure_code`].
/// So too where two walls cross at an angle a hair into each other: only the second attempt
/// reads their patches by a point inside the other wall (tangency-labs/solidcraft#31835), so
/// whatever builds without that stays as it is.
///
/// Where a curve of one body dips through a plane of the other no deeper than about the tolerance,
/// the dip is first taken for a touch, and where no answer above stands the operation runs once
/// more with every such dip cut ([`ContactReadings::taking_thin_dips`],
/// tangency-labs/solidcraft#31834).
///
/// Where a piece of a thin band between two walls was read by its proof and no answer above stands,
/// all of that is done once more with every such piece left to the radial sectors
/// ([`ContactReadings::by_sectors`], tangency-labs/solidcraft#31836), and what it answers then is
/// returned, a refusal too: the answer there was before the pieces were read by their proof.
///
/// Where a curve's solve left a plane's crossing out and it was added ([`AddedCrossings`],
/// tangency-labs/solidcraft#36862), and no answer stands, all of that is done once more without
/// such crossings, and what it answers then is returned, a refusal too: the answer there was before
/// crossings were added, which a caller may act on.
///
/// `stands` is asked of an answer only where a contact or a thin dip was in doubt, a crossing was
/// added or withheld or such a piece was read. It is to be `true` for stopped work, which is then
/// passed on and not tried again.
///
/// In a second try ([`set_thread_second_try`]) nothing is done without them: the first answer is
/// returned.
pub fn settling_contacts<T>(mut attempt: impl FnMut() -> T, stands: impl Fn(&T) -> bool) -> T {
    if second_try() {
        return settled(&AddedCrossings::default(), &mut attempt, &stands).0;
    }
    settling_crossed(attempt, stands, |_, _| None, |_, _| false, false)
}

/// How deep a dip is, in tolerances of the solve it is from, for an answer with the crossings beside
/// it added to be held against it. No crossing is added between two shallower ones.
const HELD: f64 = 100.0;

/// How deep it is for the answer without such crossings, the one there was before they were added:
/// that one leaves out thin gaps, and only a dip far from thin shows that it is wrong.
const HELD_WITHOUT: f64 = 1000.0;

/// How deep it is for the answer without a wall's crossing to be taken before the one with it
/// (tangency-labs/solidcraft#38047, review): a strip this thin or thinner may be left out, and one
/// kept has edges a later offset cannot move.
const HELD_BEFORE: f64 = 30.0;

/// [`settling_contacts`] of an operation whose answers can be held against where the curves a
/// crossing was added to are farthest from the plane they go through ([`AddedCrossings::dips`]).
/// `refuted` gives the refusal of an answer that is wrong at one of those points, and `None` for any
/// other. A piece of a side that dips through a face and then runs flush with it can be taken for
/// flush all along: the answer lost the dip, and was a valid body. Such an answer does not stand, and
/// the one made without the crossings is refused too where it is wrong there: at a dip far from
/// thin, or in a second try ([`set_thread_second_try`]) at any the answer with them is held against.
/// A second try's answer is held against the dips of every curve, whether or not a crossing was added
/// to it, and between each dip and the plane too: the check refused the first answer, and does not see
/// a dip that is lost.
///
/// Where a crossing was added to where a wall and a plane meet ([`AddedCrossings::of_a_wall`]), the
/// answer without comes first: the one with it is taken only where the other does not stand, or is
/// wrong at one of those points.
///
/// Where a crossing was left out because the curve stays close to the plane on both sides of it, or a
/// curve that only touches a plane at places was taken for on it all along
/// ([`AddedCrossings::withheld`], tangency-labs/solidcraft#41551), the answer is held against the dips
/// of that curve, and halfway from there to the plane, for an edge of its own can lie over a dip it
/// lost. Where it does not stand or has lost one, the operation is done again with such crossings
/// added too, then also with such a curve solved for its touches ([`AddedCrossings::with_touches`]).
/// In place of a wrong answer the first of the two is taken that stands and is right at those dips: a
/// shallower one can lie within the tolerance an edge of the result has. In place of a refusal it is
/// taken only where no dip is left in doubt: nothing was left out in it, and `shown` tells that it is
/// right at every dip and halfway from there to the plane. A dip too close to the plane to be placed
/// is in doubt: a part that lost it is off by its volume, and nothing says so.
pub fn settling_contacts_held<T>(
    attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
    refuted: impl Fn(&T, &[[f64; 3]]) -> Option<T>,
    shown: impl Fn(&T, &[[f64; 3]]) -> bool,
) -> T {
    settling_crossed(attempt, stands, refuted, shown, true)
}

/// [`settling_contacts_held`], or where `refuted` tells nothing (`held` false)
/// [`settling_contacts`]: an answer without a wall's crossing is then not taken before the one with
/// it, as nothing shows whether it is wrong.
fn settling_crossed<T>(
    mut attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
    refuted: impl Fn(&T, &[[f64; 3]]) -> Option<T>,
    shown: impl Fn(&T, &[[f64; 3]]) -> bool,
    held: bool,
) -> T {
    let second = second_try();
    let crossings = if second {
        AddedCrossings::noting_every_dip()
    } else {
        AddedCrossings::default()
    };
    let (first, stood) = settled(&crossings, &mut attempt, &stands);
    let withheld = crossings.withheld();
    let answer = settled_crossed(
        first,
        stood,
        &crossings,
        &mut attempt,
        &stands,
        &refuted,
        held,
    );
    if withheld.is_empty() || !held {
        return answer;
    }
    // (its failure's words and code are put back where it stays the answer)
    let (words, code) = (take_failure_detail(), take_failure_code());
    let stood = stands(&answer);
    if stood && refuted(&answer, &deeper_than(HELD, &withheld, true)).is_none() {
        return answer;
    }
    for more in [AddedCrossings::with_thin(), AddedCrossings::with_touches()] {
        let other = settled(&more, &mut attempt, &stands).0;
        let mut dips = more.dips();
        dips.extend_from_slice(&withheld);
        let right = || {
            if stood {
                refuted(&other, &deeper_than(HELD, &dips, second)).is_none()
            } else {
                more.withheld().is_empty() && shown(&other, &deeper_than(0.0, &dips, true))
            }
        };
        if stands(&other) && right() {
            return other;
        }
        let _ = (take_failure_detail(), take_failure_code());
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    let than = if second { HELD } else { HELD_WITHOUT };
    refuted(&answer, &deeper_than(than, &withheld, second)).unwrap_or(answer)
}

/// The points of those of `dips` that are deeper than `than` tolerances: where the curve is, and
/// where `middle` is asked for, halfway from there to the plane too.
fn deeper_than(than: f64, dips: &[Dip], middle: bool) -> Vec<[f64; 3]> {
    let points = |d: &Dip| std::iter::once(d.at).chain(middle.then_some(d.middle));
    let deep = |d: &&Dip| d.tolerances > than;
    dips.iter().filter(deep).flat_map(points).collect()
}

/// `first`, the answer with the crossings `crossings` adds, or where it is wrong at a dip beside one
/// of them the answer without them ([`settling_contacts_held`]). `stood` is whether it stands, where
/// that was asked.
fn settled_crossed<T>(
    first: T,
    stood: Option<bool>,
    crossings: &AddedCrossings,
    attempt: &mut impl FnMut() -> T,
    stands: &impl Fn(&T) -> bool,
    refuted: &impl Fn(&T, &[[f64; 3]]) -> Option<T>,
    held: bool,
) -> T {
    let second = second_try();
    if !crossings.any() && !second {
        return first;
    }
    let dips = crossings.dips();
    let deeper = |than: f64| deeper_than(than, &dips, second);
    let right = stood.unwrap_or_else(|| stands(&first)) && refuted(&first, &deeper(HELD)).is_none();
    if right && !(held && crossings.of_a_wall()) {
        return first;
    }
    if !crossings.any() {
        // (made without them already)
        return refuted(&first, &deeper(HELD)).unwrap_or(first);
    }
    // (its failure's words and code are not the next answer's)
    let _ = (take_failure_detail(), take_failure_code());
    let without = settled(&AddedCrossings::left_out(), attempt, stands).0;
    if right && !(stands(&without) && refuted(&without, &deeper(HELD_BEFORE)).is_none()) {
        let _ = (take_failure_detail(), take_failure_code());
        return first;
    }
    let than = if second { HELD } else { HELD_WITHOUT };
    refuted(&without, &deeper(than)).unwrap_or(without)
}

/// [`settling_contacts`] with the crossings a curve's solve left out taken as `crossings` says: the
/// answer, and whether it stands where that was asked. Where a piece of a thin band was read by its
/// proof and no answer stands, the answer is the one with the pieces left to the radial sectors.
fn settled<T>(
    crossings: &AddedCrossings,
    attempt: &mut impl FnMut() -> T,
    stands: &impl Fn(&T) -> bool,
) -> (T, Option<bool>) {
    let by = |reading| ContactReadings::by(reading).with_crossings(crossings);
    let (first, stood, proved) = settled_by(by, attempt, stands);
    if !proved {
        return (first, stood);
    }
    if stood.unwrap_or_else(|| stands(&first)) {
        return (first, Some(true));
    }
    // (its failure's words and code are not the next answer's)
    let _ = (take_failure_detail(), take_failure_code());
    let (sectors, stood, _) = settled_by(|reading| by(reading).by_sectors(), attempt, stands);
    (sectors, stood)
}

/// [`settled`] with the readings `by` makes, and whether a piece of a thin band was read by its
/// proof with them.
fn settled_by<T>(
    by: impl Fn(ContactReading) -> ContactReadings,
    attempt: &mut impl FnMut() -> T,
    stands: &impl Fn(&T) -> bool,
) -> (T, Option<bool>, bool) {
    let mut readings = by(ContactReading::Exact);
    let mut first = reading_contacts(readings.clone(), &mut *attempt);
    let mut proved = readings.proved_a_band_piece();
    if readings.gave_exact() {
        if stands(&first) {
            return (first, Some(true), proved);
        }
        // (its failure's words and code are not the next answer's)
        let _ = (take_failure_detail(), take_failure_code());
        readings = by(ContactReading::default());
        first = reading_contacts(readings.clone(), &mut *attempt);
        proved |= readings.proved_a_band_piece();
    }
    let thin = readings
        .had_thin_dip()
        .then(|| by(ContactReading::default()).taking_thin_dips());
    let others = readings.others().map(&by).chain(thin).collect();
    let (answer, stood) = settling(first, others, attempt, stands);
    (answer, stood, proved)
}

/// Runs `attempt` with this thread's readings, and once more where its answer does not stand
/// (`stands`) and a short line that leaves an edge was taken as running along it: then with every
/// such line crossing its edge ([`ContactReadings::crossing_short_lines`],
/// tangency-labs/solidcraft#29806). Two boxes whose edges cross just past the tolerance may need
/// it. The second answer is returned only where it stands, and else the first, with its failure's
/// words and code for [`take_failure_detail`] and [`take_failure_code`]. It may be the attempt of
/// [`settling_contacts`]: each reading of the contacts is then tried both ways.
///
/// `stands` is asked only where there was such a line. It is to be `true` for stopped work, which
/// is then passed on and not tried again. In the try of [`telling_sunk_cylinders`] `attempt` runs
/// once, as it is.
pub fn settling_short_lines<T>(attempt: impl FnMut() -> T, stands: impl Fn(&T) -> bool) -> T {
    settling_short_lines_that_join(attempt, stands, |_| true)
}

/// [`settling_short_lines`], where an answer that stands may still show that the short line was
/// read wrong: `joins` is `false` for one that keeps apart two bodies the line would join. Such a
/// first answer is given up only for a second that stands and joins.
pub fn settling_short_lines_that_join<T>(
    mut attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
    joins: impl Fn(&T) -> bool,
) -> T {
    if SUNK_APART.with(Cell::get) {
        return attempt();
    }
    let readings = CONTACTS.with(|c| c.borrow().clone());
    // (an operation before this one may have noted into the same record)
    readings.forget_short_lines();
    let first = reading_contacts(readings.clone(), &mut attempt);
    if !readings.had_short_line() || readings.crosses_short_lines() {
        return first;
    }
    let first_stands = stands(&first);
    if first_stands && joins(&first) {
        return first;
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    let second = reading_contacts(readings.crossing_short_lines(), &mut attempt);
    if stands(&second) && (!first_stands || joins(&second)) {
        return second;
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    first
}

/// Runs `attempt`, and again where its answer does not stand (`stands`) and an intersection drew
/// the end of a curve in a way in doubt at a point where two surfaces touch. The first round
/// ([`settled_node_ends`]) turns such ends as the releases up to 0.72.0 do
/// ([`HookTurns::ByControlPoint`], tangency-labs/solidcraft#40041), so what they build comes out
/// the same. Where it has no answer that stands and the other way to turn an end differs, a
/// second round turns them that way ([`HookTurns::ByCurve`]), and its answer is returned, a
/// refusal too: a caller may act on what it was refused for, as [`HookTurns::ByCurve`] is what
/// every other operation uses. The very first try keeps edges whole through such a point
/// ([`ContactReadings::keeping_edges_whole`], tangency-labs/solidcraft#37302); where that made a
/// difference and the answer does not stand, the rounds begin without it. Which answer a round
/// gives, and what `stands` is to be, are as for [`settling_contacts`].
pub fn settling_node_ends<T>(mut attempt: impl FnMut() -> T, stands: impl Fn(&T) -> bool) -> T {
    let crossings = CONTACTS.with(|c| c.borrow().crossings().clone());
    let whole = ContactReadings::drawing(NodeEnds::Straight)
        .turning(HookTurns::ByControlPoint)
        .with_crossings(&crossings)
        .keeping_edges_whole();
    let first = reading_contacts(whole.clone(), &mut attempt);
    let made = if whole.kept_an_edge_whole() {
        if stands(&first) {
            return first;
        }
        // (its failure's words and code are not the next answer's)
        let _ = (take_failure_detail(), take_failure_code());
        None
    } else {
        // (the first round's own first try, then)
        Some((whole, first))
    };
    let mut round = |turns, made| settled_node_ends(turns, made, &crossings, &mut attempt, &stands);
    let (first, stood, in_doubt) = round(HookTurns::ByControlPoint, made);
    if !in_doubt || stood.unwrap_or_else(|| stands(&first)) {
        return first;
    }
    // (its failure's words and code are not the next answer's)
    let _ = (take_failure_detail(), take_failure_code());
    round(HookTurns::ByCurve, None).0
}

/// One round of [`settling_node_ends`]: `attempt` with the ends of cut curves turned by `turns`,
/// and once more where its answer does not stand and an end drawn straight was turned away from
/// the curve it runs on into there, then with such ends as traced ([`NodeEnds::Paired`],
/// tangency-labs/solidcraft#36869). The answer, whether it stands where that was asked, and
/// whether the other [`HookTurns`] turned an end differently in either. `made` is the first answer
/// where there is one already, with the readings it was made by.
fn settled_node_ends<T>(
    turns: HookTurns,
    made: Option<(ContactReadings, T)>,
    crossings: &AddedCrossings,
    attempt: &mut impl FnMut() -> T,
    stands: &impl Fn(&T) -> bool,
) -> (T, Option<bool>, bool) {
    let by = |ends| {
        ContactReadings::drawing(ends)
            .turning(turns)
            .with_crossings(crossings)
    };
    let paired = by(NodeEnds::Paired);
    let (straight, first) = made.unwrap_or_else(|| {
        let straight = by(NodeEnds::Straight);
        let first = reading_contacts(straight.clone(), &mut *attempt);
        (straight, first)
    });
    let others = straight.turned_a_pair().then(|| paired.clone());
    let (answer, stood) = settling(first, others.into_iter().collect(), attempt, stands);
    let in_doubt = straight.hook_in_doubt() || paired.hook_in_doubt();
    (answer, stood, in_doubt)
}

/// Runs `attempt`, and again where its answer does not stand (`stands`) and the curve of two faces
/// ended on two coincident edges at a clear angle: then with each such end read the other way, as
/// a crossing or as a corner ([`solidcore::kernel::CornerEnds`], tangency-labs/solidcraft#38274).
/// Contacts and node ends are read as the thread reads them. Which answer is returned, and what
/// `stands` is to be, are as for [`settling_contacts`].
pub(crate) fn settling_corners<T>(
    mut attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
) -> T {
    let readings = CONTACTS.with(|c| c.borrow().with_corner_ends(CornerEnds::Measured));
    let first = reading_contacts(readings.clone(), &mut attempt);
    let others = readings
        .other_corner_ends()
        .map(|other| readings.with_corner_ends(other))
        .collect();
    settling(first, others, attempt, stands).0
}

/// `first`, or where it does not stand the first answer of `attempt` by the readings `others`
/// that does ([`settling_contacts`]), and whether it stands where that was asked.
fn settling<T>(
    first: T,
    others: Vec<ContactReadings>,
    mut attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
) -> (T, Option<bool>) {
    if others.is_empty() {
        return (first, None);
    }
    if stands(&first) {
        return (first, Some(true));
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    for other in others {
        let answer = reading_contacts(other, &mut attempt);
        if stands(&answer) {
            return (answer, Some(true));
        }
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    (first, Some(false))
}

/// Whether this thread is in a blend that [`differencing`] runs.
pub(crate) fn is_differencing() -> bool {
    CONTACTS.with(|c| c.borrow().says_differenced())
}

/// Whether this thread is in a blend's second try of that kind: [`differencing`] on other spans than
/// the first try's, the slivers alone.
pub(crate) fn is_differenced_otherwise() -> bool {
    CONTACTS.with(|c| c.borrow().differenced()) != DifferencedSpans::Slivers
}

/// Runs `f` with this thread's blends taking a spline face's derivatives from the differences of
/// its control points on the spans `spans` ([`DifferencedSpans`]): its answer, and whether one of
/// its stations was on a sliver span.
pub(crate) fn differencing<T>(spans: DifferencedSpans, f: impl FnOnce() -> T) -> (T, bool) {
    let own = CONTACTS.with(|c| c.borrow().clone());
    let readings = own.differencing(spans);
    let answer = reading_contacts(readings.clone(), f);
    if readings.met_sliver() {
        // (a blend this one is part of met it too)
        own.note_sliver();
    }
    (answer, readings.met_sliver())
}

/// `attempt`, an operation that reads its bodies or puts them back when it is refused, done once
/// more without the plane's crossings that a curve's solve left out ([`AddedCrossings`],
/// tangency-labs/solidcraft#36862) where it was refused after some were added; what it answers then
/// is returned, as [`settling_contacts`] does. Stopped work is passed on. In a second try
/// ([`set_thread_second_try`]) the refusal stands.
///
/// # Errors
/// Those of `attempt`.
pub fn settling_crossings<T>(mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let own = CONTACTS.with(|c| c.borrow().clone());
    let crossings = own.crossings().watched();
    let first = reading_contacts(own.clone().with_crossings(&crossings), &mut attempt);
    if !crossings.any() {
        return first;
    }
    // (an attempt this one is part of adds them too)
    own.crossings().note();
    if matches!(
        first,
        Ok(_) | Err(Error::Cancelled | Error::OutOfFuel { .. })
    ) || second_try()
    {
        return first;
    }
    // (its failure's words and code are not the next answer's)
    let _ = (take_failure_detail(), take_failure_code());
    let without = own.with_crossings(&AddedCrossings::left_out());
    reading_contacts(without, &mut attempt)
}

/// `attempt`, an operation whose booleans may drop a curve that ends beside a pole of a surface
/// ([`solidcore::kernel::PoleReading`], tangency-labs/solidcraft#29854). Where the first answer
/// does not stand (`stands`) and a drop took a point near a pole as off it, the operation runs
/// again with every such point taken as on the pole, as before that change, and that answer is
/// the operation's, with its failure's words: what built then still builds, and what was refused
/// then is not replaced by an answer that does not stand. That is a later try ([`trying_again`]),
/// and in one every such point is taken as on the pole from the start.
pub fn settling_poles<T>(mut attempt: impl FnMut() -> T, stands: impl Fn(&T) -> bool) -> T {
    let on_pole = || PoleReadings::by(PoleReading::ByDerivatives);
    if TRYING_AGAIN.with(Cell::get) {
        return reading_poles(on_pole(), attempt);
    }
    let poles = PoleReadings::default();
    let first = reading_poles(poles.clone(), &mut attempt);
    // (not inside the second try of [`settling_grazes`]: one second try starts no other)
    if poles.beside() == 0 || grazes().are_shared() || stands(&first) {
        return first;
    }
    drop(first);
    let _ = (take_failure_detail(), take_failure_code());
    trying_again(|| reading_poles(on_pole(), attempt))
}

/// How this thread's booleans read the spheres of their operands ([`settling_latitudes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BallReading {
    /// Every latitude from the distance to the sphere's axis
    /// ([`solidcore::surface::sphere::Sphere::set_latitude_from_axis`]).
    pub(crate) from_axis: bool,
    /// A face may be grown over another up to a pole of its sphere
    /// ([`solidcore::surface::sphere::Sphere::set_poles_in`]).
    pub(crate) poles_in: bool,
}

impl BallReading {
    /// As every other operation reads them.
    pub(crate) const USUAL: Self = Self {
        from_axis: false,
        poles_in: false,
    };
    /// The readings tried after the usual one, in this order.
    const OTHERS: [Self; 3] = [
        Self {
            from_axis: true,
            poles_in: false,
        },
        Self {
            from_axis: false,
            poles_in: true,
        },
        Self {
            from_axis: true,
            poles_in: true,
        },
    ];
}

/// `attempt`, an operation on bodies with spherical faces, which may fail because of how the
/// spheres are read. Where edges of ball parts run on each other, a boolean may build with a
/// point's latitude taken one way ([`solidcore::surface::sphere::Sphere::step_inversion`]) and
/// not with the other (tangency-labs/solidcraft#37283), and where a merged face would reach a
/// pole, only with the pole on it or only without (tangency-labs/solidcraft#35230). Where the
/// first answer does not stand (`stands`), the booleans of the operation run again with every
/// latitude taken from the distance to the sphere's axis, and where that does not stand either,
/// with faces that may reach a pole, with either latitude. The first answer that stands is
/// returned, and without one the first of all, with its failure's words and code for
/// [`take_failure_detail`] and [`take_failure_code`]. All but the first are later tries
/// ([`trying_again`]).
///
/// Where an attempt kept no face short of a pole ([`KeptShort`]), the same with faces that may
/// reach a pole does the same work to the same answer: it is not run (tangency-labs/solidcraft#40550).
///
/// `stands` is to be `true` for stopped work, which is then passed on and not tried again.
pub fn settling_latitudes<T>(mut attempt: impl FnMut() -> T, stands: impl Fn(&T) -> bool) -> T {
    struct Restore(BallReading);
    impl Drop for Restore {
        fn drop(&mut self) {
            BALLS.with(|b| b.set(self.0));
        }
    }
    let own = CONTACTS.with(|c| c.borrow().clone());
    // the attempt's answer, and whether it kept a face short of a pole
    let mut watched = || {
        let kept_short = KeptShort::default();
        let answer = with_readings(
            own.clone().with_kept_short(kept_short.clone()),
            &mut attempt,
        );
        if kept_short.any() {
            // (an attempt this one is part of kept it too)
            own.kept_short().note();
        }
        (answer, kept_short.any())
    };
    let (first, short) = watched();
    if ball_reading() != BallReading::USUAL || stands(&first) {
        return first;
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    // by the latitude, the usual one first: whether the attempt with it kept a face short
    let mut kept = [short, true];
    for reading in BallReading::OTHERS {
        let [usual, from_axis] = &mut kept;
        let kept = if reading.from_axis { from_axis } else { usual };
        if reading.poles_in && !*kept {
            continue;
        }
        let (answer, short) = {
            let _restore = Restore(BALLS.with(|b| b.replace(reading)));
            trying_again(&mut watched)
        };
        *kept = short;
        if stands(&answer) {
            return answer;
        }
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    first
}

/// `attempt`, an operation that makes one shell, with the narrow gaps in its offset faces' loops
/// left open ([`solidcore::kernel::NarrowGaps`], tangency-labs/solidcraft#37182). Where its answer
/// does not stand (`stands`) and the kernel refused a shell at such a gap, it is made once more with
/// them closed. Which answer is returned, and what `stands` is to be, are as for [`settling_by`].
///
/// Without it a refused shell closes them at once, before any other way `attempt` has to make it:
/// a whole offset more for each.
pub fn settling_narrow_gaps<T>(mut attempt: impl FnMut() -> T, stands: impl Fn(&T) -> bool) -> T {
    struct Restore(GapClosing, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            GAPS.with(|g| g.set((self.0, self.1)));
        }
    }
    let mut closing = |how| {
        let (held, met) = GAPS.with(|g| g.replace((how, false)));
        let _restore = Restore(held, met);
        let answer = attempt();
        (answer, GAPS.with(Cell::get).1)
    };
    let (first, met) = closing(GapClosing::Never);
    if !met {
        return first;
    }
    settling_by(first, || closing(GapClosing::First).0, stands)
}

/// When this thread's shells close the narrow gaps in their loops ([`settling_narrow_gaps`]).
pub(crate) fn gap_closing() -> GapClosing {
    GAPS.with(Cell::get).0
}

/// Notes that a shell of this thread was refused with its narrow gaps left open.
pub(crate) fn note_narrow_gaps() {
    GAPS.with(|g| g.set((g.get().0, true)));
}

/// `attempt`, an operation that makes one shell, with the rim of an open dome kept up to the splits
/// past which the dome goes on, closed or open ([`solidcore::kernel::SplitRim`],
/// tangency-labs/solidcraft#46125). First the shell is made without, where one of the tries at it
/// needs none. Where it has such a rim and the answer does not stand (`stands`), the shell is made by
/// the next way the kernel names, at last by the one from before such rims were kept. That answer is
/// the operation's, a refusal too, with its failure's words: what was built then still is, and
/// with the same faces and names where it had its rims. Where no split was in a rim's way, the first
/// answer is that one, and the shell is made once more at most ([`SplitRim::PlacedLast`]).
///
/// `stands` is to be `true` for stopped work, which is then passed on and not tried again. Outside
/// this no shell keeps such a rim.
///
/// Bounds: each round takes a later way.
pub fn settling_split_rims<T>(mut attempt: impl FnMut() -> T, stands: impl Fn(&T) -> bool) -> T {
    struct Restore((SplitRim, Option<SplitRim>));
    impl Drop for Restore {
        fn drop(&mut self) {
            SPLIT_RIMS.with(|r| r.set(self.0));
        }
    }
    let mut by = |way| {
        let _restore = Restore(SPLIT_RIMS.with(|r| r.replace((way, None))));
        let answer = attempt();
        (answer, SPLIT_RIMS.with(Cell::get).1)
    };
    let (mut answer, mut next) = by(SplitRim::Unneeded);
    while let Some(way) = next {
        if stands(&answer) {
            break;
        }
        if way == SplitRim::PlacedLast {
            return settling_by(answer, || by(way).0, stands);
        }
        // (its failure's words and code are not the next answer's)
        let _ = (take_failure_detail(), take_failure_code());
        (answer, next) = by(way);
    }
    answer
}

/// How this thread's shells take such rims ([`settling_split_rims`]).
pub(crate) fn split_rim_way() -> SplitRim {
    SPLIT_RIMS.with(Cell::get).0
}

/// Notes that a shell of this thread has such a rim, and the next way to make it by.
pub(crate) fn note_split_rim(next: SplitRim) {
    SPLIT_RIMS.with(|r| {
        let (way, noted) = r.get();
        r.set((way, noted.max(Some(next))));
    });
}

/// `first`, an operation's answer, or where it does not stand (`stands`) the answer of `second`,
/// the same operation made another way, where that one does. Where neither stands it is `first`,
/// with its failure's words and code for [`take_failure_detail`] and [`take_failure_code`].
///
/// `stands` is to be `true` for stopped work, which is then passed on and not tried again.
pub fn settling_by<T>(first: T, second: impl FnOnce() -> T, stands: impl Fn(&T) -> bool) -> T {
    if stands(&first) {
        return first;
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    let second = second();
    if stands(&second) {
        return second;
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    first
}

/// `first`, the answer of `attempt`, an operation on a body that is one whole ball, or where it
/// does not stand (`stands`) the first answer that does with the ball turned about its centre:
/// `attempt` makes it on the ball so turned ([`crate::boolean::turned_ball`],
/// tangency-labs/solidcraft#32271). A ball's poles and the seam between them are only where its
/// surface's parameters begin and end, no feature of it, yet a boolean whose curves end or run a
/// few hundredths of a micrometre beside them can take the two for one. Turned about its centre
/// the ball is the same body with its poles and seam elsewhere. An operation that stands as the
/// ball lies is never made again, so what built keeps its faces and edges. Where no turn helps it
/// is `first`, with its failure's words and code for [`take_failure_detail`] and
/// [`take_failure_code`]. A try with the ball turned does not start the second tries of
/// [`settling_poles`] and [`settling_splits`] ([`trying_again`]).
///
/// `stands` is to be `true` for stopped work, which is then passed on and not tried again.
pub fn settling_turned_balls<T>(
    first: T,
    mut attempt: impl FnMut(BallTurn) -> T,
    stands: impl Fn(&T) -> bool,
) -> T {
    if stands(&first) {
        return first;
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    for turn in BallTurn::ALL {
        let answer = trying_again(|| attempt(turn));
        if stands(&answer) {
            return answer;
        }
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    first
}

/// `attempt`, an operation whose booleans may be refused at a finer tolerance than the bodies' own.
/// Two parallel planes a hair apart whose faces are far from each other are no thin piece, yet
/// the booleans count them when they choose their tolerance. Most bodies combine there and some
/// only at their own tolerance, so where such planes were met and the first answer does not stand
/// (`stands`), the operation runs once more with them left out
/// ([`solidcore::kernel::FarPlanes`]). The second answer is returned only where it stands, and
/// else the first, with its failure's words and code for [`take_failure_detail`] and
/// [`take_failure_code`].
///
/// `stands` is asked of an answer only where such planes were met. It is to be `true` for
/// stopped work, which is then passed on and not tried again.
pub fn settling_far_planes<T>(mut attempt: impl FnMut() -> T, stands: impl Fn(&T) -> bool) -> T {
    let own = CONTACTS.with(|c| c.borrow().clone());
    if own.far_planes().left_out() {
        return attempt();
    }
    let (first, met) = noting_far_planes(&mut attempt);
    if !met || stands(&first) {
        return first;
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    let leaving_out = own.with_far_planes(&FarPlanes::leaving_out());
    let second = with_readings(leaving_out, &mut attempt);
    if stands(&second) {
        return second;
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    first
}

/// Runs `attempt` with this thread's readings, and whether its booleans met parallel planes of
/// faces far from each other ([`settling_far_planes`]).
pub fn noting_far_planes<T>(attempt: impl FnOnce() -> T) -> (T, bool) {
    let own = CONTACTS.with(|c| c.borrow().clone());
    let watched = if own.far_planes().left_out() {
        FarPlanes::leaving_out()
    } else {
        FarPlanes::default()
    };
    let answer = with_readings(own.clone().with_far_planes(&watched), attempt);
    if watched.any_met() {
        // (an attempt this one is part of met them too)
        own.far_planes().note_met();
    }
    (answer, watched.any_met())
}

/// Runs `f`, a second try at a boolean that was refused, with the booleans of this thread's calls
/// at a finer tolerance where a cylinder lies along a flat face, sunk into it by a hair
/// ([`Kernel::set_sunk_cylinders_apart`], tangency-labs/solidcraft#21194). Such a boolean usually
/// builds without, and leaves the face whole. That result stays the one it gives, because a later
/// shell is refused, or comes apart, at a groove so shallow. For the answer of the two that
/// stands, see [`settling_sunk_cylinders`]; whether a second try can differ at all,
/// [`has_sunk_cylinder`](crate::boolean::has_sunk_cylinder). That is a later try
/// ([`trying_again`]), and [`settling_short_lines`] tries once in it: it starts no other.
pub fn telling_sunk_cylinders<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SUNK_APART.with(|s| s.set(self.0));
        }
    }
    let _restore = Restore(SUNK_APART.with(|s| s.replace(true)));
    trying_again(f)
}

/// `first`, a boolean's answer after every other way it is tried, or where it does not stand
/// (`stands`) that of `second`, the same boolean made once by [`telling_sunk_cylinders`]. Which
/// answer is returned, and what `stands` is to be, are as for [`settling_by`]. In a later try of the
/// operation ([`trying_again`]) `first` is returned.
pub fn settling_sunk_cylinders<T>(
    first: T,
    second: impl FnOnce() -> T,
    stands: impl Fn(&T) -> bool,
) -> T {
    if later_try() {
        return first;
    }
    settling_by(first, || telling_sunk_cylinders(second), stands)
}

/// How this thread's booleans read the spheres of their operands ([`settling_latitudes`]).
pub(crate) fn ball_reading() -> BallReading {
    BALLS.with(Cell::get)
}

/// How this thread's calls hold an edge's two crossings of a face it grazes ([`Grazes`]).
fn grazes() -> Grazes {
    GRAZES.with(|g| g.borrow().clone())
}

/// Runs `f` with this thread's calls holding an edge's two crossings of a face it grazes as
/// `grazes` says ([`Grazes`]), putting back the thread's own after it, also when `f` panics.
pub(crate) fn holding_grazes<R>(grazes: Grazes, f: impl FnOnce() -> R) -> R {
    struct Restore(Grazes);
    impl Drop for Restore {
        fn drop(&mut self) {
            GRAZES.with(|g| g.replace(std::mem::take(&mut self.0)));
        }
    }
    let _restore = Restore(GRAZES.with(|g| g.replace(grazes)));
    f()
}

/// `attempt`, an operation whose booleans may fail because an edge that grazes a face crosses it
/// twice a few thousandths of a millimetre apart ([`Grazes`], tangency-labs/solidcraft#37299).
/// Where two such crossings were kept apart that one vertex could hold, and the first answer does
/// not stand (`stands`) or is `disproved`, the operation runs once more with a vertex for both. The
/// second answer is returned only where it stands and `holds`; else the first is, with its
/// failure's words and code for [`take_failure_detail`] and [`take_failure_code`], or the refusal
/// `disproved` gave of it: an answer proved wrong is never returned.
///
/// `disproved` and `holds` are what the caller knows of an answer without the operation. They
/// differ where nothing can be told: the first answer is then kept, the second is not.
/// `stands` and `disproved` are asked of an answer only where two crossings were kept apart so.
/// `stands` is to be `true` for stopped work, which is then passed on and not tried again.
/// In a later try of the operation ([`trying_again`]) `attempt` runs once, as it is.
pub fn settling_grazes<T>(
    mut attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
    disproved: impl Fn(&T) -> Option<T>,
    holds: impl Fn(&T) -> bool,
) -> T {
    // (nor in a later try of another kind: one second try starts no other)
    if grazes().are_shared() || TRYING_AGAIN.with(Cell::get) {
        return attempt();
    }
    let (mut first, apart) = noting_grazes(&mut attempt);
    if !apart {
        return first;
    }
    if stands(&first) {
        match disproved(&first) {
            Some(refusal) => first = refusal,
            None => return first,
        }
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    let second = holding_grazes(Grazes::shared(), &mut attempt);
    if stands(&second) && holds(&second) {
        return second;
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    first
}

/// What `attempt` gives, and whether a march along a crossing curve turned aside in it at a point
/// where two branches meet ([`Meetings`], tangency-labs/solidcraft#41868): one that is refused may
/// then build with the marches going on over such points ([`stepping_over_meetings`]). Never inside
/// that: one second try starts no other.
pub fn noting_meetings<T>(attempt: impl FnOnce() -> T) -> (T, bool) {
    let own = CONTACTS.with(|c| c.borrow().clone());
    if own.meetings().are_stepped_over() {
        return (attempt(), false);
    }
    let meetings = Meetings::default();
    let made = with_readings(own.clone().with_meetings(meetings.clone()), attempt);
    if meetings.turned_aside() {
        // (an attempt this one is part of turned aside too)
        own.meetings().note_turned_aside();
    }
    (made, meetings.turned_aside())
}

/// `attempt` with the marches along crossing curves going on over points where two branches meet:
/// the second try of an operation refused after one turned aside there ([`noting_meetings`]), and so a
/// later try ([`trying_again`]). Its answer is taken only where the first does not stand
/// ([`settling_by`]), so nothing that builds without it changes.
pub fn stepping_over_meetings<T>(attempt: impl FnOnce() -> T) -> T {
    let own = CONTACTS.with(|c| c.borrow().clone());
    trying_again(|| with_readings(own.with_meetings(Meetings::stepped_over()), attempt))
}

/// What `attempt` gives, and whether an edge's two crossings of a face were kept apart in it that
/// one vertex could hold ([`Grazes`]): its answer may then be wrong however well it checks
/// ([`settling_grazes`]).
pub fn noting_grazes<T>(attempt: impl FnOnce() -> T) -> (T, bool) {
    let grazes = if grazes().are_shared() {
        Grazes::shared()
    } else {
        Grazes::default()
    };
    let made = holding_grazes(grazes.clone(), attempt);
    (made, grazes.kept_apart())
}

/// [`settling_contacts`] for an operation whose booleans may also fail, or come apart, because an
/// edge was split at a vertex exactly the tolerance off it ([`ContactReadings::strict`],
/// tangency-labs/solidcraft#27209). An answer with such a split can stand and still have come
/// apart (`whole` is `false`): the thin wall the split leaves can end as a solid of its own
/// beside the one it belongs to. Where an edge was split so and the answer does not stand or is
/// not whole, all of it is done once more without such splits. That answer is taken where it
/// stands, and is whole if the first stood; the first is kept otherwise, as where the operation
/// parts the body either way, with its failure's words and code for [`take_failure_detail`] and
/// [`take_failure_code`].
///
/// An answer that does not stand is also tried with the vertices beside a seam merged as without it
/// where one was moved off an edge whose tolerance covers the seam, or by more than a tenth of that
/// tolerance ([`ContactReadings::on_loose_edges`]): an edge read from a file can lie 0.04 beside its
/// face, and two bodies' walls can run a hair apart. Then it is tried without the crossings of two
/// faces that run beside an edge both bodies share, where there were some
/// ([`ContactReadings::without_lines_beside`], tangency-labs/solidcraft#41733).
/// Before both, it is tried with the sections of turned spline walls traced where one was taken as
/// the wall's own curve ([`ContactReadings::tracing_turned_walls`], tangency-labs/solidcraft#41915).
/// In a later try of the operation ([`trying_again`]) none of the three is tried again.
///
/// An answer that still does not stand is tried with a flat face and a cylinder's face apart where
/// they were taken as coincident and only stay together along a strip
/// ([`ContactReadings::along_all_over`], tangency-labs/solidcraft#41541): a box's side can stop a
/// hair inside a bore. Not in a later try either.
///
/// Where all that gives no answer that stands, and two points of an intersection were a little
/// farther apart than their tolerances or one farther off a surface than its own, it is done once
/// more with points read by their tolerances ([`ContactReadings::points_by_tolerance`],
/// tangency-labs/solidcraft#42578): two walls can cross 0.00005 mm from their seams. Not in a later
/// try either.
///
/// Where all that gives no answer that stands, and two flat faces touched along a strip thinner than
/// the tolerance, it is done once more with the two as one patch ([`ContactReadings::one_patch`],
/// tangency-labs/solidcraft#40612). That comes last of these, as it leaves out a thin wedge that
/// another of them may keep; tries that callers make around this one come after it. It is not tried in a later try either.
///
/// The last of all, on the same terms, is for such a strip that lacked an edge on one of the two
/// faces: it is given that edge, and the two are one patch ([`ContactReadings::with_strip_edges`],
/// tangency-labs/solidcraft#43110). What any try before builds stays as it is.
///
/// `stands` and `whole` are asked only where a contact was in doubt, an edge was split so, a
/// vertex was moved so, such a crossing was kept, two faces were taken so, a point was so, two faces
/// touched so, a strip lacked an edge or a wall's own curve was taken.
/// Both are to be `true` for stopped work, which is then passed on and not tried again.
pub fn settling_splits<T>(
    attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
    whole: impl Fn(&T) -> bool,
) -> T {
    settling_splits_held(attempt, stands, whole, |_, _| None, |_, _| false)
}

/// [`settling_splits`] of an operation whose answers can also be held against the dips beside its
/// added crossings: `refuted` and `shown` are as for [`settling_contacts_held`], and the refusal the first gives does
/// not stand, so the operation is done again without the splits there too.
pub fn settling_splits_held<T>(
    mut attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
    whole: impl Fn(&T) -> bool,
    refuted: impl Fn(&T, &[[f64; 3]]) -> Option<T>,
    shown: impl Fn(&T, &[[f64; 3]]) -> bool,
) -> T {
    let split = Cell::new(false);
    let left_edge = Cell::new(false);
    let line_beside = Cell::new(false);
    let in_part = Cell::new(false);
    let past = Cell::new(false);
    let strip = Cell::new(false);
    let bare_strip = Cell::new(false);
    let own_curve = Cell::new(false);
    let first = settling_contacts_held(
        || {
            let answer = attempt();
            CONTACTS.with(|c| {
                let readings = c.borrow();
                split.set(split.get() || readings.split_at_tolerance());
                left_edge.set(left_edge.get() || readings.left_a_loose_edge());
                line_beside.set(line_beside.get() || readings.had_line_beside());
                in_part.set(in_part.get() || readings.along_in_part());
                past.set(past.get() || readings.point_past_tolerance());
                strip.set(strip.get() || readings.touched_along_a_strip());
                bare_strip.set(bare_strip.get() || readings.lacked_strip_edges());
                own_curve.set(own_curve.get() || readings.took_a_walls_own_curve());
            });
            answer
        },
        &stands,
        &refuted,
        &shown,
    );
    let doubts = [
        &split,
        &left_edge,
        &line_beside,
        &in_part,
        &past,
        &strip,
        &bare_strip,
        &own_curve,
    ];
    if !doubts.into_iter().any(Cell::get) {
        return first;
    }
    // (asked of the answer given, which is not always the last one made)
    let stood = stands(&first);
    if stood && (!split.get() || whole(&first)) {
        return first;
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    let mut again = |readings: fn(&ContactReadings) -> ContactReadings| {
        let answer = settling_contacts_held(
            || {
                let readings = CONTACTS.with(|c| readings(&c.borrow()));
                reading_contacts(readings, &mut attempt)
            },
            &stands,
            &refuted,
            &shown,
        );
        let stood = stands(&answer);
        (answer, stood)
    };
    if split.get() {
        let (unsplit, stands) = again(ContactReadings::strict);
        if stands && (!stood || whole(&unsplit)) {
            return unsplit;
        }
    }
    // (nor inside the second try of [`settling_grazes`]: one second try starts no other)
    let last = [
        (
            own_curve.get(),
            ContactReadings::tracing_turned_walls as fn(&ContactReadings) -> ContactReadings,
        ),
        (left_edge.get(), ContactReadings::on_loose_edges),
        (line_beside.get(), ContactReadings::without_lines_beside),
    ];
    for (noted, readings) in last {
        if noted && !stood && !TRYING_AGAIN.with(Cell::get) && !grazes().are_shared() {
            let (answer, stands) = again(readings);
            if stands {
                return answer;
            }
        }
    }
    if in_part.get() && !stood && !TRYING_AGAIN.with(Cell::get) {
        let (apart, stands) = again(ContactReadings::along_all_over);
        if stands {
            return apart;
        }
    }
    if past.get() && !stood && !TRYING_AGAIN.with(Cell::get) && !grazes().are_shared() {
        let (by_tolerance, stands) = again(ContactReadings::points_by_tolerance);
        if stands {
            return by_tolerance;
        }
    }
    if strip.get() && !stood && !TRYING_AGAIN.with(Cell::get) && !grazes().are_shared() {
        let (patched, stands) = again(ContactReadings::one_patch);
        if stands {
            return patched;
        }
    }
    if bare_strip.get() && !stood && !TRYING_AGAIN.with(Cell::get) && !grazes().are_shared() {
        let (edged, stands) = again(ContactReadings::with_strip_edges);
        if stands {
            return edged;
        }
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    first
}

/// `attempt`, an operation on bodies read with a cylinder written on a face where the cylinder
/// found in the face's NURBS form differs from it by rounding (tangency-labs/solidcraft#38997):
/// far from the origin, some operations build only on the written cylinder (#29904) and others
/// only on the found one, which every face was read on before. Where a body was read so in the
/// operation ([`note_written_cylinder`]) or had been before (`kept_written`, for the bodies whose
/// form was kept), and the first answer does not stand (`stands`), the operation runs once more
/// with every such face read on the found cylinder ([`cylinders_as_found`]), and the second
/// answer, `stands` asked of it in that reading too, is returned only where it stands; else the
/// first, with its failure's words and code for [`take_failure_detail`] and
/// [`take_failure_code`]. The tries that only a first try is given do not start again in the
/// second ([`trying_again`]).
///
/// `stands` can cost a full check, so it is asked only of an operation with such a body.
/// `stands` is to be `true` for stopped work, which is then passed on and not tried again.
pub fn settling_cylinders<T>(
    mut attempt: impl FnMut() -> T,
    stands: impl Fn(&T) -> bool,
    kept_written: impl FnOnce() -> bool,
) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            CYLINDERS_AS_FOUND.with(|c| c.set(self.0));
        }
    }
    let noted = READ_WRITTEN.with(|c| c.replace(false));
    let first = attempt();
    let read_written = READ_WRITTEN.with(|c| c.replace(noted || c.get()));
    if cylinders_as_found() || !(read_written || kept_written()) || stands(&first) {
        return first;
    }
    let (words, code) = (take_failure_detail(), take_failure_code());
    let (second, second_stands) = {
        let _restore = Restore(CYLINDERS_AS_FOUND.with(|c| c.replace(true)));
        let second = trying_again(&mut attempt);
        let second_stands = stands(&second);
        (second, second_stands)
    };
    if second_stands {
        return second;
    }
    DETAIL.with(|d| d.replace(words));
    CODE.with(|c| c.set(code));
    first
}

/// Says that a body was read on this thread with a face on its written cylinder where the one found
/// in the face's NURBS form differs, for the operation it was read for ([`settling_cylinders`]).
pub fn note_written_cylinder() {
    READ_WRITTEN.with(|c| c.set(true));
}

/// What `attempt` gives, and whether a body was read on a written cylinder in it
/// ([`note_written_cylinder`]): for a first try made before [`settling_cylinders`], which is to be
/// told of it.
pub fn noting_written_cylinders<T>(attempt: impl FnOnce() -> T) -> (T, bool) {
    let noted = READ_WRITTEN.with(|c| c.replace(false));
    let made = attempt();
    let written = READ_WRITTEN.with(|c| c.replace(noted || c.get()));
    (made, written)
}

/// Whether this thread reads a face written as a cylinder on the cylinder found in its NURBS
/// form, as every face was read before #29904 ([`settling_cylinders`]).
pub fn cylinders_as_found() -> bool {
    CYLINDERS_AS_FOUND.with(Cell::get)
}

/// The names of the fixes the kernel runs with now.
#[must_use]
pub fn fixes() -> Vec<&'static str> {
    current_fixes()
        .flags()
        .filter(|(_, on)| *on)
        .map(|(name, _)| name)
        .collect()
}

pub(crate) fn current_fixes() -> UpstreamFixes {
    if let Some(fixes) = THREAD_FIXES.with(Cell::get) {
        return fixes;
    }
    FIXES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .unwrap_or_else(unnamed_fixes)
}

/// The fixes of a process that has named none: every one of them in a build with the feature
/// `all-fixes`, none without it. An application whose choice is all of them turns the feature on,
/// so that its first call runs with them as every later one does: named by a call
/// ([`set_fixes`]) they reach only the calls after it, and the same operation came out
/// differently before and after.
fn unnamed_fixes() -> UpstreamFixes {
    if cfg!(feature = "all-fixes") {
        UpstreamFixes::all()
    } else {
        UpstreamFixes::default()
    }
}

/// Installs the failure callback (`None` removes it). It runs with no lock held; a call to ops
/// from it is refused with [`Error::Reentered`], and a panic in it is caught and dropped.
pub fn set_failure_hook(hook: Option<Hook>) {
    *HOOK.lock().unwrap_or_else(PoisonError::into_inner) = hook;
}

/// What a work counter of the kernel reads ([`counted`]).
#[cfg(test)]
pub(crate) type Counter = fn(&solidcore::kernel::WorkCounters) -> u64;

/// `f`'s value, and how much the kernels' work counter `counter` grew in the ops calls this
/// thread makes inside it (tests: what the kernel did, whichever kernels the calls ran on).
#[cfg(test)]
pub(crate) fn counted<T>(counter: Counter, f: impl FnOnce() -> T) -> (T, u64) {
    let outer = COUNTED.with(|c| c.replace(Some((counter, 0))));
    let value = f();
    let grew = COUNTED.with(|c| c.replace(outer)).map_or(0, |(_, n)| n);
    (value, grew)
}

/// A kernel of the session's configuration: the kernel's default options and the fixes the
/// application named. Every kernel the pool makes is made here, so they are configured alike.
fn fresh() -> Kernel {
    let mut k = Kernel::new(&KernelOptions::default());
    k.fixes = current_fixes();
    if let Some(m) = SHARED_MEMOS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        k.share_memos(m);
    }
    k
}

/// The most kernels kept idle between calls: as many as calls the machine runs at once. More
/// would only be dropped later; fewer leave a fresh kernel to be made for the next calls side by
/// side. One where the machine cannot say (wasm32, where calls run one at a time).
fn most_idle() -> usize {
    static MOST: OnceLock<usize> = OnceLock::new();
    *MOST.get_or_init(|| std::thread::available_parallelism().map_or(1, NonZeroUsize::get))
}

/// `work` on each of `items` (ops calls of its own, on bodies), the answers in the items' order:
/// on up to [`most_idle`] threads, each running its calls as this thread's run (its fixes, its
/// "Certify geometry", its fuel and its stop token). On one item, in the browser build (no
/// threads), while a call profile is being collected ([`profiled`] reads this thread's) or when
/// the system refuses a thread, the items run here in turn. On an error the items not yet
/// started are skipped and the first error in the items' order is returned.
///
/// # Errors
/// The first of `work`'s, in the items' order; [`Error::Internal`] for an item whose work
/// panicked.
pub(crate) fn map_parallel<T, R, F>(items: Vec<T>, work: F) -> Result<Vec<R>>
where
    T: Send,
    R: Send,
    F: Fn(T) -> Result<R> + Sync,
{
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let n = items.len();
    let workers = n.min(most_idle());
    #[cfg(feature = "profile")]
    let force_serial = PROFILES.with(|p| p.borrow().is_some());
    #[cfg(not(feature = "profile"))]
    let force_serial = false;
    let force_serial = force_serial || crate::fuel::is_counting();
    // a panic in `work` is the item's Error::Internal here as on the workers
    let guarded = |item: T| {
        catch_unwind(AssertUnwindSafe(|| work(item))).unwrap_or_else(|p| {
            Err(Error::Internal(format!(
                "map_parallel: {}",
                message(p.as_ref())
            )))
        })
    };
    if cfg!(target_arch = "wasm32") || workers <= 1 || force_serial {
        return items.into_iter().map(guarded).collect();
    }
    let inputs: Vec<Mutex<Option<T>>> = items.into_iter().map(|i| Mutex::new(Some(i))).collect();
    let outputs: Vec<Mutex<Option<Result<R>>>> = (0..n).map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let (fixes, certify) = (current_fixes(), certifies());
    let (contacts, grazes) = (CONTACTS.with(|c| c.borrow().clone()), grazes());
    let (fuel, token) = (crate::fuel::current(), crate::cancel::current());
    let own_memos = memos_of_its_own();
    let run_loop = || loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let idx = next.fetch_add(1, Ordering::AcqRel);
        let Some(slot) = inputs.get(idx) else {
            break;
        };
        let Some(item) = slot.lock().unwrap_or_else(PoisonError::into_inner).take() else {
            continue;
        };
        let res = guarded(item);
        if res.is_err() {
            stop.store(true, Ordering::Release);
        }
        if let Some(out) = outputs.get(idx) {
            *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(res);
        }
    };
    let as_caller = || {
        with_own_memos(own_memos.clone(), || {
            with_thread_fixes(Some(fixes), || {
                certifying(certify, || {
                    let as_here = ContactReadings::default()
                        .with_meetings(contacts.meetings().clone())
                        .with_far_planes(contacts.far_planes());
                    with_readings(as_here, || {
                        reading_contacts(contacts.clone(), || {
                            holding_grazes(grazes.clone(), || {
                                crate::fuel::within(fuel, || match &token {
                                    Some(t) => crate::cancel::within(t, run_loop),
                                    None => run_loop(),
                                });
                            });
                        });
                    });
                });
            });
        });
    };
    std::thread::scope(|scope| {
        for _ in 1..workers {
            // a thread the system refuses leaves its share to the others and this one
            let _ = std::thread::Builder::new().spawn_scoped(scope, as_caller);
        }
        // this thread already runs under its own fixes, fuel and stop token: it takes its share
        // as it is (joining its token again would count each poll of a counted token twice)
        run_loop();
    });
    outputs
        .into_iter()
        .map(|o| {
            o.into_inner()
                .unwrap_or_else(PoisonError::into_inner)
                .unwrap_or(Err(Error::Exception))
        })
        .collect()
}

/// The memos the calls this thread makes share, when the application named none
/// ([`set_shared_memos`]): every kernel a call or its workers run on shares them for the call
/// ([`run_with`], [`run_parallel`]), so what one of this thread's calls worked out serves its
/// next ones, whichever pooled kernel each ran on, and other threads' calls add nothing to them.
/// `None` when the application named memos: those are every kernel's already ([`fresh`]).
fn thread_memos() -> Option<SharedMemos> {
    let named = SHARED_MEMOS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some();
    if named {
        return None;
    }
    Some(THREAD_MEMOS.with(|m| {
        m.borrow_mut()
            .get_or_insert_with(SharedMemos::default)
            .clone()
    }))
}

/// A kernel for a call: the idle one given back last, or a fresh one when none is idle.
fn take() -> Kernel {
    let idle = IDLE.lock().unwrap_or_else(PoisonError::into_inner).pop();
    idle.unwrap_or_else(fresh)
}

/// A call starts from the state a fresh kernel has, whatever kernel it was handed and whatever
/// ran on it before: it holds no position in a random sequence, the stations the blend
/// definitions solved last are forgotten, and no boolean is under way (one that failed part way
/// leaves the context saying so, and solves on a surface go by it). A call's result is then the
/// same after any history and on any kernel of the pool, so calls side by side on several threads
/// give what they give one after another. (The kernel's other caches never change a result, only
/// its speed, and stay.)
fn start_clean(k: &mut Kernel) {
    *k.blend_station_memo.borrow_mut() = StationMemo::default();
    k.context.set_doing_boolean(false);
    k.trying_size = false;
}

/// A call's kernel, fit to use again, back among the idle ones (dropped when [`most_idle`] wait
/// already).
fn give_back(k: Kernel) {
    let surplus = {
        let mut idle = IDLE.lock().unwrap_or_else(PoisonError::into_inner);
        if idle.len() < most_idle() {
            idle.push(k);
            None
        } else {
            Some(k)
        }
    };
    // dropped with no lock held
    drop(surplus);
}

/// Runs `work` over `items` in parallel using up to [`most_idle`] pooled kernels on native
/// targets (or serially on `k` when `items.len() <= 1`, on `wasm32`, on single-core hosts,
/// when collecting a call profile, or when counting exact fuel/cancellation polls), returning
/// results in the exact input order.
///
/// Every worker kernel starts clean ([`start_clean`]) with the same `fixes`, `cancel` token, and
/// `memoize_curve_caches` flag as `k`, and is returned to the idle pool only if it finishes
/// without cancellation or panic. On error, unstarted items are skipped and the first error in
/// deterministic input order is returned once in-flight workers complete.
pub(crate) fn run_parallel<T, R, F>(
    k: &mut Kernel,
    items: Vec<T>,
    work: F,
) -> solidcore::Result<Vec<R>>
where
    T: Send,
    R: Send,
    F: Fn(&mut Kernel, T) -> solidcore::Result<R> + Sync,
{
    #[cfg(target_arch = "wasm32")]
    {
        return items.into_iter().map(|item| work(k, item)).collect();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        struct WorkerDepth;
        impl Drop for WorkerDepth {
            fn drop(&mut self) {
                CURRENT.with(|c| c.set(None));
                IN_CALL.with(|d| d.set(0));
            }
        }

        let n = items.len();
        let workers = n.min(most_idle());
        #[cfg(feature = "profile")]
        let force_serial = PROFILES.with(|p| p.borrow().is_some());
        #[cfg(not(feature = "profile"))]
        let force_serial = false;
        let counting_polls = TANK.with(|t| t.borrow().is_some())
            || k.cancel.as_ref().is_some_and(|c| c.polls().is_some());
        if workers <= 1 || force_serial || counting_polls {
            return items.into_iter().map(|item| work(k, item)).collect();
        }
        let inputs: Vec<Mutex<Option<T>>> = items
            .into_iter()
            .map(|item| Mutex::new(Some(item)))
            .collect();
        let outputs: Vec<Mutex<Option<solidcore::Result<R>>>> =
            (0..n).map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        let fixes = k.fixes;
        let cancel = k.cancel.clone();
        let memoize = k.memoize_curve_caches;
        let certify = k.certify_geometry;
        let trying = k.trying_size;
        let at_vertex = k.trims_meet_at_vertex();
        let sunk_apart = k.sunk_cylinders_apart();
        let contacts = k.contact_readings().clone();
        // the caller's memos, which a pooled kernel may hold another thread's in place of
        let memos = k.shared_memos();
        let on_own_memos = memos_of_its_own().is_some();
        let call = CURRENT.with(Cell::get);
        #[cfg(test)]
        let counter_fn = COUNTED.with(Cell::get).map(|(counter, _)| counter);

        let run_loop = |wk: &mut Kernel| loop {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let idx = next.fetch_add(1, Ordering::AcqRel);
            let Some(slot) = inputs.get(idx) else {
                break;
            };
            let Some(item) = slot.lock().unwrap_or_else(PoisonError::into_inner).take() else {
                continue;
            };
            let res = work(wk, item);
            if res.is_err() {
                stop.store(true, Ordering::Release);
            }
            if let Some(out) = outputs.get(idx) {
                *out.lock().unwrap_or_else(PoisonError::into_inner) = Some(res);
            }
        };

        #[cfg(test)]
        let mut workers_grew = 0_u64;
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(workers - 1);
            for _ in 1..workers {
                let run_loop = &run_loop;
                let stop = &stop;
                let memos = &memos;
                let cancel = cancel.clone();
                let contacts = contacts.clone();
                handles.push(scope.spawn(move || {
                    CURRENT.with(|c| c.set(call));
                    IN_CALL.with(|d| d.set(1));
                    let _depth = WorkerDepth;
                    let mut wk = take();
                    wk.share_memos(memos);
                    start_clean(&mut wk);
                    wk.fixes = fixes;
                    wk.cancel.clone_from(&cancel);
                    wk.memoize_curve_caches = memoize;
                    wk.certify_geometry = certify;
                    wk.trying_size = trying;
                    wk.set_trims_meet_at_vertex(at_vertex);
                    wk.set_sunk_cylinders_apart(sunk_apart);
                    wk.set_contact_readings(contacts);
                    #[cfg(test)]
                    let w_start = counter_fn.map(|counter| counter(&wk.work_counters));
                    run_loop(&mut wk);
                    #[cfg(test)]
                    let w_grew = match (counter_fn, w_start) {
                        (Some(counter), Some(s)) => counter(&wk.work_counters).saturating_sub(s),
                        _ => 0,
                    };
                    let unfit = stop.load(Ordering::Acquire)
                        || wk.cancel.as_ref().is_some_and(CancelToken::is_cancelled);
                    wk.cancel = None;
                    if !unfit && !on_own_memos {
                        give_back(wk);
                    }
                    #[cfg(test)]
                    return w_grew;
                }));
            }
            // The calling thread participates using its own kernel `k`.
            run_loop(k);
            for h in handles {
                match h.join() {
                    Ok(grew) => {
                        #[cfg(test)]
                        {
                            workers_grew = workers_grew.saturating_add(grew);
                        }
                        #[cfg(not(test))]
                        let () = grew;
                    }
                    Err(payload) => resume_unwind(payload),
                }
            }
        });

        #[cfg(test)]
        if workers_grew > 0 {
            COUNTED.with(|c| {
                if let Some((counter, n)) = c.get() {
                    c.set(Some((counter, n.saturating_add(workers_grew))));
                }
            });
        }

        let mut results = Vec::with_capacity(n);
        let mut first_err = None;
        for slot in outputs {
            match slot.lock().unwrap_or_else(PoisonError::into_inner).take() {
                Some(Ok(v)) if first_err.is_none() => results.push(v),
                Some(Err(e)) if first_err.is_none() => first_err = Some(e),
                Some(Ok(_) | Err(_)) | None => {}
            }
        }
        if let Some(e) = first_err {
            return Err(e);
        }
        if results.len() != n {
            return Err(
                if k.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
                    SolidError::cancelled("solidcore_ops::session::run_parallel")
                } else {
                    SolidError::invalid_input(
                        "solidcore_ops::session::run_parallel",
                        "parallel worker stopped without producing a result",
                    )
                },
            );
        }
        Ok(results)
    }
}

/// A call's fuel as [`with_body`] found it: `(spent, limit)` when the tank was empty.
#[derive(Clone, Copy)]
struct Empty(Option<(u64, u64)>);

thread_local! {
    /// The memos this thread's calls share when the application names none ([`thread_memos`]).
    static THREAD_MEMOS: std::cell::RefCell<Option<SharedMemos>> =
        const { std::cell::RefCell::new(None) };
    /// The memos of the work this thread runs on memos of its own ([`with_memos_of_its_own`]).
    static OWN_MEMOS: std::cell::RefCell<Option<SharedMemos>> =
        const { std::cell::RefCell::new(None) };
    /// This thread's own fixes, when it named some ([`set_thread_fixes`]).
    static THREAD_FIXES: Cell<Option<UpstreamFixes>> = const { Cell::new(None) };
    /// Whether this thread's calls only try sizes ([`trying_sizes`]).
    static TRYING_SIZES: Cell<bool> = const { Cell::new(false) };
    /// This thread's "Certify geometry" ([`certifying`]).
    static CERTIFY: Cell<bool> = const { Cell::new(true) };
    /// Whether this thread's calls try work the body check refused again ([`second_try`]).
    static SECOND_TRY: Cell<bool> = const { Cell::new(false) };
    /// Whether this thread is in a later try of an operation ([`trying_again`]).
    static TRYING_AGAIN: Cell<bool> = const { Cell::new(false) };
    /// Whether this thread's booleans are of two bodies the user combines ([`combining`]).
    static COMBINING: Cell<bool> = const { Cell::new(false) };
    /// How this thread's booleans read spheres ([`settling_latitudes`]).
    static BALLS: Cell<BallReading> = const { Cell::new(BallReading::USUAL) };
    /// Whether this thread reads written cylinders as found ([`settling_cylinders`]).
    static CYLINDERS_AS_FOUND: Cell<bool> = const { Cell::new(false) };
    /// Whether this thread read a body on a written cylinder ([`note_written_cylinder`]).
    static READ_WRITTEN: Cell<bool> = const { Cell::new(false) };
    /// When this thread's shells close their narrow gaps, and whether one was refused with them
    /// left open ([`settling_narrow_gaps`]).
    static GAPS: Cell<(GapClosing, bool)> = const { Cell::new((GapClosing::AfterRefusal, false)) };
    /// How this thread's shells take the rim of an open dome where a split ends it, and the next way
    /// to make one that has such a rim ([`settling_split_rims`]).
    static SPLIT_RIMS: Cell<(SplitRim, Option<SplitRim>)> =
        const { Cell::new((SplitRim::InTheWay, None)) };
    /// Whether the booleans of this thread's calls tell a cylinder from the flat face it is sunk
    /// a hair into ([`telling_sunk_cylinders`]).
    static SUNK_APART: Cell<bool> = const { Cell::new(false) };
    /// How this thread's calls read contacts ([`settling_contacts`]).
    static CONTACTS: std::cell::RefCell<ContactReadings> =
        std::cell::RefCell::new(ContactReadings::default());
    /// How this thread's calls hold an edge's two crossings of a face it grazes ([`Grazes`]).
    static GRAZES: std::cell::RefCell<Grazes> = std::cell::RefCell::new(Grazes::default());
    /// How many kernel calls this thread is inside: a panic now is caught ([`run_on`]).
    static IN_CALL: Cell<u32> = const { Cell::new(0) };
    /// Whether this thread is running the failure callback.
    static IN_HOOK: Cell<bool> = const { Cell::new(false) };
    /// Whether the call running on this thread was cancelled, as [`with_body`] decided it when it
    /// kept or put back its body: [`run_with`] then answers the same, so a cancel landing between
    /// the two never leaves an edit in place under a `Cancelled` answer.
    static STOPPED: Cell<Option<bool>> = const { Cell::new(None) };
    /// The fuel tank of the call running on this thread ([`crate::fuel`]), for [`with_body`]
    /// to read whether it ran out when it keeps or puts back its body.
    static TANK: std::cell::RefCell<Option<CancelToken>> = const { std::cell::RefCell::new(None) };
    /// Whether the call running on this thread ran out of fuel, and how far, as [`with_body`]
    /// decided it when it kept or put back its body: [`run_with`] then answers the same.
    static EMPTY: Cell<Option<Empty>> = const { Cell::new(None) };
    /// The kernel's own statement of the last error a call on this thread failed with
    /// ([`take_failure_detail`]).
    static DETAIL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// What the last validity check to refuse a result on this thread found
    /// ([`take_check_findings`]).
    static FINDINGS: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// The call running on this thread ([`current_call`]).
    static CURRENT: Cell<Option<&'static str>> = const { Cell::new(None) };
    /// The code of the last failed call on this thread ([`take_failure_code`]).
    static CODE: Cell<Option<FailureCode>> = const { Cell::new(None) };
    /// The last kernel error the call running on this thread typed into an [`Error`] ([`noted`]):
    /// its kind's code, its operation, its class, and the name of the variant it became.
    static NOTED: Cell<Option<(u16, &'static str, ErrorClass, &'static str)>> = const { Cell::new(None) };
    /// The kernel's own statement of a kernel error the call running on this thread typed into
    /// a bare status ([`keep_words`]), with that error's kind's code and operation.
    static WORDS: std::cell::RefCell<Option<(u16, &'static str, String)>> = const { std::cell::RefCell::new(None) };
}

/// Keeps the kernel's own statement of `e` for the call running on this thread, where the call
/// types `e` itself (into a bare status, [`Error::is_generic_kernel_failure`]) and answers with
/// it as its refusal: such a refusal never reaches the session as the kernel's error, so its
/// words would be lost ([`take_failure_detail`], solidcraft#29646). They become the call's
/// failure detail only if the call refuses with a bare status noted from `e` ([`noted`]): a call
/// that recovers and refuses with something else, or types another kernel error last, leaves
/// none. Outside a call it does nothing.
pub(crate) fn keep_words(e: &SolidError) {
    if in_call() {
        // (a thread being torn down keeps nothing)
        let _ =
            WORDS.try_with(|w| w.replace(Some((e.kind().code(), e.operation(), e.to_string()))));
    }
}

/// The words [`keep_words`] kept, for a call that refused with `failed`: only where `failed` is a
/// bare status and the last kernel error the call noted ([`noted`]) is the one the words are of,
/// typed into that status.
fn kept_words(
    failed: Option<&Error>,
    noted: Note,
    words: Option<(u16, &'static str, String)>,
) -> Option<String> {
    let (Some(e), Some((kind, operation, _, typed)), Some((of_kind, of_operation, words))) =
        (failed, noted, words)
    else {
        return None;
    };
    (e.is_generic_kernel_failure()
        && typed == e.name()
        && kind == of_kind
        && operation == of_operation)
        .then_some(words)
}

/// `r`, the kernel's error `e` as ops types it, noted for the call running on this thread: when
/// the call's answer refuses with an error of `r`'s variant (`r` itself, or `r` with what the
/// call adds to it, a point, an index), its [`FailureCode`] is `e`'s kind, operation and class, not a
/// failure ops decided itself. Every place ops types a kernel error into an [`Error`] passes it
/// here; outside a call it is `r`, untouched. The last note wins: a call that types two kernel
/// errors into one variant, drops one and refuses with the other, reports the later one's code,
/// so a call that tries and gives up something puts its earlier note back ([`note_back`]).
pub(crate) fn noted(e: &SolidError, r: Error) -> Error {
    noted_as(e.kind().code(), e.operation(), e.class(), r)
}

/// What the call running on this thread noted last ([`noted`]), for work that tries something
/// and gives it up to put back ([`note_back`]): a refusal it returns is the one noted before.
pub(crate) type Note = Option<(u16, &'static str, ErrorClass, &'static str)>;

/// The note of the call running on this thread, to put back with [`note_back`].
pub(crate) fn note() -> Note {
    NOTED.try_with(Cell::get).ok().flatten()
}

/// The failure code this thread holds for [`take_failure_code`], kept: an attempt that may
/// fail on calls of its own takes it before, and puts it back with [`code_back`] where it gives
/// up, so the code stays the failure the caller is answered with.
pub(crate) fn code_now() -> Option<FailureCode> {
    CODE.with(Cell::get)
}

/// Puts back a code taken with [`code_now`], forgetting any set since.
pub(crate) fn code_back(c: Option<FailureCode>) {
    CODE.with(|cell| cell.set(c));
}

/// Puts back a note taken with [`note`], forgetting what was noted since.
pub(crate) fn note_back(n: Note) {
    let _ = NOTED.try_with(|c| c.set(n));
}

/// The failure code and the kernel's words the last failed call on this thread left
/// ([`take_failure_code`], [`take_failure_detail`]), for work that tries a call and gives it up
/// to put back ([`failure_back`]): a refusal it returns reports as the one before the try.
pub(crate) type Failed = (Option<FailureCode>, Option<String>);

/// The failure code and words to put back with [`failure_back`], left in place.
pub(crate) fn failed_so_far() -> Failed {
    (
        CODE.try_with(Cell::get).ok().flatten(),
        DETAIL.try_with(|d| d.borrow().clone()).ok().flatten(),
    )
}

/// Puts back what [`failed_so_far`] took, forgetting what failed since.
pub(crate) fn failure_back((code, detail): Failed) {
    let _ = CODE.try_with(|c| c.set(code));
    let _ = DETAIL.try_with(|d| d.replace(detail));
}

/// [`noted`] for a kernel error already taken apart: its kind's code, its operation and its
/// class.
pub(crate) fn noted_as(kind: u16, operation: &'static str, class: ErrorClass, r: Error) -> Error {
    if in_call() {
        // (a thread being torn down notes nothing)
        let _ = NOTED.try_with(|n| n.set(Some((kind, operation, class, r.name()))));
    }
    r
}

#[cfg(test)]
thread_local! {
    /// The work counter this thread counts while it runs inside [`counted`], and how much it
    /// grew so far.
    static COUNTED: Cell<Option<(Counter, u64)>> = const { Cell::new(None) };
}

#[cfg(feature = "profile")]
thread_local! {
    /// The profiles of this thread's calls, while it runs inside [`profiled`]. Per thread:
    /// calls on other threads run at the same time, and each collects only its own calls.
    static PROFILES: std::cell::RefCell<Option<Vec<CallProfile>>> =
        const { std::cell::RefCell::new(None) };
}

/// One ops call's kernel profile (feature `profile`): what the kernel's profiler recorded
/// inside it ([`solidcore::profile`]).
#[cfg(feature = "profile")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallProfile {
    /// The call's name, as [`current_call`] gives it.
    pub call: &'static str,
    /// What the profiler recorded inside it. Its first scope is the call itself, named
    /// `call`, whose counters are the call's totals; the kernel's own scopes nest under it.
    pub profile: solidcore::profile::Profile,
}

/// Runs `f` and returns, beside its value, the kernel profile of each ops call this thread
/// makes inside it, in order (feature `profile`). Each call's profile is taken from its own
/// kernel as the call ends, so calls other threads make meanwhile are in none of them;
/// a call that panics or is cancelled reports what ran before. Nested, the inner `profiled`
/// returns its calls and the outer one gets them too.
#[cfg(feature = "profile")]
pub fn profiled<T>(f: impl FnOnce() -> T) -> (T, Vec<CallProfile>) {
    /// Puts the enclosing `profiled`'s collection back (this one's calls added to it), on a
    /// return or a panic out of `f`.
    struct Restore(Option<Vec<CallProfile>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let outer = self.0.take();
            PROFILES.with(|p| {
                let mut p = p.borrow_mut();
                let inner = p.take();
                *p = outer.map(|mut o| {
                    o.extend(inner.into_iter().flatten());
                    o
                });
            });
        }
    }
    let outer = PROFILES.with(|p| p.borrow_mut().replace(Vec::new()));
    let restore = Restore(outer);
    let value = f();
    let mine = PROFILES.with(|p| p.borrow().clone().unwrap_or_default());
    drop(restore);
    (value, mine)
}

/// Is this thread inside a kernel call, whose panic the session catches? (Crash reports mark
/// such a panic recovered.)
#[must_use]
pub fn in_call() -> bool {
    IN_CALL.with(Cell::get) > 0
}

/// The kernel call running on the calling thread, if any: for crash reports, which a panic hook
/// writes on the thread that panicked. Calls on other threads run at the same time, each its
/// own thread's. Takes no lock; `None` too on a thread being torn down.
#[must_use]
pub fn current_call() -> Option<String> {
    CURRENT
        .try_with(Cell::get)
        .ok()
        .flatten()
        .map(str::to_owned)
}

/// The kernel's own statement of why the last call on this thread failed with a kernel error:
/// the error and the chain of what caused it, in the kernel's words, as it was before the call
/// typed it into an [`Error`] (which keeps the kernel's status or its kind, not its words).
/// For an application's logs and failure reports, beside the typed error it words for its
/// users. Taken: the next call returns `None` until a call on this thread fails again, so an
/// application takes it before a call (to drop an older one) and after the call fails. `None`
/// too for a failure that is no kernel error (a refusal the call itself types, a panic, a
/// cancellation).
#[must_use]
pub fn take_failure_detail() -> Option<String> {
    DETAIL.with(std::cell::RefCell::take)
}

/// The failure lines of the last validity check that refused a result on this thread, for a
/// diagnostic ([`Error::NotSolidBecause`] names only the test). Taken: the next call returns
/// `None` until a check refuses again, so take it before a call to drop an older one. A call may
/// try several constructions, so this can be a refusal the call went on to recover from.
#[must_use]
pub fn take_check_findings() -> Option<String> {
    FINDINGS.with(std::cell::RefCell::take)
}

/// Keeps what a validity check that refused a result found ([`take_check_findings`]).
pub(crate) fn keep_findings(lines: &[String]) {
    // (a thread being torn down keeps nothing)
    let _ = FINDINGS.try_with(|f| f.replace(Some(lines.join("; "))));
}

/// What the last call on this thread that failed failed with, as stable data
/// ([`FailureCode`]): for an application's failure reports, to group them by and to match a
/// replay against, beside the typed error it words for its users. Every failure of a call the
/// session runs gives one, a refusal its answer carries included; a cancellation is no failure
/// and gives none. An argument an operation refuses before it starts a call is no call's
/// failure and leaves none: an application that wants a code for it makes one
/// ([`Error::failure_code`]). Taken, as
/// [`take_failure_detail`] is: the next call returns `None` until a call on this thread fails
/// again, so an application takes it before a call (to drop an older one) and after the call
/// fails.
///
/// The code is the kernel's for a call the kernel failed: its error's kind and operation, the
/// error ops' answer refuses with being that kernel error as ops types it. It is
/// [`FailureCode::OPS`] with the [`Error`]'s variant name for a failure ops decided itself (an
/// argument refused, a result its own checks refuse, a panic caught).
#[must_use]
pub fn take_failure_code() -> Option<FailureCode> {
    CODE.with(Cell::take)
}

/// How a call's value reads: whether it is a refusal, for the calls whose answer can carry one.
pub trait Answer {
    /// The refusal this value carries, if it is one.
    fn refusal(&self) -> Option<Error> {
        None
    }
}

impl<T> Answer for Result<T> {
    fn refusal(&self) -> Option<Error> {
        self.as_ref().err().cloned()
    }
}

/// The values that are no refusal.
macro_rules! plain {
    ($($t:ty),* $(,)?) => { $(impl Answer for $t {})* };
}
plain!(
    (),
    bool,
    f64,
    usize,
    [usize; 3],
    Vec<u8>,
    Vec<usize>,
    Vec<solidcore::query::brep::FaceHit>,
    Vec<solidcore::mass::loop_area::LoopArea>,
    Vec<Vec<[f64; 3]>>,
    Brep,
);

impl<T> Answer for Option<T> {}

/// Runs `f` on a kernel of its own ([`run_on`] with no inputs).
///
/// # Errors
/// As [`run_on`].
pub fn run<T: Answer>(
    call: &'static str,
    f: impl FnOnce(&mut Kernel) -> solidcore::Result<T>,
) -> Result<T> {
    run_on(call, &[], f)
}

/// The answer of work that may decline its input ([`run_declining`]).
struct Declining<T, R> {
    answer: std::result::Result<T, R>,
    kind: &'static str,
}

impl<T, R: std::fmt::Display> Answer for Declining<T, R> {
    fn refusal(&self) -> Option<Error> {
        self.answer.as_ref().err().map(|r| Error::Declined {
            kind: self.kind,
            words: r.to_string(),
        })
    }
}

/// Runs `f`, a caller's own work that may decline its input, as a kernel call of its own
/// ([`run`]): a panic in it comes back as [`Error::Internal`], and a declined answer is this
/// call's failure as the kernel's own refusals are ([`Error::Declined`]: its failure code names
/// `kind`, and a failure callback gets its words), then is given back as it is.
///
/// # Errors
/// As [`run`]; never for a declined answer, which is the inner `Err`.
pub fn run_declining<T, R: std::fmt::Display>(
    call: &'static str,
    kind: &'static str,
    f: impl FnOnce() -> std::result::Result<T, R>,
) -> Result<std::result::Result<T, R>> {
    run(call, |_| Ok(Declining { answer: f(), kind })).map(|d| d.answer)
}

/// The panic's message.
fn message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_default()
}

/// Runs `f` on a kernel of its own ([`take`]), for a call that reads the bodies `inputs`. Should
/// it fail while a failure callback is installed, the callback gets them. `f` must not hold a
/// body of `inputs` locked past its return (they are written for the callback after it).
///
/// # Errors
/// [`Error::Reentered`] from inside a kernel call or the failure callback; the kernel's error
/// as [`status`] types it; [`Error::Internal`] for a panic.
pub fn run_on<T: Answer>(
    call: &'static str,
    inputs: Inputs<'_>,
    f: impl FnOnce(&mut Kernel) -> solidcore::Result<T>,
) -> Result<T> {
    run_with(call, inputs, false, f)
}

/// [`run_on`] for a call that consumes its operands (a boolean, a stitch: the kernel takes the
/// bodies and leaves them empty): while a failure callback is installed, the operands are
/// written before the call, so that a failure reports them as they came in.
///
/// # Errors
/// As [`run_on`].
pub(crate) fn run_taking<T: Answer>(
    call: &'static str,
    inputs: Inputs<'_>,
    f: impl FnOnce(&mut Kernel) -> solidcore::Result<T>,
) -> Result<T> {
    run_with(call, inputs, true, f)
}

#[cold]
#[inline(never)]
fn session_invoked_twice(op: &'static str) -> SolidError {
    SolidError::invalid_input(op, "session closure invoked more than once")
}

#[cold]
#[inline(never)]
fn session_missing_value(call: &'static str) -> Error {
    Error::Internal(format!("{call}: session returned without a value"))
}

fn run_with<T: Answer>(
    call: &'static str,
    inputs: Inputs<'_>,
    before: bool,
    f: impl FnOnce(&mut Kernel) -> solidcore::Result<T>,
) -> Result<T> {
    let mut work = Once {
        f: Some(f),
        answer: None,
    };
    run_work(call, inputs, before, &mut work)?;
    work.answer.ok_or_else(|| session_missing_value(call))
}

fn run_with_erased(
    call: &'static str,
    inputs: Inputs<'_>,
    before: bool,
    f: &mut dyn FnMut(&mut Kernel) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    struct ErasedWork<'a> {
        f: &'a mut dyn FnMut(&mut Kernel) -> solidcore::Result<Option<Error>>,
        discard: &'a mut dyn FnMut(),
        refusal: Option<Error>,
    }
    impl Work for ErasedWork<'_> {
        fn run(&mut self, k: &mut Kernel) -> solidcore::Result<()> {
            self.refusal = (self.f)(k)?;
            Ok(())
        }
        fn refusal(&self) -> Option<Error> {
            self.refusal.clone()
        }
        fn discard(&mut self) {
            self.refusal = None;
            (self.discard)();
        }
    }
    let mut work = ErasedWork {
        f,
        discard,
        refusal: None,
    };
    run_work(call, inputs, before, &mut work)
}

/// A call's own work, as [`run_work`] sees it: without the types of its closure and its answer,
/// so that the session's part of a call is compiled once and not again for every operation.
trait Work {
    /// Runs the work and holds its answer.
    fn run(&mut self, k: &mut Kernel) -> solidcore::Result<()>;
    /// The refusal the held answer carries, if it is one ([`Answer::refusal`]).
    fn refusal(&self) -> Option<Error>;
    /// Drops the held answer.
    fn discard(&mut self);
}

/// The [`Work`] of a closure, which runs once.
struct Once<T, F> {
    f: Option<F>,
    answer: Option<T>,
}

impl<T: Answer, F: FnOnce(&mut Kernel) -> solidcore::Result<T>> Work for Once<T, F> {
    fn run(&mut self, k: &mut Kernel) -> solidcore::Result<()> {
        if let Some(f) = self.f.take() {
            self.answer = Some(f(k)?);
        }
        Ok(())
    }

    fn refusal(&self) -> Option<Error> {
        self.answer.as_ref().and_then(Answer::refusal)
    }

    fn discard(&mut self) {
        self.answer = None;
    }
}

/// [`run_with`] for work of any type. On `Ok`, `work` holds the answer.
fn run_work(
    call: &'static str,
    inputs: Inputs<'_>,
    before: bool,
    work: &mut dyn Work,
) -> Result<()> {
    /// The call ends on this thread, by its return or a panic.
    struct Depth;
    impl Drop for Depth {
        fn drop(&mut self) {
            CURRENT.with(|c| c.set(None));
            IN_CALL.with(|d| d.set(d.get().saturating_sub(1)));
        }
    }
    if in_call() || IN_HOOK.with(Cell::get) {
        return Err(Error::Reentered);
    }
    // Cancelled already: refused before it waits for the kernel.
    let token = crate::cancel::current();
    if token.as_ref().is_some_and(CancelToken::is_cancelled) {
        return Err(Error::Cancelled);
    }
    // A call whose polls are counted runs on a fresh kernel: the memos a pooled kernel holds of
    // its own change no result, only the work, so what they hold, which depends on the calls that
    // ran on it before (other threads' among them), would change the count. The memos kernels
    // share it shares as every call does: the application's, or this thread's.
    let counting_fuel = crate::fuel::is_counting();
    let fuel_limit = crate::fuel::limit(call);
    let counted = counting_fuel
        || fuel_limit.is_some()
        || token.as_ref().is_some_and(|c| c.polls().is_some());
    let mut k = if counted { fresh() } else { take() };
    let own_memos = memos_of_its_own();
    if let Some(memos) = own_memos.clone().or_else(thread_memos) {
        k.share_memos(&memos);
    }
    start_clean(&mut k);
    k.fixes = current_fixes();
    k.certify_geometry = certifies();
    k.trying_size = TRYING_SIZES.with(Cell::get);
    k.set_trims_meet_at_vertex(crate::blend::in_looser_try());
    k.set_contact_readings(CONTACTS.with(|c| c.borrow().clone().with_grazes(&grazes())));
    k.set_sunk_cylinders_apart(SUNK_APART.with(Cell::get));
    // The call's fuel: a tank the kernel's checks spend, joined with the application's token
    // so that either stops it. Counting changes nothing the kernel computes.
    let tank = match fuel_limit {
        Some(limit) => Some(CancelToken::with_fuel(limit)),
        None if counting_fuel => Some(CancelToken::after_polls(u64::MAX)),
        None => None,
    };
    k.cancel = match (&tank, &token) {
        (Some(t), Some(c)) => Some(t.either(c)),
        (Some(t), None) => Some(t.clone()),
        (None, c) => c.clone(),
    };
    TANK.with(|t| t.replace(tank.clone()));
    EMPTY.with(|d| d.set(None));
    CURRENT.with(|c| c.set(Some(call)));
    IN_CALL.with(|d| d.set(d.get() + 1));
    let depth = Depth;
    // the callback as the call starts: the one a failure of this call reports to
    let hook = HOOK.lock().unwrap_or_else(PoisonError::into_inner).clone();
    // the operands as they come in, for a call that consumes them, when someone will read them
    let snapshot = (before && hook.is_some()).then(|| written(&k, inputs));
    STOPPED.with(|d| d.set(None));
    // a kernel error an earlier call typed is not this call's, nor its words
    NOTED.with(|n| n.set(None));
    WORDS.with(|w| w.replace(None));
    // this thread collects profiles: the call's alone (earlier calls on this kernel left
    // records in it, dropped here)
    #[cfg(feature = "profile")]
    let profiling = PROFILES.with(|p| p.borrow().is_some());
    #[cfg(feature = "profile")]
    if profiling {
        let _ = k.take_profile();
    }
    #[cfg(test)]
    let counting = COUNTED
        .with(Cell::get)
        .map(|(counter, _)| counter(&k.work_counters));
    let caught = catch_unwind(AssertUnwindSafe(|| {
        #[cfg(feature = "profile")]
        let _scope = profiling.then(|| k.profiler.scope(call));
        work.run(&mut k)
    }));
    // (its scope closed with the closure, a panic's unwinding included)
    #[cfg(feature = "profile")]
    if profiling {
        let profile = k.take_profile();
        PROFILES.with(|p| {
            if let Some(v) = p.borrow_mut().as_mut() {
                v.push(CallProfile { call, profile });
            }
        });
    }
    #[cfg(test)]
    if let (Some(start), Some((counter, n))) = (counting, COUNTED.with(Cell::get)) {
        let grew = counter(&k.work_counters).saturating_sub(start);
        COUNTED.with(|c| c.set(Some((counter, n.saturating_add(grew)))));
    }
    let stopped = STOPPED
        .with(Cell::take)
        .unwrap_or_else(|| token.as_ref().is_some_and(CancelToken::is_cancelled));
    let empty = EMPTY
        .with(Cell::take)
        .map_or_else(|| tank.as_ref().and_then(CancelToken::out_of_fuel), |e| e.0);
    if counting_fuel {
        if let Some(spent) = tank.as_ref().and_then(CancelToken::polls) {
            crate::fuel::add_spent(spent);
        }
    }
    TANK.with(|t| t.replace(None));
    let noted = NOTED.with(Cell::take);
    let words = WORDS.with(std::cell::RefCell::take);
    let mut kernel_code = None;
    let (r, fit) = match caught {
        // Cancelled during the call: no result, even one the kernel finished first, and a
        // kernel whose caches it may have left half-built is not used again.
        Ok(_) if stopped => (Err(Error::Cancelled), false),
        // Out of fuel: the same, with the fuel it spent. The kernel's check that found the
        // tank empty names where it stopped, when its error came back up.
        Ok(r) if empty.is_some() => {
            let (spent, limit) = empty.unwrap_or_default();
            let operation = match &r {
                Err(e) if e.is_out_of_fuel() => e.operation(),
                _ => "OutOfFuel",
            };
            // it may hold a body the report reads
            work.discard();
            let e = Error::OutOfFuel {
                op: call,
                spent,
                limit,
            };
            DETAIL.with(|d| d.replace(Some(e.to_string())));
            kernel_code = Some(FailureCode {
                call,
                kind: solidcore::error::ErrorKind::OutOfFuel.code(),
                operation,
                class: ErrorClass::Unclassed,
            });
            (Err(e), false)
        }
        Ok(Ok(())) => (Ok(()), true),
        Ok(Err(e)) => {
            DETAIL.with(|d| d.replace(Some(e.to_string())));
            kernel_code = Some(e.failure_code(call));
            (Err(status(e)), true)
        }
        Err(p) => (
            Err(Error::Internal(format!("{call}: {}", message(p.as_ref())))),
            false,
        ),
    };
    // the kernel a panic or a cancel may have left half-updated is dropped: another writes the
    // report and goes back to the pool in its place
    if !fit {
        k = take();
    }
    k.cancel = None;
    // A cancellation is the application's own: no failure to report.
    let failed = match &r {
        Err(Error::Cancelled) => None,
        Ok(()) => work.refusal(),
        Err(e) => Some(e.clone()),
    };
    // a bare status the call typed from a kernel error itself: the kernel's words it kept, as a
    // call that failed with the kernel's error leaves them (solidcraft#29646)
    if kernel_code.is_none() {
        if let Some(words) = kept_words(failed.as_ref(), noted, words) {
            DETAIL.with(|d| d.replace(Some(words)));
        }
    }
    let why = failed.map(|e| {
        // the kernel's error the call failed with, or the one its refusal is as ops typed it
        let code = kernel_code.unwrap_or_else(|| match noted {
            Some((kind, operation, class, typed)) if typed == e.name() => FailureCode {
                call,
                kind,
                operation,
                class,
            },
            _ => e.failure_code(call),
        });
        CODE.with(|c| c.set(Some(code)));
        (e.to_string(), code)
    });
    let report = why.and_then(|(why, code)| {
        let hook = hook?;
        // The kernel the call ran on, or the one that replaced it after a panic; still inside
        // the call, so nothing reenters, and the writer's own panic is caught.
        let inputs = match snapshot {
            Some(taken) => taken,
            None => written(&k, inputs),
        };
        Some((hook, why, code, inputs))
    });
    drop(depth);
    // a kernel on memos of this work's own is no use to the next call
    if own_memos.is_none() {
        give_back(k);
    }
    if let Some((hook, why, code, inputs)) = report {
        IN_HOOK.with(|h| h.set(true));
        // A panicking callback loses nothing of the call's result.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            hook(&Failure {
                call,
                why: &why,
                code,
                inputs,
            });
        }));
        IN_HOOK.with(|h| h.set(false));
    }
    r
}

/// The failed call's inputs as `.smb` bytes, each from a consistent body: one a panic left
/// half-edited is not written, nor one still held (by the call, its caller or another call),
/// which is never waited for.
fn written(
    k: &Kernel,
    inputs: Inputs<'_>,
) -> Vec<(&'static str, std::result::Result<Vec<u8>, String>)> {
    inputs
        .iter()
        .map(|&(what, body)| {
            let bytes = match body.try_read() {
                Err(why) => Err(why.to_owned()),
                Ok(b) => {
                    match catch_unwind(AssertUnwindSafe(|| crate::file::bytes(k, &b, false))) {
                        Ok(r) => r.map_err(|e| status(e).to_string()),
                        Err(p) => Err(format!("writing it panicked: {}", message(p.as_ref()))),
                    }
                }
            };
            (what, bytes)
        })
        .collect()
}

/// A call the kernel answers with a status, any status but success standing for no answer: an
/// operation failure that gave no answer on its input ([`is_no_answer`]) is `None`. Every other
/// error (unported code, invalid input to an adapter, a missing record...) fails the call
/// instead of hiding as a skipped entity. So does a failure whose cause chain
/// ([`SolidError::cause`]) holds a solidcore-side failure ([`SolidError::is_port_failure`]), a
/// cancellation, or a blend certificate that spent its work budget
/// ([`SolidError::is_not_certified`]): a stage that failed because a call was unported, because
/// the caller cancelled or because the work was given up, is no answer of the operation on its
/// input.
///
/// # Errors
/// The kernel's error when it is not an operation failure, or when its cause chain holds a port
/// failure, a cancellation or a certificate past its budget.
pub(crate) fn answer<T>(r: solidcore::Result<T>) -> solidcore::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if is_no_answer(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Runs `f`, which edits `body`, on the kernel. A refused, failed or panicking edit leaves the
/// body exactly as it came in: the kernel's snapshot of it is taken first
/// ([`Brep::with_rollback`]: its naming, key, locked box, every attribute and so its
/// provenance, its notification identities and its geometry), `f` edits the body itself (so a
/// kept result is the edited body, its entities where they were), and the snapshot is put back
/// when `f` fails, answers a refusal ([`Answer::refusal`]) or panics. A
/// panic then goes on to the session with the body put back and released, so the body stays
/// usable; a panic while taking the snapshot leaves the body untouched and usable too.
///
/// # Errors
/// [`Error::Unsupported`] up front, the body untouched, for a body the kernel cannot snapshot
/// (its refusal, [`Brep::with_rollback`]); [`Error::Internal`] for a body an earlier panic left
/// unfinished; those of [`run_on`].
pub fn with_body<T: Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(&mut Kernel, &mut Brep) -> solidcore::Result<T>,
) -> Result<T> {
    with_body_keeping(call, body, true, f)
}

/// [`with_body`] for a question about `body` whose kernel calls take `&mut Brep`: whatever `f`
/// answers, the body is put back as it was and counts as not changed, so a blend refused after
/// the question leaves the count a retry expects ([`crate::body::expecting_unchanged`]). A body
/// another call changed since that count is still answered [`Error::ChangedMeanwhile`].
///
/// # Errors
/// As [`with_body`].
pub(crate) fn ask_body<T: Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(&mut Kernel, &mut Brep) -> solidcore::Result<T>,
) -> Result<T> {
    with_body_keeping(call, body, false, f)
}

/// [`with_body`], or with `keep` not set [`ask_body`].
fn with_body_keeping<T: Answer>(
    call: &'static str,
    body: &Body,
    keep: bool,
    f: impl FnOnce(&mut Kernel, &mut Brep) -> solidcore::Result<T>,
) -> Result<T> {
    let mut f = Some(f);
    let out = Cell::new(None);
    with_body_erased(
        call,
        body,
        keep,
        &mut |k, br| {
            let Some(f) = f.take() else {
                return Err(session_invoked_twice("solidcore_ops::session::with_body"));
            };
            let v = f(k, br)?;
            let refusal = v.refusal();
            out.set(Some(v));
            Ok(refusal)
        },
        &mut || {
            let _ = out.take();
        },
    )?;
    out.into_inner().ok_or_else(|| session_missing_value(call))
}

fn with_body_erased(
    call: &'static str,
    body: &Body,
    keep: bool,
    f: &mut dyn FnMut(&mut Kernel, &mut Brep) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    if body.is_poisoned() {
        return Err(unfinished(call));
    }
    let mut stale = false;
    let mut elsewhere = false;
    let r = run_with_erased(
        call,
        &[("brep", body)],
        false,
        &mut |k| {
            let mut b = body.lock();
            // (not upstream) a retry that must find the body as its failed attempt left it
            // ([`crate::body::expecting_unchanged`]) keeps nothing on a body changed since
            let edits = b.edits();
            stale = crate::body::changed_since_expected(body, edits);
            // the kernel puts the body back on a refusal or a panic; the panic is caught again
            // here only to release the body before it goes on
            let log_before = k.blend_face_log.clone();
            let mut committed = false;
            let r = catch_unwind(AssertUnwindSafe(|| {
                if !keep {
                    // asked of a copy: the body itself keeps its write stamps, by which a blend
                    // told that its input passed its caller's check knows it is that body still
                    return b.with_rollback_untouched(|br| f(k, br), |_| false);
                }
                b.with_rollback(
                    |br| f(k, br),
                    |result| {
                        // (solidcraft#41907) nor is a blend kept that ended on another edge
                        let keeps = kept_erased(result) && !stale;
                        elsewhere = keeps && crate::body::refused_for_its_ends(body, edits);
                        committed = keeps && !elsewhere;
                        committed
                    },
                )
            }));
            if !committed || r.is_err() {
                k.blend_face_log = log_before;
                if keep && !elsewhere {
                    // (solidcraft#41907) a blend given up has no ends; a question gives up none
                    solidcore::blend::fillet_executive::session::forget_ends_elsewhere();
                }
                // put back as it was: as it was counted
                b.reset_edits(edits);
            } else {
                crate::body::expected_change_kept(body);
            }
            drop(b);
            r.unwrap_or_else(|p| resume_unwind(p))
        },
        discard,
    );
    if stale || elsewhere {
        return Err(Error::ChangedMeanwhile);
    }
    r
}

/// [`with_body`] for an edit that proves its input and its result (a [`crate::Contract::Proved`]
/// call): `f` gets, beside the B-rep, the proof and template the body held
/// ([`crate::body::Proof`], for [`crate::body::Expect::of_held`] to take where it stands
/// instead of proving the input again), and a slot for the proof of the B-rep it leaves (its
/// result contract's, [`crate::body::finish_proved`]; or the one it was given, for an edit that
/// leaves the B-rep as it was), which the body keeps when the edit is kept, so the next
/// operation on it is not made to prove it again. Everything else is
/// [`with_body`]'s: the snapshot put back on a refusal, a failure, a cancellation or a panic
/// (and then no proof is kept), a failure reported as any call's is.
///
/// # Errors
/// As [`with_body`].
pub(crate) fn with_body_proof<T: Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(
        &mut Kernel,
        &mut Brep,
        crate::body::Proof,
        &mut crate::body::Proof,
    ) -> solidcore::Result<T>,
) -> Result<T> {
    let mut f = Some(f);
    let out = Cell::new(None);
    with_body_proof_erased(
        call,
        body,
        &mut |k, br, proof, made| {
            let Some(f) = f.take() else {
                return Err(SolidError::invalid_input(
                    "solidcore_ops::session::with_body_proof",
                    "session closure invoked more than once",
                ));
            };
            let v = f(k, br, proof, made)?;
            let refusal = v.refusal();
            out.set(Some(v));
            Ok(refusal)
        },
        &mut || {
            let _ = out.take();
        },
    )?;
    out.into_inner()
        .ok_or_else(|| Error::Internal(format!("{call}: session returned without a value")))
}

#[allow(clippy::type_complexity)]
fn with_body_proof_erased(
    call: &'static str,
    body: &Body,
    f: &mut dyn FnMut(
        &mut Kernel,
        &mut Brep,
        crate::body::Proof,
        &mut crate::body::Proof,
    ) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    if body.is_poisoned() {
        return Err(unfinished(call));
    }
    let mut stale = false;
    let mut elsewhere = false;
    let r = run_with_erased(
        call,
        &[("brep", body)],
        false,
        &mut |k| {
            let mut b = body.lock();
            // (not upstream) as [`with_body`]: a retry keeps nothing on a body changed since its attempt
            let edits = b.edits();
            stale = crate::body::changed_since_expected(body, edits);
            let (brep, proof) = b.take_proof();
            let mut made = crate::body::Proof::default();
            let log_before = k.blend_face_log.clone();
            // (#27064) a ring offset counts itself; an edit not kept made no ring
            let rings_before = k.work_counters.cylinder_rings();
            let mut committed = false;
            let r = catch_unwind(AssertUnwindSafe(|| {
                brep.with_rollback(
                    |br| f(k, br, proof, &mut made),
                    |result| {
                        // (solidcraft#41907) nor is a blend kept that ended on another edge
                        let keeps = kept_erased(result) && !stale;
                        elsewhere = keeps && crate::body::refused_for_its_ends(body, edits);
                        committed = keeps && !elsewhere;
                        committed
                    },
                )
            }));
            if !committed || r.is_err() {
                k.blend_face_log = log_before;
                if !elsewhere {
                    // (solidcraft#41907) a blend given up has no ends
                    solidcore::blend::fillet_executive::session::forget_ends_elsewhere();
                }
                k.work_counters.set_cylinder_rings(rings_before);
                b.reset_edits(edits);
            } else {
                b.keep_proof(made);
                crate::body::expected_change_kept(body);
            }
            drop(b);
            r.unwrap_or_else(|p| resume_unwind(p))
        },
        discard,
    );
    if stale || elsewhere {
        return Err(Error::ChangedMeanwhile);
    }
    r
}

/// [`with_body`] for a ray fire (#24499): `f` gets, beside the B-rep, the slot of the search
/// structure the body keeps for ray fires ([`crate::body::RayCache`]), which this call leaves
/// in place where [`with_body`]'s mutable access drops it. The B-rep is lent copy on write
/// ([`Brep::with_rollback_on_write`]): the snapshot is taken at the solve's first lazy edit,
/// not before every ray, and put back on a refusal, a failure, a cancellation or a panic, so
/// the body is then exactly the one that came in, as [`with_body`] leaves it; a ray that
/// edits nothing copies nothing. Everything else is [`with_body`]'s: the proof and the
/// template dropped, a failure reported as any call's is.
///
/// A point asked on a face ([`Body::point_on_face`], [`Body::point_within_face_outline`]) goes
/// this way too, without using the slot: its lazy edits are the ones a ray's solve makes, which
/// the kept structure is checked against before it is used again.
///
/// # Errors
/// As [`with_body`].
pub(crate) fn with_body_rays<T: Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(
        &mut Kernel,
        BrepEdit<'_>,
        &mut Option<crate::body::RayCache>,
    ) -> solidcore::Result<T>,
) -> Result<T> {
    let mut f = Some(f);
    let out = Cell::new(None);
    with_body_rays_erased(
        call,
        body,
        &mut |k, br, rays| {
            let Some(f) = f.take() else {
                return Err(SolidError::invalid_input(
                    "solidcore_ops::session::with_body_rays",
                    "session closure invoked more than once",
                ));
            };
            let v = f(k, br, rays)?;
            let refusal = v.refusal();
            out.set(Some(v));
            Ok(refusal)
        },
        &mut || {
            let _ = out.take();
        },
    )?;
    out.into_inner()
        .ok_or_else(|| Error::Internal(format!("{call}: session returned without a value")))
}

#[allow(clippy::type_complexity)]
fn with_body_rays_erased(
    call: &'static str,
    body: &Body,
    f: &mut dyn FnMut(
        &mut Kernel,
        BrepEdit<'_>,
        &mut Option<crate::body::RayCache>,
    ) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    if body.is_poisoned() {
        return Err(unfinished(call));
    }
    run_with_erased(
        call,
        &[("brep", body)],
        false,
        &mut |k| {
            let mut b = body.lock();
            let (brep, rays) = b.for_rays();
            let log_before = k.blend_face_log.clone();
            let mut committed = false;
            let r = catch_unwind(AssertUnwindSafe(|| {
                brep.with_rollback_on_write(
                    |br| f(k, br, rays),
                    |result| {
                        committed = kept_erased(result);
                        committed
                    },
                )
            }));
            if !committed || r.is_err() {
                k.blend_face_log = log_before;
            }
            drop(b);
            r.unwrap_or_else(|p| resume_unwind(p))
        },
        discard,
    )
}

/// Whether [`with_body`] keeps the edit that answered `r`: an answer that is no refusal, of a
/// call not cancelled part way and not out of fuel (such a call returns no result
/// ([`run_with`]): its edit goes too).
fn kept_erased(r: &solidcore::Result<Option<Error>>) -> bool {
    let finished = finished();
    r.as_ref().is_ok_and(Option::is_none) && finished
}

/// Whether the running call is neither cancelled nor out of fuel, noted for its end ([`run_work`]).
fn finished() -> bool {
    let stopped = crate::cancel::is_cancelled();
    STOPPED.with(|d| d.set(Some(stopped)));
    // out of fuel part way: no result either, so the edit goes
    let empty = TANK.with(|t| t.borrow().as_ref().and_then(CancelToken::out_of_fuel));
    EMPTY.with(|d| d.set(Some(Empty(empty))));
    !stopped && empty.is_none()
}

/// Runs a measure with a read-only form on the kernel, under one lock of `body`: `read`
/// through the body's shared door, which leaves the body and its proof as they are; where it
/// answers `None` (it found, before doing any work, that the body lacks what the read needs),
/// `edit` as [`with_body`] runs it, under the same lock: the body's snapshot taken first and
/// put back on a refusal, a failure or a panic. A panic leaves the body as it was and usable,
/// released before the panic goes on.
///
/// # Errors
/// As [`with_body`].
pub(crate) fn read_else_edit<T: Answer>(
    call: &'static str,
    body: &Body,
    read: impl FnOnce(&mut Kernel, &Brep) -> solidcore::Result<Option<T>>,
    edit: impl FnOnce(&mut Kernel, &mut Brep) -> solidcore::Result<T>,
) -> Result<T> {
    let mut read = Some(read);
    let mut edit = Some(edit);
    let read_out = Cell::new(None);
    let edit_out = Cell::new(None);
    read_else_edit_erased(
        call,
        body,
        &mut |k, br| {
            let Some(read) = read.take() else {
                return Err(SolidError::invalid_input(
                    "solidcore_ops::session::read_else_edit",
                    "read closure invoked more than once",
                ));
            };
            match read(k, br)? {
                Some(v) => {
                    let refusal = v.refusal();
                    read_out.set(Some(v));
                    Ok(Some(refusal))
                }
                None => Ok(None),
            }
        },
        &mut |k, br| {
            let Some(edit) = edit.take() else {
                return Err(SolidError::invalid_input(
                    "solidcore_ops::session::read_else_edit",
                    "edit closure invoked more than once",
                ));
            };
            let v = edit(k, br)?;
            let refusal = v.refusal();
            edit_out.set(Some(v));
            Ok(refusal)
        },
        &mut || {
            let _ = read_out.take();
            let _ = edit_out.take();
        },
    )?;
    read_out
        .into_inner()
        .or_else(|| edit_out.into_inner())
        .ok_or_else(|| Error::Internal(format!("{call}: session returned without a value")))
}

#[allow(clippy::type_complexity)]
fn read_else_edit_erased(
    call: &'static str,
    body: &Body,
    read: &mut dyn FnMut(&mut Kernel, &Brep) -> solidcore::Result<Option<Option<Error>>>,
    edit: &mut dyn FnMut(&mut Kernel, &mut Brep) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    if body.is_poisoned() {
        return Err(unfinished(call));
    }
    run_with_erased(
        call,
        &[("brep", body)],
        false,
        &mut |k| {
            let mut b = body.lock();
            let r = catch_unwind(AssertUnwindSafe(|| match read(k, &b)? {
                Some(refusal) => Ok(refusal),
                None => b.with_rollback(|br| edit(k, br), kept_erased),
            }));
            drop(b);
            r.unwrap_or_else(|p| resume_unwind(p))
        },
        discard,
    )
}

/// Runs `f`, which only reads `body`, on the kernel. The body is read under its guard, released
/// before a panic goes on, so a panic leaves the body as it was and usable.
///
/// # Errors
/// As [`with_body`].
pub(crate) fn read_body<T: Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(&mut Kernel, &Brep) -> solidcore::Result<T>,
) -> Result<T> {
    read_held(call, body, |k, held| f(k, held))
}

/// [`read_body`] for a call that also reads what the body holds beside its B-rep (its proof,
/// its template), under the one lock: `f` is given the body's guard.
///
/// # Errors
/// As [`read_body`].
pub(crate) fn read_held<T: Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(&mut Kernel, &crate::body::BodyGuard<'_>) -> solidcore::Result<T>,
) -> Result<T> {
    let mut f = Some(f);
    let out = Cell::new(None);
    read_held_erased(
        call,
        body,
        &mut |k, b| {
            let Some(f) = f.take() else {
                return Err(SolidError::invalid_input(
                    "solidcore_ops::session::read_held",
                    "session closure invoked more than once",
                ));
            };
            let v = f(k, b)?;
            let refusal = v.refusal();
            out.set(Some(v));
            Ok(refusal)
        },
        &mut || {
            let _ = out.take();
        },
    )?;
    out.into_inner()
        .ok_or_else(|| Error::Internal(format!("{call}: session returned without a value")))
}

fn read_held_erased(
    call: &'static str,
    body: &Body,
    f: &mut dyn FnMut(&mut Kernel, &crate::body::BodyGuard<'_>) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    if body.is_poisoned() {
        return Err(unfinished(call));
    }
    run_with_erased(
        call,
        &[("brep", body)],
        false,
        &mut |k| read_locked(body, |b| f(k, b)),
        discard,
    )
}

/// Reads a body within a running kernel call. Release the unchanged body before sending
/// a panic on to the session, so a failed read does not poison the input.
pub(crate) fn read_locked<T>(body: &Body, f: impl FnOnce(&crate::body::BodyGuard<'_>) -> T) -> T {
    let b = body.lock();
    let r = catch_unwind(AssertUnwindSafe(|| f(&b)));
    drop(b);
    r.unwrap_or_else(|p| resume_unwind(p))
}

/// Runs `f`, a measure that takes the kernel's `&mut Brep` (for its caches) but answers about
/// the body without editing it, on a copy of `body`: a panic in it leaves the body as it was.
///
/// # Errors
/// As [`with_body`]; those of the kernel's copy.
pub fn measure_body<T: Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(&mut Kernel, &mut Brep) -> solidcore::Result<T>,
) -> Result<T> {
    let mut f = Some(f);
    let out = Cell::new(None);
    measure_body_erased(
        call,
        body,
        &mut |k, copy| {
            let Some(f) = f.take() else {
                return Err(SolidError::invalid_input(
                    "solidcore_ops::session::measure_body",
                    "session closure invoked more than once",
                ));
            };
            let v = f(k, copy)?;
            let refusal = v.refusal();
            out.set(Some(v));
            Ok(refusal)
        },
        &mut || {
            let _ = out.take();
        },
    )?;
    out.into_inner()
        .ok_or_else(|| Error::Internal(format!("{call}: session returned without a value")))
}

fn measure_body_erased(
    call: &'static str,
    body: &Body,
    f: &mut dyn FnMut(&mut Kernel, &mut Brep) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    if body.is_poisoned() {
        return Err(unfinished(call));
    }
    run_with_erased(
        call,
        &[("brep", body)],
        false,
        &mut |k| {
            let b = body.lock();
            let copy = catch_unwind(AssertUnwindSafe(|| brep_copy(k, &b)));
            drop(b);
            let mut copy = copy.unwrap_or_else(|p| resume_unwind(p))?;
            f(k, &mut copy)
        },
        discard,
    )
}

/// [`measure_body`] of a body nobody else reads, which it takes: `f` runs on the body's own
/// B-rep, not on a copy of it, since nothing reads the body after `f` (what `f` leaves on it, a
/// cache, a trim, a panic part way, is dropped with it). For a caller that already made the copy
/// it measures (SolidCraft's check of a body it copied to own), which [`measure_body`] would copy
/// again.
///
/// # Errors
/// As [`with_body`].
pub(crate) fn measure_body_taken<T: Answer>(
    call: &'static str,
    body: Body,
    f: impl FnOnce(&mut Kernel, &mut Brep) -> solidcore::Result<T>,
) -> Result<T> {
    let mut f = Some(f);
    let out = Cell::new(None);
    measure_body_taken_erased(
        call,
        body,
        &mut |k, br| {
            let Some(f) = f.take() else {
                return Err(SolidError::invalid_input(
                    "solidcore_ops::session::measure_body_taken",
                    "session closure invoked more than once",
                ));
            };
            let v = f(k, br)?;
            let refusal = v.refusal();
            out.set(Some(v));
            Ok(refusal)
        },
        &mut || {
            let _ = out.take();
        },
    )?;
    out.into_inner()
        .ok_or_else(|| Error::Internal(format!("{call}: session returned without a value")))
}

fn measure_body_taken_erased(
    call: &'static str,
    body: Body,
    f: &mut dyn FnMut(&mut Kernel, &mut Brep) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    if body.is_poisoned() {
        return Err(unfinished(call));
    }
    let r = run_with_erased(
        call,
        &[("brep", &body)],
        false,
        &mut |k| {
            let mut b = body.lock();
            let r = catch_unwind(AssertUnwindSafe(|| f(k, &mut b)));
            drop(b);
            r.unwrap_or_else(|p| resume_unwind(p))
        },
        discard,
    );
    // the body goes with the call: nothing reads what the measure left on it
    drop(body);
    r
}

/// [`measure_body`] on a copy that maps the body's entities to their copies
/// ([`brep_copy_mapped`]): `f` gets the map from each of the body's entities to its copy.
///
/// # Errors
/// Those of [`measure_body`].
pub(crate) fn measure_body_mapped<T: Answer>(
    call: &'static str,
    body: &Body,
    f: impl FnOnce(&mut Kernel, &mut Brep, &CopyBrepMap<EntityRef>) -> solidcore::Result<T>,
) -> Result<T> {
    let mut f = Some(f);
    let out = Cell::new(None);
    measure_body_mapped_erased(
        call,
        body,
        &mut |k, copy, map| {
            let Some(f) = f.take() else {
                return Err(SolidError::invalid_input(
                    "solidcore_ops::session::measure_body_mapped",
                    "session closure invoked more than once",
                ));
            };
            let v = f(k, copy, map)?;
            let refusal = v.refusal();
            out.set(Some(v));
            Ok(refusal)
        },
        &mut || {
            let _ = out.take();
        },
    )?;
    out.into_inner()
        .ok_or_else(|| Error::Internal(format!("{call}: session returned without a value")))
}

#[allow(clippy::type_complexity)]
fn measure_body_mapped_erased(
    call: &'static str,
    body: &Body,
    f: &mut dyn FnMut(
        &mut Kernel,
        &mut Brep,
        &CopyBrepMap<EntityRef>,
    ) -> solidcore::Result<Option<Error>>,
    discard: &mut dyn FnMut(),
) -> Result<()> {
    if body.is_poisoned() {
        return Err(unfinished(call));
    }
    run_with_erased(
        call,
        &[("brep", body)],
        false,
        &mut |k| {
            let b = body.lock();
            let copy = catch_unwind(AssertUnwindSafe(|| brep_copy_mapped(k, &b)));
            drop(b);
            let (mut copy, map) = copy.unwrap_or_else(|p| resume_unwind(p))?;
            f(k, &mut copy, &map)
        },
        discard,
    )
}

fn unfinished(call: &'static str) -> Error {
    Error::Internal(format!(
        "{call}: the body was left unfinished by an earlier panic"
    ))
}

/// A deliberate panic inside a kernel call, which the session catches as it catches any
/// ([`Error::Internal`], its kernel dropped): for an application's crash-report
/// check.
///
/// # Errors
/// Always [`Error::Internal`].
#[allow(clippy::panic)]
pub fn crash_test() -> Result<()> {
    run("crash test", |_| -> std::result::Result<(), SolidError> {
        std::panic::panic_any(String::from("crash test: an internal error in the kernel"))
    })
}

#[cfg(test)]
pub(crate) mod tests;
